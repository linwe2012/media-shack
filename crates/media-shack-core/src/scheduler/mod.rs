mod dispatch;
mod indeo;
mod progress;
#[cfg(test)]
mod tests;

pub use progress::{
    format_bytes_short, format_canceled_stats_summary, source_fingerprint_matches,
};

use crate::cleanup::reconcile_cleanup_intents_on_launch;
use crate::db::Database;
use crate::models::*;
use crate::platform::{
    capture_file_identity, capture_file_identity_with_blake3, publish_staged_file, PowerAssertion,
    PublishOutcome,
};
use crate::preview::PreviewManager;
use crate::tools::discover_and_probe;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug, Clone)]
pub struct PendingSampleRequest {
    pub job_id: String,
    pub start_secs: Option<f64>,
}

pub const MIN_PARALLEL_ENCODE_JOBS: usize = 1;
pub const MAX_PARALLEL_ENCODE_JOBS: usize = 8;

pub type ActiveCancelFlagSlot = Arc<Mutex<Option<(String, Arc<AtomicBool>)>>>;
pub type SchedulerEventSink =
    Arc<Mutex<Option<Box<dyn Fn(&str, serde_json::Value) + Send + Sync>>>>;

pub(crate) const UPDATE_RESUME_QUEUES: &str = "resume_encode_queues_after_update";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateDrain {
    Idle,
    Waiting,
    Cancelled,
    Installing,
}

pub struct Scheduler {
    pub db: Database,
    pub previews: PreviewManager,
    pub tool_status: Arc<Mutex<ToolStatus>>,
    pub active_progress: Arc<Mutex<Option<JobProgressEvent>>>,
    pub active_progresses: Arc<Mutex<HashMap<String, JobProgressEvent>>>,
    pub active_speed_history: Arc<Mutex<Vec<SpeedSample>>>,
    pub active_speed_histories: Arc<Mutex<HashMap<String, Vec<SpeedSample>>>>,
    pub active_cancel_flag: ActiveCancelFlagSlot,
    pub active_cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub active_suspend_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub active_encode_pid: Arc<Mutex<Option<(String, u32)>>>,
    pub active_encode_pids: Arc<Mutex<HashMap<String, (String, u32)>>>,
    pub in_flight_jobs: Arc<Mutex<HashSet<String>>>,
    pub in_flight_dests: Arc<Mutex<HashSet<String>>>,
    pub in_flight_queues: Arc<Mutex<HashMap<String, usize>>>,
    pub active_workers: Arc<AtomicUsize>,
    pub(crate) update_drain: Mutex<UpdateDrain>,
    pub(crate) update_sample_running: AtomicBool,
    pub parallel_encode_limit: Arc<AtomicUsize>,
    pub blocked_volumes: Arc<Mutex<HashMap<String, String>>>,
    pub cleanup_lock: Arc<Mutex<()>>,
    pub pending_sample: Arc<Mutex<Option<PendingSampleRequest>>>,
    pub power_assertion: Arc<Mutex<Option<PowerAssertion>>>,
    pub busy_reason: Arc<Mutex<Option<String>>>,
    pub notify_pair: Arc<(Mutex<bool>, Condvar)>,
    pub event_sink: SchedulerEventSink,
    pub snapshot_revision: Arc<AtomicU64>,
    pub volume_info_cache: Arc<Mutex<Option<(std::time::Instant, Vec<String>, Vec<VolumeSpaceInfo>)>>>,
    pub tab_summaries_cache: Arc<Mutex<Option<(u64, HashMap<String, TabJobSummary>)>>>,
}

impl Scheduler {
    pub fn new(db: Database) -> Self {
        let saved_parallel = db
            .get_setting("parallel_encode_jobs")
            .ok()
            .flatten()
            .and_then(|s: String| s.trim().parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(MIN_PARALLEL_ENCODE_JOBS, MAX_PARALLEL_ENCODE_JOBS);
        let previews = PreviewManager::new(&db.app_data_dir);
        let s = Self {
            db,
            previews,
            tool_status: Arc::new(Mutex::new(ToolStatus {
                discovered: false,
                capabilities: None,
                error: None,
                repair_hint: None,
            })),
            active_progress: Arc::new(Mutex::new(None)),
            active_progresses: Arc::new(Mutex::new(HashMap::new())),
            active_speed_history: Arc::new(Mutex::new(Vec::new())),
            active_speed_histories: Arc::new(Mutex::new(HashMap::new())),
            active_cancel_flag: Arc::new(Mutex::new(None)),
            active_cancel_flags: Arc::new(Mutex::new(HashMap::new())),
            active_suspend_flags: Arc::new(Mutex::new(HashMap::new())),
            active_encode_pid: Arc::new(Mutex::new(None)),
            active_encode_pids: Arc::new(Mutex::new(HashMap::new())),
            in_flight_jobs: Arc::new(Mutex::new(HashSet::new())),
            in_flight_dests: Arc::new(Mutex::new(HashSet::new())),
            in_flight_queues: Arc::new(Mutex::new(HashMap::new())),
            active_workers: Arc::new(AtomicUsize::new(0)),
            update_drain: Mutex::new(UpdateDrain::Idle),
            update_sample_running: AtomicBool::new(false),
            parallel_encode_limit: Arc::new(AtomicUsize::new(saved_parallel)),
            blocked_volumes: Arc::new(Mutex::new(HashMap::new())),
            cleanup_lock: Arc::new(Mutex::new(())),
            pending_sample: Arc::new(Mutex::new(None)),
            power_assertion: Arc::new(Mutex::new(None)),
            busy_reason: Arc::new(Mutex::new(None)),
            notify_pair: Arc::new((Mutex::new(false), Condvar::new())),
            event_sink: Arc::new(Mutex::new(None)),
            snapshot_revision: Arc::new(AtomicU64::new(1)),
            volume_info_cache: Arc::new(Mutex::new(None)),
            tab_summaries_cache: Arc::new(Mutex::new(None)),
        };
        s.refresh_tools(false);
        let _ = s.reconcile_on_launch();
        s
    }

    pub fn snapshot_revision(&self) -> u64 {
        self.snapshot_revision.load(Ordering::Acquire)
    }

    pub fn invalidate_volume_info_cache(&self) {
        if let Ok(mut guard) = self.volume_info_cache.lock() {
            *guard = None;
        }
    }

    pub fn cached_tab_job_summaries(&self) -> Result<HashMap<String, TabJobSummary>, String> {
        let rev = self.snapshot_revision();
        if let Ok(guard) = self.tab_summaries_cache.lock() {
            if let Some((cached_rev, ref map)) = *guard {
                if cached_rev == rev {
                    return Ok(map.clone());
                }
            }
        }
        let fresh = self.db.list_tab_job_summaries()?;
        if let Ok(mut guard) = self.tab_summaries_cache.lock() {
            *guard = Some((rev, fresh.clone()));
        }
        Ok(fresh)
    }

    pub fn active_speed_history_snapshot(&self) -> Vec<SpeedSample> {
        let primary_job_id = self
            .active_progress
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|p| p.job_id.clone()));
        if let Ok(histories) = self.active_speed_histories.lock() {
            if let Some(ref jid) = primary_job_id {
                if let Some(hist) = histories.get(jid) {
                    return hist.clone();
                }
            }
            if let Some((_, hist)) = histories.iter().min_by(|(a, _), (b, _)| a.cmp(b)) {
                return hist.clone();
            }
        }
        self.active_speed_history
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn get_parallel_encode_limit(&self) -> usize {
        self.parallel_encode_limit
            .load(Ordering::Acquire)
            .clamp(MIN_PARALLEL_ENCODE_JOBS, MAX_PARALLEL_ENCODE_JOBS)
    }

    pub fn set_parallel_encode_limit(&self, limit: usize) -> Result<usize, String> {
        let clamped = limit.clamp(MIN_PARALLEL_ENCODE_JOBS, MAX_PARALLEL_ENCODE_JOBS);
        self.db
            .set_setting("parallel_encode_jobs", &clamped.to_string())?;
        self.parallel_encode_limit.store(clamped, Ordering::Release);
        self.wake_scheduler();
        self.emit_snapshot_changed();
        Ok(clamped)
    }

    pub fn get_queue_recovery_settings(&self) -> (bool, bool) {
        // Launch safely with automatic work off on read failure. Settings
        // must instead distinguish a failed read from two saved "off" values.
        self.db.read_queue_recovery().unwrap_or_default()
    }

    pub fn set_queue_recovery_settings(
        &self,
        auto_retry_interrupted: bool,
        auto_resume_queue: bool,
    ) -> Result<(bool, bool), String> {
        self.db
            .write_queue_recovery(auto_retry_interrupted, auto_resume_queue)?;
        self.emit_snapshot_changed();
        Ok((auto_retry_interrupted, auto_resume_queue))
    }

    pub(crate) fn update_holds_admissions(&self) -> bool {
        self.update_drain.lock().map(|phase| *phase != UpdateDrain::Idle).unwrap_or(true)
    }

    pub fn has_active_encode(&self) -> bool {
        if self.active_workers.load(Ordering::Acquire) > 0 {
            return true;
        }
        let multi = self
            .active_cancel_flags
            .lock()
            .map(|g| !g.is_empty())
            .unwrap_or(false);
        let legacy = self
            .active_cancel_flag
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        multi || legacy
    }

    pub fn cancel_active_job(&self, job_id: Option<&str>) {
        if let Ok(flags) = self.active_cancel_flags.lock() {
            match job_id {
                Some(id) => {
                    if let Some(flag) = flags.get(id) {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
                None => {
                    for flag in flags.values() {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
        if let Ok(cf) = self.active_cancel_flag.lock() {
            if let Some((active_id, flag)) = cf.as_ref() {
                if job_id.map(|id| id == active_id).unwrap_or(true) {
                    flag.store(true, Ordering::Relaxed);
                }
            }
        }
        if let Ok(sflags) = self.active_suspend_flags.lock() {
            match job_id {
                Some(id) => {
                    if let Some(flag) = sflags.get(id) {
                        flag.store(false, Ordering::Relaxed);
                    }
                }
                None => {
                    for flag in sflags.values() {
                        flag.store(false, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    pub fn suspend_active_job(&self, job_id: &str) -> bool {
        let changed = self
            .active_suspend_flags
            .lock()
            .ok()
            .and_then(|flags| flags.get(job_id).cloned())
            .map(|flag| {
                flag.store(true, Ordering::Relaxed);
                true
            })
            .unwrap_or(false);
        if changed {
            self.emit_snapshot_changed();
        }
        changed
    }

    pub fn resume_active_job(&self, job_id: &str) -> bool {
        let changed = self
            .active_suspend_flags
            .lock()
            .ok()
            .and_then(|flags| flags.get(job_id).cloned())
            .map(|flag| {
                flag.store(false, Ordering::Relaxed);
                true
            })
            .unwrap_or(false);
        if changed {
            self.emit_snapshot_changed();
        }
        changed
    }

    pub fn suspended_job_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .active_suspend_flags
            .lock()
            .ok()
            .map(|flags| {
                flags
                    .iter()
                    .filter(|(_, flag)| flag.load(Ordering::Relaxed))
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default();
        ids.sort();
        ids
    }

    pub fn suspended_job_count(&self) -> usize {
        self.active_suspend_flags
            .lock()
            .ok()
            .map(|flags| flags.values().filter(|f| f.load(Ordering::Relaxed)).count())
            .unwrap_or(0)
    }

    pub fn apply_priority_for_queue(&self, queue_id: &str, priority: ProcessPriority) {
        if let Ok(pids) = self.active_encode_pids.lock() {
            for (qid, pid) in pids.values() {
                if qid == queue_id {
                    let _ = crate::platform::apply_process_group_priority(*pid, priority);
                }
            }
        }
        if let Ok(guard) = self.active_encode_pid.lock() {
            if let Some((ref active_qid, pid)) = *guard {
                if active_qid == queue_id {
                    let _ = crate::platform::apply_process_group_priority(pid, priority);
                }
            }
        }
    }


    pub fn set_event_sink<F>(&self, f: F)
    where
        F: Fn(&str, serde_json::Value) + Send + Sync + 'static,
    {
        if let Ok(mut sink) = self.event_sink.lock() {
            *sink = Some(Box::new(f));
        }
    }

    pub fn emit_event(&self, name: &str, payload: serde_json::Value) {
        if let Ok(sink) = self.event_sink.lock() {
            if let Some(ref f) = *sink {
                f(name, payload);
            }
        }
    }

    pub fn wake_scheduler(&self) {
        let (lock, cv) = &*self.notify_pair;
        if let Ok(mut g) = lock.lock() {
            *g = true;
            cv.notify_all();
        }
    }

    pub fn refresh_tools(&self, force: bool) -> ToolStatus {
        let configured_dir: Option<String> = self.db.get_setting("tools_dir").ok().flatten();
        let explicit_ff: Option<String> = self.db.get_setting("ffmpeg_path").ok().flatten();
        let explicit_fp: Option<String> = self.db.get_setting("ffprobe_path").ok().flatten();
        let status = discover_and_probe(
            &self.db,
            configured_dir.as_deref(),
            explicit_ff.as_deref(),
            explicit_fp.as_deref(),
            force,
        );
        if let Ok(mut ts) = self.tool_status.lock() {
            *ts = status.clone();
        }
        status
    }

    /// Returns cached tool capabilities if their binary paths still exist and are executable,
    /// otherwise re-probes tool locations (self-healing after in-place app/Homebrew updates).
    pub fn ensure_valid_tool_capabilities(&self) -> Option<ToolCapabilities> {
        let cached = self
            .tool_status
            .lock()
            .ok()
            .and_then(|t| t.capabilities.clone());
        if let Some(ref caps) = cached {
            if tool_capabilities_paths_valid(caps) {
                return cached;
            }
        }
        self.refresh_tools(true).capabilities
    }

    pub fn reconcile_on_launch(&self) -> Result<(), String> {
        // 1. Reconcile pending publish intents
        for intent in self.db.list_pending_publish_intents()? {
            let final_p = Path::new(&intent.final_path);
            let staged_p = Path::new(&intent.staged_path);
            let mut handled = false;

            // A pre-upgrade pending intent may have passed only the former
            // audio/container duration check. Never publish it on startup.
            if let Some(mut job) = self.db.get_job(&intent.job_id)? {
                if !intent.matches_job_attempt(&job)
                    || self.db.get_latest_publish_intent_for_job(&job.id)?
                        .is_none_or(|it| it.intent_id != intent.intent_id)
                {
                    self.db.update_publish_intent_state(&intent.intent_id, "superseded", None)?;
                    continue;
                }
                if intent.state != "awaiting_exact_path_review" && crate::verify::needs_coverage(&job) {
                    self.db.update_publish_intent_state(&intent.intent_id, "needs_attention", None)?;
                    job.status = JobStatus::NeedsAttention;
                    job.error_stage = Some("publishing".into());
                    job.error_message = Some("Verify actual moving-video coverage before finalizing this interrupted tolerant encode.".into());
                    job.full_decode_verified = false;
                    job.updated_at = Utc::now().timestamp();
                    self.db.upsert_job(&job)?;
                    continue;
                }
            } else {
                // A removed job no longer authorizes an automatic disk mutation.
                continue;
            }

            if intent.state == "awaiting_exact_path_review" {
                if let Some(mut job) = self.db.get_job(&intent.job_id)? {
                    if capture_file_identity(staged_p).is_ok_and(|fp| intent.matches_staged_file(&fp)) {
                        if job.status == JobStatus::NeedsAttention
                            && job.current_attempt_id.as_ref() == Some(&intent.attempt_id)
                            && job.error_stage.as_deref() == Some("exact_copy_review")
                            && job.staged_path.as_deref() == Some(intent.staged_path.as_str())
                        {
                            continue;
                        }
                        job.current_attempt_id = Some(intent.attempt_id.clone());
                        job.status = JobStatus::NeedsAttention;
                        job.staged_path = Some(intent.staged_path.clone());
                        job.staged_bytes = Some(intent.staged_size);
                        job.output_bytes = Some(intent.staged_size);
                        job.error_stage = Some("exact_copy_review".to_string());
                        job.error_message = Some(
                            "Encoded output is staged. Review this exact original path before replacing it."
                                .to_string(),
                        );
                        job.updated_at = Utc::now().timestamp();
                        self.db.upsert_job(&job)?;
                        continue;
                    }
                    job.status = JobStatus::NeedsAttention;
                    job.error_stage = Some("exact_copy_review".to_string());
                    job.error_message = Some(
                        "The staged output is unavailable or changed. No original was replaced."
                            .to_string(),
                    );
                    job.updated_at = Utc::now().timestamp();
                    self.db.upsert_job(&job)?;
                }
                continue;
            }

            // The destination's name, size and head/tail hash alone are
            // not a publication receipt. In particular, a different file
            // might have appeared while our stage is still on disk. A
            // completed same-volume move keeps the recorded physical ID.
            let stage_absent = matches!(
                std::fs::symlink_metadata(staged_p),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound
            );
            if stage_absent && final_p.is_file() {
                if let Ok(fp) = capture_file_identity(final_p) {
                    if intent.matches_staged_file(&fp) {
                        let _ = self.db.update_publish_intent_state(
                            &intent.intent_id,
                            "published",
                            None,
                        );
                        if let Ok(Some(mut job)) = self.db.get_job(&intent.job_id) {
                            job.status = JobStatus::Completed;
                            job.output_bytes = Some(intent.staged_size);
                            job.output_fingerprint = Some(fp);
                            job.status_reason = Some("Recovered completed publication".to_string());
                            job.completed_at = Some(Utc::now().timestamp());
                            job.updated_at = Utc::now().timestamp();
                            let _ = self.db.upsert_job(&job);
                        }
                        handled = true;
                    }
                }
            }

            if !handled && staged_p.exists() {
                if let Ok(fp) = capture_file_identity(staged_p) {
                    if intent.matches_staged_file(&fp) {
                        if let Some(mut job) = self.db.get_job(&intent.job_id)? {
                            if job.output_mode == OutputMode::ReplaceOriginal || final_p == Path::new(&job.source_path) {
                                // A missing original is never an empty output
                                // slot. Keep the stage recoverable for review.
                                self.db.update_publish_intent_state(&intent.intent_id, "needs_attention", None)?;
                                job.status = JobStatus::NeedsAttention;
                                job.error_stage = Some("publishing".into());
                                job.error_message = Some("Replacement was interrupted. Restore the original before replacing, or choose Keep Both to save a separate copy.".into());
                                job.updated_at = Utc::now().timestamp();
                                self.db.upsert_job(&job)?;
                                continue;
                            }
                        } else {
                            continue;
                        }
                        match publish_staged_file(staged_p, final_p, true) {
                            PublishOutcome::Published => {
                                let _ = self.db.update_publish_intent_state(
                                    &intent.intent_id,
                                    "published",
                                    None,
                                );
                                if let Ok(Some(mut job)) = self.db.get_job(&intent.job_id) {
                                    job.status = JobStatus::Completed;
                                    job.output_bytes = Some(intent.staged_size);
                                    job.output_fingerprint =
                                        capture_file_identity_with_blake3(final_p).ok();
                                    job.completed_at = Some(Utc::now().timestamp());
                                    job.updated_at = Utc::now().timestamp();
                                    let _ = self.db.upsert_job(&job);
                                }
                            }
                            PublishOutcome::DestinationExists | PublishOutcome::Error(_) => {
                                let _ = self.db.update_publish_intent_state(
                                    &intent.intent_id,
                                    "needs_attention",
                                    None,
                                );
                                if let Ok(Some(mut job)) = self.db.get_job(&intent.job_id) {
                                    job.status = JobStatus::NeedsAttention;
                                    job.error_stage = Some("publishing".to_string());
                                    job.error_message = Some(
                                        "Recovered interrupted publication; destination conflict or volume guarantee uncertain."
                                            .to_string(),
                                    );
                                    job.updated_at = Utc::now().timestamp();
                                    let _ = self.db.upsert_job(&job);
                                }
                            }
                        }
                        handled = true;
                    }
                }
            }

            if !handled {
                let _ = self
                    .db
                    .update_publish_intent_state(&intent.intent_id, "uncertain", None);
                if let Ok(Some(mut job)) = self.db.get_job(&intent.job_id) {
                    job.status = JobStatus::NeedsAttention;
                    job.error_stage = Some("publishing".to_string());
                    job.error_message = Some(
                        "Could not verify the staged file or its destination. Inspect both paths before retrying or re-encode to a new path."
                            .to_string(),
                    );
                    job.updated_at = Utc::now().timestamp();
                    let _ = self.db.upsert_job(&job);
                }
            }
        }

        // 2. A running attempt records a planned path before FFmpeg starts,
        // not the identity of a file still there after a crash. Never unlink
        // a later occupant, or take a new fingerprint as proof of ownership.
        for (attempt_id, job_id, staging_dir, partial_path) in self.db.list_stale_attempts()? {
            self.db.record_attempt_finish(&attempt_id, None, "interrupted")?;
            let partial = Path::new(&partial_path);
            let dir = Path::new(&staging_dir);
            let absent = matches!(
                std::fs::symlink_metadata(partial),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound
            );
            if absent && partial.parent() == Some(dir)
                && dir.file_name().is_some_and(|n| n == attempt_id.as_str())
                && dir.parent().and_then(Path::file_name).is_some_and(|n| n == ".ffq-staging")
                && crate::platform::verify_no_symlink_ancestors(dir).is_ok()
            {
                // Never recursively clean an attempt directory.
                let _ = std::fs::remove_dir(dir);
            }
            if let Some(mut job) = self.db.get_job(&job_id)? {
                if matches!(
                    job.status,
                    JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying
                ) && job.current_attempt_id.as_ref().is_none_or(|id| id == &attempt_id)
                {
                    job.status = JobStatus::Interrupted;
                    job.status_reason = Some("Interrupted by previous exit".to_string());
                    if !absent {
                        let note = format!(
                            "No file was removed at '{}'. Inspect this interrupted output manually or retry to a fresh stage.",
                            partial.display()
                        );
                        job.diagnostics = Some(match job.diagnostics.take() {
                            Some(old) if !old.is_empty() => format!("{old}\n{note}"),
                            _ => note,
                        });
                    }
                    job.updated_at = Utc::now().timestamp();
                    self.db.upsert_job(&job)?;
                }
            }
        }

        // 3. Reconcile any leftover jobs in active states without stale attempt rows
        //    and migrate legacy "Canceled (Not selected)" rows back to clean Listed items.
        let (auto_retry_interrupted, auto_resume_queue) = self.get_queue_recovery_settings();
        let mut auto_retried_queues: HashSet<String> = HashSet::new();

        for mut job in self
            .db
            .list_jobs_for_launch_reconcile(auto_retry_interrupted)?
        {
            if matches!(
                job.status,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            ) {
                job.status = JobStatus::Interrupted;
                job.status_reason = Some("Interrupted by previous exit".to_string());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
            } else if job.status == JobStatus::Canceled
                && job.status_reason.as_deref() == Some("Not selected")
            {
                job.status = JobStatus::Listed;
                job.status_reason = None;
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
            }

            if auto_retry_interrupted
                && job.status == JobStatus::Interrupted
                && Path::new(&job.source_path).is_file()
            {
                let is_plan_ready = job.plan.as_ref().map(|p| p.is_ready).unwrap_or(false);
                if is_plan_ready {
                    job.status = JobStatus::Ready;
                    job.status_reason = Some("Auto-queued after previous interruption".to_string());
                    job.error_stage = None;
                    job.error_message = None;
                    job.diagnostics = None;
                    job.staged_path = None;
                    job.staged_bytes = None;
                    job.current_attempt_id = None;
                    job.full_decode_verified = false;
                    job.updated_at = Utc::now().timestamp();
                    if self.db.upsert_job(&job).is_ok() {
                        auto_retried_queues.insert(job.queue_id.clone());
                    }
                }
            }
        }

        // 4. Pause previously running or queued tabs on launch unless auto-resume is enabled
        let mut resumed_any_queue = false;
        let update_resume = self.db.get_setting::<HashSet<String>>(UPDATE_RESUME_QUEUES).ok().flatten();
        for mut q in self.db.list_queues()? {
            if q.tab_type != TabType::Encode {
                continue;
            }
            let (has_waiting_ready, has_unconsented_waiting) = self
                .db
                .queue_launch_readiness_flags(&q.id)
                .unwrap_or((false, false));
            let was_interrupted_retried = auto_retried_queues.contains(&q.id);
            let has_unconsented_trash =
                q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && has_unconsented_waiting;

            if update_resume.is_some() && q.is_paused {
                continue; // This is the user's pause, not a pause made for the updater.
            }
            if q.is_running || has_waiting_ready || was_interrupted_retried {
                let resume_after_update = update_resume.as_ref().is_some_and(|queues| queues.contains(&q.id))
                    && q.is_running && !q.is_paused && !q.pause_after_current;
                let allow_resume = if update_resume.is_some() {
                    resume_after_update
                } else {
                    auto_resume_queue && (q.is_running || !q.is_paused || was_interrupted_retried)
                };
                if allow_resume && has_waiting_ready
                    && !has_unconsented_trash
                {
                    q.is_running = true;
                    q.is_paused = false;
                    q.pause_after_current = false;
                    q.waiting_reason = None;
                    resumed_any_queue = true;
                } else {
                    q.is_running = false;
                    q.is_paused = true;
                    q.pause_after_current = false;
                    q.waiting_reason = Some(if has_unconsented_trash && auto_resume_queue {
                        "Paused after app restart — cleanup consent required to resume".to_string()
                    } else {
                        "Paused after app restart — click Resume Queue to continue".to_string()
                    });
                }
                let _ = self.db.upsert_queue(&q);
            }
        }
        if update_resume.is_some() {
            let _ = self.db.delete_setting(UPDATE_RESUME_QUEUES);
        }
        if resumed_any_queue {
            self.wake_scheduler();
        }

        // 5. Reconcile cleanup intents & organizer operations
        reconcile_cleanup_intents_on_launch(&self.db)?;
        crate::organize::reconcile_organizer_on_launch(&self.db)?;
        Ok(())
    }

}

pub(crate) fn tool_capabilities_paths_valid(caps: &ToolCapabilities) -> bool {
    let ff = Path::new(&caps.ffmpeg_path);
    let fp = Path::new(&caps.ffprobe_path);
    let ff_ok = !ff.is_absolute() || crate::tools::is_executable_file(ff);
    let fp_ok = !fp.is_absolute() || crate::tools::is_executable_file(fp);
    ff_ok && fp_ok
}
