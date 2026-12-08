use crate::cleanup::{execute_cleanup_for_job, reconcile_cleanup_intents_on_launch};
use crate::db::Database;
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, build_track_plan, probe_file, resolve_destination_path_with_config,
};
use crate::platform::{
    capture_file_identity, capture_file_identity_with_blake3, destination_capabilities,
    disk_space_for_path, fault_tolerant_replace_file, publish_staged_file, PowerAssertion,
    PublishOutcome,
};
use crate::preview::PreviewManager;
use crate::runner::{
    run_ffmpeg_attempt_with_pid, EarlyAbortPolicy, EncodeRunOutcome, PreviewPacketBuffer,
    RunEncodeParams,
};
use crate::tools::discover_and_probe;
use crate::verify::verify_staged_output;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use uuid::Uuid;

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

pub struct Scheduler {
    pub db: Database,
    pub previews: PreviewManager,
    pub tool_status: Arc<Mutex<ToolStatus>>,
    pub active_progress: Arc<Mutex<Option<JobProgressEvent>>>,
    pub active_progresses: Arc<Mutex<HashMap<String, JobProgressEvent>>>,
    pub active_speed_history: Arc<Mutex<Vec<SpeedSample>>>,
    pub active_cancel_flag: ActiveCancelFlagSlot,
    pub active_cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub active_suspend_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub active_encode_pid: Arc<Mutex<Option<(String, u32)>>>,
    pub active_encode_pids: Arc<Mutex<HashMap<String, (String, u32)>>>,
    pub in_flight_jobs: Arc<Mutex<HashSet<String>>>,
    pub in_flight_dests: Arc<Mutex<HashSet<String>>>,
    pub in_flight_queues: Arc<Mutex<HashMap<String, usize>>>,
    pub active_workers: Arc<AtomicUsize>,
    pub parallel_encode_limit: Arc<AtomicUsize>,
    pub blocked_volumes: Arc<Mutex<HashMap<String, String>>>,
    pub cleanup_lock: Arc<Mutex<()>>,
    pub pending_sample: Arc<Mutex<Option<PendingSampleRequest>>>,
    pub power_assertion: Arc<Mutex<Option<PowerAssertion>>>,
    pub busy_reason: Arc<Mutex<Option<String>>>,
    pub notify_pair: Arc<(Mutex<bool>, Condvar)>,
    pub event_sink: SchedulerEventSink,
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
            active_cancel_flag: Arc::new(Mutex::new(None)),
            active_cancel_flags: Arc::new(Mutex::new(HashMap::new())),
            active_suspend_flags: Arc::new(Mutex::new(HashMap::new())),
            active_encode_pid: Arc::new(Mutex::new(None)),
            active_encode_pids: Arc::new(Mutex::new(HashMap::new())),
            in_flight_jobs: Arc::new(Mutex::new(HashSet::new())),
            in_flight_dests: Arc::new(Mutex::new(HashSet::new())),
            in_flight_queues: Arc::new(Mutex::new(HashMap::new())),
            active_workers: Arc::new(AtomicUsize::new(0)),
            parallel_encode_limit: Arc::new(AtomicUsize::new(saved_parallel)),
            blocked_volumes: Arc::new(Mutex::new(HashMap::new())),
            cleanup_lock: Arc::new(Mutex::new(())),
            pending_sample: Arc::new(Mutex::new(None)),
            power_assertion: Arc::new(Mutex::new(None)),
            busy_reason: Arc::new(Mutex::new(None)),
            notify_pair: Arc::new((Mutex::new(false), Condvar::new())),
            event_sink: Arc::new(Mutex::new(None)),
        };
        s.refresh_tools(false);
        let _ = s.reconcile_on_launch();
        s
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
        let auto_retry = self
            .db
            .get_setting::<bool>("auto_retry_interrupted_jobs")
            .ok()
            .flatten()
            .unwrap_or(false);
        let auto_resume = self
            .db
            .get_setting::<bool>("auto_resume_queue_on_launch")
            .ok()
            .flatten()
            .unwrap_or(false);
        (auto_retry, auto_resume)
    }

    pub fn set_queue_recovery_settings(
        &self,
        auto_retry_interrupted: bool,
        auto_resume_queue: bool,
    ) -> Result<(bool, bool), String> {
        self.db
            .set_setting("auto_retry_interrupted_jobs", &auto_retry_interrupted)?;
        self.db
            .set_setting("auto_resume_queue_on_launch", &auto_resume_queue)?;
        self.emit_snapshot_changed();
        Ok((auto_retry_interrupted, auto_resume_queue))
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

    pub fn active_progress_snapshot(&self) -> (Option<JobProgressEvent>, Vec<JobProgressEvent>) {
        let mut all: Vec<JobProgressEvent> = self
            .active_progresses
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        all.sort_by(|a, b| a.job_id.cmp(&b.job_id));
        let primary = self
            .active_progress
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .or_else(|| all.first().cloned());
        (primary, all)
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

    /// Returns cached tool capabilities if their binary paths still exist on disk,
    /// otherwise re-probes tool locations (self-healing after in-place app/Homebrew updates).
    pub fn ensure_valid_tool_capabilities(&self) -> Option<ToolCapabilities> {
        let cached = self
            .tool_status
            .lock()
            .ok()
            .and_then(|t| t.capabilities.clone());
        if let Some(ref caps) = cached {
            let ff = Path::new(&caps.ffmpeg_path);
            let fp = Path::new(&caps.ffprobe_path);
            let ff_ok = !ff.is_absolute() || ff.is_file();
            let fp_ok = !fp.is_absolute() || fp.is_file();
            if ff_ok && fp_ok {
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

            if final_p.exists() {
                if let Ok(fp) = capture_file_identity(final_p) {
                    if fp.file_id == intent.staged_file_id && fp.size_bytes == intent.staged_size {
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
                    if fp.file_id == intent.staged_file_id && fp.size_bytes == intent.staged_size {
                        if intent.state == "awaiting_confirmation" {
                            if let Ok(Some(mut job)) = self.db.get_job(&intent.job_id) {
                                job.status = JobStatus::NeedsAttention;
                                job.output_bytes = Some(intent.staged_size);
                                job.error_stage = Some("confirm_replace".to_string());
                                job.error_message = Some(
                                    "Encoded & verified before restart. Compare and confirm how to finalize."
                                        .to_string(),
                                );
                                job.updated_at = Utc::now().timestamp();
                                let _ = self.db.upsert_job(&job);
                            }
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
                        "Uncertain publication state across restart; staged output missing."
                            .to_string(),
                    );
                    job.updated_at = Utc::now().timestamp();
                    let _ = self.db.upsert_job(&job);
                }
            }
        }

        // 2. Reconcile stale active attempts & remove ONLY tracked orphaned staging files
        for (attempt_id, job_id, staging_dir, partial_path) in self.db.list_stale_attempts()? {
            let _ = self
                .db
                .record_attempt_finish(&attempt_id, None, "interrupted");
            let p = Path::new(&partial_path);
            if p.is_file() && partial_path.contains(".ffq-staging") {
                let _ = std::fs::remove_file(p);
            }
            let sd = Path::new(&staging_dir);
            // Non-recursive remove_dir only deletes the staging folder when empty,
            // preserving any unexpected user files inside it for inspection.
            if sd.is_dir() && staging_dir.contains(".ffq-staging") {
                let _ = std::fs::remove_dir(sd);
            }
            if let Ok(Some(mut job)) = self.db.get_job(&job_id) {
                if matches!(
                    job.status,
                    JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying
                ) {
                    job.status = JobStatus::Interrupted;
                    job.status_reason = Some("Interrupted by previous exit".to_string());
                    job.updated_at = Utc::now().timestamp();
                    let _ = self.db.upsert_job(&job);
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

            if q.is_running || has_waiting_ready || was_interrupted_retried {
                if auto_resume_queue
                    && (q.is_running || !q.is_paused || was_interrupted_retried)
                    && has_waiting_ready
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
        if resumed_any_queue {
            self.wake_scheduler();
        }

        // 5. Reconcile cleanup intents & organizer operations
        reconcile_cleanup_intents_on_launch(&self.db)?;
        crate::organize::reconcile_organizer_on_launch(&self.db)?;
        Ok(())
    }

    pub fn start_background_loop(self: &Arc<Self>) {
        let sched = self.clone();
        std::thread::spawn(move || {
            struct WorkerSlotGuard {
                sched: Arc<Scheduler>,
                job_id: String,
                dest_key: String,
                queue_id: String,
            }
            impl Drop for WorkerSlotGuard {
                fn drop(&mut self) {
                    if let Ok(mut g) = self.sched.in_flight_jobs.lock() {
                        g.remove(&self.job_id);
                    }
                    if let Ok(mut g) = self.sched.in_flight_dests.lock() {
                        g.remove(&self.dest_key);
                    }
                    if let Ok(mut g) = self.sched.in_flight_queues.lock() {
                        if let Some(cnt) = g.get_mut(&self.queue_id) {
                            *cnt = cnt.saturating_sub(1);
                            if *cnt == 0 {
                                g.remove(&self.queue_id);
                            }
                        }
                    }
                    let remaining = self.sched.active_workers.fetch_sub(1, Ordering::AcqRel) - 1;
                    if remaining == 0 {
                        self.sched.release_power_assertion();
                    }
                    self.sched.emit_snapshot_changed();
                    self.sched.wake_scheduler();
                }
            }

            let mut rr_cursor: usize = 0;
            let mut idle_ticks: u32 = 0;
            loop {
                let active_now = sched.active_workers.load(Ordering::Acquire);
                if active_now == 0 {
                    // Handle queued 15-second sample preview when no encode workers are occupying the budget
                    let sample_req = sched.pending_sample.lock().ok().and_then(|mut g| g.take());
                    if let Some(req) = sample_req {
                        idle_ticks = 0;
                        sched.execute_sample_request(req);
                        continue;
                    }
                }

                let mut dispatched_any = false;
                while sched.active_workers.load(Ordering::Acquire)
                    < sched.get_parallel_encode_limit()
                {
                    let Some((queue, job)) = sched.pick_next_job(&mut rr_cursor) else {
                        break;
                    };
                    idle_ticks = 0;
                    dispatched_any = true;
                    let dest_key = if job.output_mode == OutputMode::ReplaceOriginal {
                        job.source_path.to_ascii_lowercase()
                    } else {
                        job.destination_path.to_ascii_lowercase()
                    };
                    if let Ok(mut g) = sched.in_flight_jobs.lock() {
                        g.insert(job.id.clone());
                    }
                    if let Ok(mut g) = sched.in_flight_dests.lock() {
                        g.insert(dest_key.clone());
                    }
                    if let Ok(mut g) = sched.in_flight_queues.lock() {
                        *g.entry(queue.id.clone()).or_insert(0) += 1;
                    }
                    sched.active_workers.fetch_add(1, Ordering::AcqRel);

                    let sched_w = sched.clone();
                    let job_id = job.id.clone();
                    let queue_id = queue.id.clone();
                    std::thread::spawn(move || {
                        let _guard = WorkerSlotGuard {
                            sched: sched_w.clone(),
                            job_id,
                            dest_key,
                            queue_id,
                        };
                        sched_w.execute_job(queue, job);
                    });
                }

                if dispatched_any {
                    continue;
                }

                if sched.active_workers.load(Ordering::Acquire) == 0 {
                    sched.release_power_assertion();
                    idle_ticks = idle_ticks.saturating_add(1);
                    if idle_ticks == 30 {
                        let _ = crate::intelligence::unload_idle_ml_models();
                    }
                }
                let (lock, cv) = &*sched.notify_pair;
                if let Ok(mut signaled) = lock.lock() {
                    if !*signaled {
                        let (g, _) = cv
                            .wait_timeout(signaled, std::time::Duration::from_secs(2))
                            .unwrap_or_else(|e| e.into_inner());
                        signaled = g;
                    }
                    *signaled = false;
                }
            }
        });
    }

    fn execute_sample_request(&self, req: PendingSampleRequest) {
        let ff_opt = self
            .ensure_valid_tool_capabilities()
            .map(|c| PathBuf::from(&c.ffmpeg_path));
        let Some(ffmpeg_path) = ff_opt else {
            return;
        };
        let Ok(Some(job)) = self.db.get_job(&req.job_id) else {
            return;
        };
        if let Ok(mut br) = self.busy_reason.lock() {
            *br = Some(format!(
                "Encoding 15s preview sample for {}",
                job.source_rel_path
            ));
        }
        let state = self
            .previews
            .run_sample_encode(&ffmpeg_path, &job, req.start_secs);
        if let Ok(mut br) = self.busy_reason.lock() {
            *br = None;
        }
        for (tag, opt_path) in [
            ("orig", state.original_sample_path.as_deref()),
            ("enc", state.encoded_sample_path.as_deref()),
        ] {
            if let Some(p_str) = opt_path {
                let p = std::path::Path::new(p_str);
                if let Ok(meta) = std::fs::metadata(p) {
                    let cache_key = format!("sample:{}:{}", job.id, tag);
                    crate::cache::register_cache_entry(
                        &self.db,
                        &cache_key,
                        "sample_previews",
                        p,
                        Some("job"),
                        Some(&job.id),
                        meta.len(),
                    );
                }
            }
        }
        self.emit_event(
            "sample_preview_updated",
            serde_json::to_value(&state).unwrap_or_default(),
        );
        self.emit_snapshot_changed();
    }

    fn pick_next_job(&self, rr_cursor: &mut usize) -> Option<(QueueTab, JobRecord)> {
        let mut queues = self.db.list_queues().ok()?;
        if queues.is_empty() {
            return None;
        }
        let n = queues.len();
        let blocked = self.blocked_volumes.lock().ok()?.clone();
        let in_flight_jobs = self
            .in_flight_jobs
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        let in_flight_dests = self
            .in_flight_dests
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        let in_flight_queues = self
            .in_flight_queues
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        let max_parallel = self.get_parallel_encode_limit();
        let active_workers_now = self.active_workers.load(Ordering::Acquire);
        let tools_caps = self
            .tool_status
            .lock()
            .ok()
            .and_then(|t| t.capabilities.clone());

        for offset in 0..n {
            let idx = (*rr_cursor + offset) % n;
            let mut q = queues[idx].clone();
            if q.tab_type != TabType::Encode
                || !q.is_running
                || q.is_paused
                || q.pause_after_current
            {
                continue;
            }
            let mut found_ready: Option<JobRecord> = None;
            let mut has_pending_work = in_flight_queues.get(&q.id).copied().unwrap_or(0) > 0;
            let mut block_reason: Option<String> = None;
            let mut cand_offset = 0usize;
            const CAND_BATCH: usize = 32;

            loop {
                let cands = self
                    .db
                    .list_pending_candidates_for_queue(&q.id, cand_offset, CAND_BATCH)
                    .ok()?;
                if cands.is_empty() {
                    break;
                }
                let batch_len = cands.len();
                for c in &cands {
                    if !c.plan_is_ready {
                        continue;
                    }
                    has_pending_work = true;
                    if in_flight_jobs.contains(&c.id) {
                        continue;
                    }
                    if let Some(ref vid) = c.dest_volume_id {
                        if let Some(reason) = blocked.get(vid) {
                            block_reason = Some(reason.clone());
                            continue;
                        }
                    }
                    match &tools_caps {
                        None => {
                            block_reason = Some(
                                "FFmpeg tools missing — click Locate FFmpeg tools".to_string(),
                            );
                            continue;
                        }
                        Some(caps) if c.recipe.family == PresetFamily::Archive => {
                            let enc_ok = match c.recipe.codec {
                                VideoCodec::Hevc => caps.has_libx265,
                                VideoCodec::Av1 => caps.has_libsvtav1,
                            };
                            if !enc_ok {
                                block_reason = Some(format!(
                                    "Required encoder {} is not available in current FFmpeg build",
                                    c.recipe.codec.encoder_name()
                                ));
                                continue;
                            }
                        }
                        _ => {}
                    }
                    if let Ok(Some(full_job)) = self.db.get_job(&c.id) {
                        let dest_key = if full_job.output_mode == OutputMode::ReplaceOriginal {
                            full_job.source_path.to_ascii_lowercase()
                        } else {
                            full_job.destination_path.to_ascii_lowercase()
                        };
                        if in_flight_dests.contains(&dest_key) {
                            continue;
                        }
                        // Claim atomically before returning the clone to the worker. Rescan
                        // treats Probing as active, so it cannot rebind paths in this gap.
                        if let Ok(Some(claimed_job)) = self.db.claim_job_for_dispatch(&c.id) {
                            found_ready = Some(claimed_job);
                        }
                        break;
                    }
                }
                if found_ready.is_some() || batch_len < CAND_BATCH {
                    break;
                }
                cand_offset += batch_len;
            }

            if let Some(job) = found_ready {
                *rr_cursor = (idx + 1) % n;
                if active_workers_now + 1 >= max_parallel {
                    // Only show waiting reason on other running queues once all parallel slots fill
                    for (o_idx, oq) in queues.iter_mut().enumerate() {
                        if o_idx != idx
                            && oq.is_running
                            && !oq.is_paused
                            && in_flight_queues.get(&oq.id).copied().unwrap_or(0) == 0
                        {
                            oq.waiting_reason =
                                Some(format!("Waiting for {} to finish its current file", q.name));
                            let _ = self.db.upsert_queue(oq);
                        } else if o_idx == idx && q.waiting_reason.is_some() {
                            q.waiting_reason = None;
                            let _ = self.db.upsert_queue(&q);
                        }
                    }
                } else if q.waiting_reason.is_some() {
                    q.waiting_reason = None;
                    let _ = self.db.upsert_queue(&q);
                }
                return Some((q, job));
            } else {
                if !has_pending_work {
                    q.is_running = false;
                    q.pause_after_current = false;
                    q.waiting_reason = None;
                    let _ = self.db.upsert_queue(&q);
                    self.emit_snapshot_changed();
                } else if block_reason.is_some() && q.waiting_reason != block_reason {
                    q.waiting_reason = block_reason;
                    let _ = self.db.upsert_queue(&q);
                    self.emit_snapshot_changed();
                }
            }
        }

        None
    }

    fn acquire_power_assertion_if_needed(&self, queue: &QueueTab) {
        if !queue.keep_awake {
            return;
        }
        if let Ok(mut pa) = self.power_assertion.lock() {
            if pa.is_none() {
                if let Ok(a) = PowerAssertion::acquire("Media Shack overnight encoding") {
                    *pa = Some(a);
                }
            }
        }
    }

    fn release_power_assertion(&self) {
        if let Ok(mut pa) = self.power_assertion.lock() {
            *pa = None;
        }
    }

    fn execute_job(&self, mut queue: QueueTab, mut job: JobRecord) {
        self.acquire_power_assertion_if_needed(&queue);

        let Some(caps) = self.ensure_valid_tool_capabilities() else {
            self.release_preflight_claim(&mut job);
            return;
        };
        let ffmpeg_path = PathBuf::from(&caps.ffmpeg_path);
        let ffprobe_path = PathBuf::from(&caps.ffprobe_path);

        // 1. Pre-encode source & destination volume re-checks
        let src_path = Path::new(&job.source_path);
        let dest_path = PathBuf::from(&job.destination_path);
        let dest_parent = dest_path.parent().unwrap_or_else(|| Path::new("."));

        let fp_res = if job
            .source_fingerprint
            .as_ref()
            .and_then(|p| p.full_blake3.as_ref())
            .is_some()
        {
            capture_file_identity_with_blake3(src_path)
        } else {
            capture_file_identity(src_path)
        };
        match fp_res {
            Ok(fp) => {
                if let Some(ref prev_fp) = job.source_fingerprint {
                    if !source_fingerprint_matches(prev_fp, &fp) {
                        job.plan = None;
                        job.consent_id = None;
                        self.mark_job_failed(
                            &mut queue,
                            &mut job,
                            "preflight",
                            "Source file changed or was replaced since import. Plan and cleanup consent invalidated; retry with fresh preflight.",
                            "",
                        );
                        return;
                    }
                }
                job.source_fingerprint = Some(fp);
            }
            Err(e) => {
                self.mark_job_failed(
                    &mut queue,
                    &mut job,
                    "preflight",
                    &format!("Source unavailable: {e}"),
                    "",
                );
                return;
            }
        }

        // Check destination regex, aliasing, writability, and volume identity BEFORE encoding
        if let Err(e) = apply_output_regex_to_stem("check", &queue.output_config) {
            job.status = JobStatus::NeedsAttention;
            job.error_stage = Some("preflight".to_string());
            job.error_message = Some(e);
            job.updated_at = Utc::now().timestamp();
            let _ = self.db.upsert_job(&job);
            self.emit_snapshot_changed();
            return;
        }
        if job.output_mode == OutputMode::TemplateFolder && dest_path == src_path {
            job.status = JobStatus::NeedsAttention;
            job.error_stage = Some("preflight".to_string());
            job.error_message = Some(
                "Destination path matches source path. Switch to Replace Original mode or adjust output template."
                    .to_string(),
            );
            job.updated_at = Utc::now().timestamp();
            let _ = self.db.upsert_job(&job);
            self.emit_snapshot_changed();
            return;
        }
        if let Ok(caps) = destination_capabilities(dest_parent) {
            if caps.is_read_only || !caps.is_writable {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(format!(
                    "Destination filesystem ({}, {}) is read-only or not writable.",
                    caps.fs_type, caps.mount_point
                ));
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
                self.emit_snapshot_changed();
                return;
            }
        }

        // Create destination dir only if volume identity matches!
        // Check nearest existing ancestor's volume_id against recorded dest_volume_id
        let vol_stats = match disk_space_for_path(dest_parent) {
            Ok(vs) => vs,
            Err(e) => {
                if let Some(ref vid) = job.dest_volume_id {
                    if let Ok(mut bv) = self.blocked_volumes.lock() {
                        bv.insert(vid.clone(), format!("Destination drive unavailable: {e}"));
                    }
                }
                self.set_queue_waiting_reason(
                    &queue.id,
                    Some(format!("Waiting for destination drive: {e}")),
                );
                self.release_preflight_claim(&mut job);
                self.emit_snapshot_changed();
                return;
            }
        };

        if let Some(ref expected_vid) = job.dest_volume_id {
            if &vol_stats.volume_id != expected_vid {
                let reason = format!(
                    "Destination drive disconnected or remounted (expected {expected_vid}, found {}). Refusing to write to fallback local mount.",
                    vol_stats.volume_id
                );
                if let Ok(mut bv) = self.blocked_volumes.lock() {
                    bv.insert(expected_vid.clone(), reason.clone());
                }
                self.set_queue_waiting_reason(
                    &queue.id,
                    Some("Waiting for destination drive".to_string()),
                );
                self.release_preflight_claim(&mut job);
                self.emit_snapshot_changed();
                return;
            }
        } else {
            job.dest_volume_id = Some(vol_stats.volume_id.clone());
        }

        let reserve_bytes = self
            .db
            .get_volume_reserve(&vol_stats.volume_id)
            .ok()
            .flatten()
            .unwrap_or(0);
        if reserve_bytes > 0 && vol_stats.free_bytes < reserve_bytes {
            let reason = format!(
                "Waiting for space on {} (free {} < reserve {})",
                vol_stats.mount_point,
                format_bytes_short(vol_stats.free_bytes),
                format_bytes_short(reserve_bytes)
            );
            if let Ok(mut bv) = self.blocked_volumes.lock() {
                bv.insert(vol_stats.volume_id.clone(), reason.clone());
            }
            self.set_queue_waiting_reason(&queue.id, Some(reason));
            self.release_preflight_claim(&mut job);
            self.emit_snapshot_changed();
            return;
        }
        // Working-space coexistence budget check (when source is > 10 MiB)
        let working_needed = if job.recipe.family == PresetFamily::Remux {
            job.input_bytes
        } else {
            job.input_bytes / 2
        };
        if job.input_bytes > 10 * 1024 * 1024
            && vol_stats.free_bytes.saturating_sub(reserve_bytes) < working_needed
        {
            let reason = format!(
                "Waiting for working space on {} (free above reserve {} < needed {})",
                vol_stats.mount_point,
                format_bytes_short(vol_stats.free_bytes.saturating_sub(reserve_bytes)),
                format_bytes_short(working_needed)
            );
            if let Ok(mut bv) = self.blocked_volumes.lock() {
                bv.insert(vol_stats.volume_id.clone(), reason.clone());
            }
            self.set_queue_waiting_reason(&queue.id, Some(reason));
            self.release_preflight_claim(&mut job);
            self.emit_snapshot_changed();
            return;
        }

        // 2. Record attempt before spawning FFmpeg
        let attempt_id = Uuid::new_v4().to_string();
        let has_custom_dest = job.output_mode == OutputMode::ReplaceOriginal
            || queue
                .output_config
                .path_template
                .as_deref()
                .map(|t| !t.trim().is_empty())
                .unwrap_or(false);
        let dest_root_for_staging = if has_custom_dest {
            dest_parent
                .ancestors()
                .find(|p| !p.as_os_str().is_empty() && p.is_dir())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| dest_parent.to_path_buf())
        } else {
            queue
                .destination_root
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| dest_parent.to_path_buf())
        };
        let staging_dir = dest_root_for_staging.join(".ffq-staging").join(&attempt_id);
        let partial_path = staging_dir.join(format!(
            "part.{}.{}.ffq-part",
            attempt_id,
            job.recipe.container.ext()
        ));

        if let Err(e) = self.db.record_attempt_start(
            &attempt_id,
            &job.id,
            &queue.id,
            &staging_dir.to_string_lossy(),
            &partial_path.to_string_lossy(),
        ) {
            self.mark_job_failed(&mut queue, &mut job, "attempt_init", &e, "");
            return;
        }

        job.status = JobStatus::Encoding;
        job.status_reason = None;
        job.error_stage = None;
        job.error_message = None;
        job.current_attempt_id = Some(attempt_id.clone());
        job.tool_versions = Some(format!(
            "{} | {}",
            caps.ffmpeg_version, caps.ffprobe_version
        ));
        job.updated_at = Utc::now().timestamp();
        let _ = self.db.upsert_job(&job);
        self.emit_snapshot_changed();

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let suspend_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut flags) = self.active_cancel_flags.lock() {
            flags.insert(job.id.clone(), cancel_flag.clone());
        }
        if let Ok(mut flags) = self.active_suspend_flags.lock() {
            flags.insert(job.id.clone(), suspend_flag.clone());
        }
        if let Ok(mut cf) = self.active_cancel_flag.lock() {
            *cf = Some((job.id.clone(), cancel_flag.clone()));
        }

        let pkt_buf = if cfg!(unix)
            && job.recipe.container == ContainerFormat::Mp4
            && job.recipe.family == PresetFamily::Archive
        {
            Some(PreviewPacketBuffer::new())
        } else {
            None
        };
        self.previews.set_active_encode_source(
            &job.id,
            &partial_path,
            job.recipe.container,
            pkt_buf.clone(),
        );
        self.previews
            .set_active_encode_source_path(&job.id, Path::new(&job.source_path));

        let progress_arc = self.active_progress.clone();
        let progresses_arc = self.active_progresses.clone();
        let speed_hist_arc = self.active_speed_history.clone();
        if let Ok(mut sh) = speed_hist_arc.lock() {
            sh.clear();
        }
        let previews_for_cb = self.previews.clone();
        let sink_arc = self.event_sink.clone();
        let preview_pipe_dir = self.previews.preview_dir.clone();
        let encode_started = std::time::Instant::now();

        let outcome = run_ffmpeg_attempt_with_pid(
            RunEncodeParams {
                ffmpeg_path: &ffmpeg_path,
                job: &job,
                attempt_id: &attempt_id,
                staging_dir: &staging_dir,
                partial_path: &partial_path,
                priority: queue.priority,
                reserve_bytes,
                early_abort: if queue.output_config.early_abort_enabled
                    && job.recipe.family == PresetFamily::Archive
                {
                    Some(EarlyAbortPolicy {
                        check_at_pct: queue.output_config.early_abort_check_pct.clamp(1, 90),
                        min_savings_pct: queue
                            .output_config
                            .early_abort_min_savings_pct
                            .clamp(0, 95),
                    })
                } else {
                    None
                },
                cancel_flag: &cancel_flag,
                suspend_flag: Some(&suspend_flag),
                preview_pipe_dir: Some(&preview_pipe_dir),
                preview_buffer: pkt_buf,
                on_progress: Box::new(move |ev| {
                    previews_for_cb.update_live_media_time(ev.out_time_secs);
                    if let Ok(mut map) = progresses_arc.lock() {
                        map.insert(ev.job_id.clone(), ev.clone());
                    }
                    if let Ok(mut ap) = progress_arc.lock() {
                        *ap = Some(ev.clone());
                    }
                    if let Some(sp) = ev.speed {
                        if let Ok(mut sh) = speed_hist_arc.lock() {
                            sh.push(SpeedSample {
                                elapsed_secs: ev.elapsed_secs,
                                out_time_secs: ev.out_time_secs,
                                speed: sp,
                                fps: ev.fps,
                                bytes_written: ev.bytes_written,
                                est_final_ratio: ev.est_final_ratio,
                            });
                            if sh.len() > 240 {
                                // Thin older points by keeping every 2nd sample so timeline stays full-range
                                let mut compacted = Vec::with_capacity(140);
                                for (i, item) in sh.iter().enumerate() {
                                    if i % 2 == 0 || i + 1 == sh.len() {
                                        compacted.push(item.clone());
                                    }
                                }
                                *sh = compacted;
                            }
                        }
                    }
                    if let Ok(sink) = sink_arc.lock() {
                        if let Some(ref f) = *sink {
                            f(
                                "job_progress",
                                serde_json::to_value(&ev).unwrap_or_default(),
                            );
                        }
                    }
                }),
            },
            Some(&self.active_encode_pids),
        );

        self.previews.clear_active_encode_source();
        if let Ok(mut flags) = self.active_cancel_flags.lock() {
            flags.remove(&job.id);
        }
        if let Ok(mut flags) = self.active_suspend_flags.lock() {
            flags.remove(&job.id);
        }
        if let Ok(mut cf) = self.active_cancel_flag.lock() {
            if cf.as_ref().map(|(id, _)| id == &job.id).unwrap_or(false) {
                *cf = self
                    .active_cancel_flags
                    .lock()
                    .ok()
                    .and_then(|flags| flags.iter().next().map(|(k, v)| (k.clone(), v.clone())));
            }
        }
        let last_progress = self
            .active_progresses
            .lock()
            .ok()
            .and_then(|m| m.get(&job.id).cloned());
        if let Ok(mut map) = self.active_progresses.lock() {
            map.remove(&job.id);
        }
        if let Ok(mut ap) = self.active_progress.lock() {
            if ap.as_ref().map(|p| p.job_id == job.id).unwrap_or(true) {
                *ap = self
                    .active_progresses
                    .lock()
                    .ok()
                    .and_then(|m| m.values().next().cloned());
            }
        }
        if !self.has_active_encode() {
            if let Ok(mut sh) = self.active_speed_history.lock() {
                sh.clear();
            }
        }

        let attempt_elapsed_secs = encode_started.elapsed().as_secs_f64();
        match outcome {
            EncodeRunOutcome::Canceled {
                diagnostics,
                preserved_partial_path,
                preserved_partial_bytes,
            } => {
                let _ = self.db.record_attempt_finish(&attempt_id, None, "canceled");
                let (saved_out_bytes, reason) = format_canceled_stats_summary(
                    &job,
                    last_progress.as_ref(),
                    attempt_elapsed_secs,
                );
                job.status = JobStatus::Canceled;
                job.encode_elapsed_secs = Some(attempt_elapsed_secs);
                job.staged_path = preserved_partial_path.map(|p| p.to_string_lossy().to_string());
                job.staged_bytes = preserved_partial_bytes;
                if saved_out_bytes.is_some() {
                    job.output_bytes = saved_out_bytes;
                }
                job.status_reason = Some(reason);
                job.diagnostics = Some(diagnostics);
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
            }
            EncodeRunOutcome::EarlyAbortedBelowSavings {
                progress_pct,
                est_savings_pct,
                required_savings_pct,
                est_output_bytes,
                diagnostics,
            } => {
                let _ = self
                    .db
                    .record_attempt_finish(&attempt_id, None, "below_savings_early");
                let delta_str = if est_savings_pct >= 0.0 {
                    format!("{est_savings_pct:.1}% smaller")
                } else {
                    format!("+{:.1}% larger", -est_savings_pct)
                };
                job.status = JobStatus::BelowSavingsTarget;
                job.encode_elapsed_secs = Some(attempt_elapsed_secs);
                job.output_bytes = Some(est_output_bytes);
                job.cleanup_outcome = CleanupOutcome::Kept;
                job.status_reason = Some(format!(
                    "Skipped at {progress_pct:.0}% · est. {delta_str} (< {required_savings_pct}% required) · original kept"
                ));
                job.diagnostics = Some(diagnostics);
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
            }
            EncodeRunOutcome::DiskReserveCrossed {
                free_bytes,
                reserve_bytes,
                diagnostics,
            } => {
                let _ = self
                    .db
                    .record_attempt_finish(&attempt_id, None, "reserve_crossed");
                let reason = format!(
                    "Stopped: destination free space ({}) crossed reserve ({}). Choose another destination or free space to retry.",
                    format_bytes_short(free_bytes),
                    format_bytes_short(reserve_bytes)
                );
                if let Ok(mut bv) = self.blocked_volumes.lock() {
                    bv.insert(vol_stats.volume_id.clone(), reason.clone());
                }
                job.status = JobStatus::NeedsAttention;
                job.encode_elapsed_secs = Some(attempt_elapsed_secs);
                job.error_stage = Some("disk_space".to_string());
                job.error_message = Some(reason.clone());
                job.diagnostics = Some(diagnostics);
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
                self.set_queue_waiting_reason(&queue.id, Some(reason));
            }
            EncodeRunOutcome::Failed {
                exit_code,
                error_message,
                diagnostics,
            } => {
                let _ = self
                    .db
                    .record_attempt_finish(&attempt_id, exit_code, "failed");
                job.encode_elapsed_secs = Some(attempt_elapsed_secs);
                self.mark_job_failed(
                    &mut queue,
                    &mut job,
                    "encoding",
                    &error_message,
                    &diagnostics,
                );
            }
            EncodeRunOutcome::Finished {
                staging_dir,
                partial_path,
                diagnostics,
            } => {
                job.encode_elapsed_secs = Some(attempt_elapsed_secs);
                let _ = self
                    .db
                    .record_attempt_finish(&attempt_id, Some(0), "encoded");
                self.verify_and_publish(
                    &mut queue,
                    &mut job,
                    &attempt_id,
                    &ffmpeg_path,
                    &ffprobe_path,
                    &staging_dir,
                    &partial_path,
                    &vol_stats.volume_id,
                    reserve_bytes,
                    &diagnostics,
                );
            }
        }

        // Respect Pause after current file
        if let Ok(Some(mut latest_q)) = self.db.get_queue(&queue.id) {
            if latest_q.pause_after_current {
                latest_q.pause_after_current = false;
                latest_q.is_paused = true;
                latest_q.waiting_reason = Some("Paused by you".to_string());
                let _ = self.db.upsert_queue(&latest_q);
            }
        }

        self.emit_snapshot_changed();
    }

    #[allow(clippy::too_many_arguments)]
    fn verify_and_publish(
        &self,
        queue: &mut QueueTab,
        job: &mut JobRecord,
        attempt_id: &str,
        ffmpeg_path: &Path,
        ffprobe_path: &Path,
        staging_dir: &Path,
        partial_path: &Path,
        dest_volume_id: &str,
        reserve_bytes: u64,
        diagnostics: &str,
    ) {
        job.status = JobStatus::Verifying;
        job.updated_at = Utc::now().timestamp();
        let _ = self.db.upsert_job(job);
        self.emit_snapshot_changed();

        let Some(ref src_probe) = job.probe else {
            let _ = std::fs::remove_file(partial_path);
            let _ = std::fs::remove_dir_all(staging_dir);
            self.mark_job_failed(
                queue,
                job,
                "verifying",
                "Missing source probe metadata",
                diagnostics,
            );
            return;
        };
        let Some(ref plan) = job.plan else {
            let _ = std::fs::remove_file(partial_path);
            let _ = std::fs::remove_dir_all(staging_dir);
            self.mark_job_failed(queue, job, "verifying", "Missing track plan", diagnostics);
            return;
        };

        let require_full_decode =
            queue.full_decode_verify || job.cleanup_policy == CleanupPolicy::TrashAfterEachFile;

        let report = verify_staged_output(
            ffprobe_path,
            ffmpeg_path,
            Path::new(&job.source_path),
            src_probe,
            partial_path,
            &job.recipe,
            plan,
            require_full_decode,
        );

        if !report.passed {
            let _ = std::fs::remove_file(partial_path);
            let _ = std::fs::remove_dir_all(staging_dir);
            self.mark_job_failed(
                queue,
                job,
                "verifying",
                &format!("{}: {}", report.summary, report.details),
                diagnostics,
            );
            return;
        }

        // Minimum size reduction check (evaluated after verification and before publication)
        if job.min_savings_enabled {
            let threshold_bps = (job.min_savings_pct.clamp(0.0, 99.0) * 100.0).round() as u128;
            let max_allowed_bps = 10_000u128.saturating_sub(threshold_bps);
            let lhs = (report.output_bytes as u128) * 10_000u128;
            let rhs = (job.input_bytes as u128) * max_allowed_bps;
            let pct_failed = lhs > rhs;
            let min_saved_bytes = (job.min_savings_mb.max(0.0) * 1_048_576.0).round() as u64;
            let actual_saved_bytes = job.input_bytes.saturating_sub(report.output_bytes);
            let mb_failed = min_saved_bytes > 0 && actual_saved_bytes < min_saved_bytes;
            if pct_failed || mb_failed {
                let _ = std::fs::remove_file(partial_path);
                let _ = std::fs::remove_dir_all(staging_dir);
                job.status = JobStatus::BelowSavingsTarget;
                job.output_bytes = Some(report.output_bytes);
                job.status_reason = Some(if job.min_savings_mb > 0.0 {
                    format!(
                        "Below savings target ({:.1}% & {:.0} MB required) · original kept",
                        job.min_savings_pct, job.min_savings_mb
                    )
                } else {
                    format!(
                        "Below savings target ({:.1}% required) · original kept",
                        job.min_savings_pct
                    )
                });
                job.cleanup_outcome = CleanupOutcome::Kept;
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(job);
                return;
            }
        }

        // Persist staged output intent immediately after verification so staged file is always recoverable
        let staged_fp = match capture_file_identity(partial_path) {
            Ok(fp) => fp,
            Err(e) => {
                self.mark_job_failed(
                    queue,
                    job,
                    "publishing",
                    &format!("Staged file identity error: {e}"),
                    diagnostics,
                );
                return;
            }
        };

        let intent_id = Uuid::new_v4().to_string();
        let mut final_dest = PathBuf::from(&job.destination_path);
        if let Err(e) = self.db.save_publish_intent(
            &intent_id,
            &job.id,
            attempt_id,
            &partial_path.to_string_lossy(),
            &staged_fp.volume_id,
            &staged_fp.file_id,
            report.output_bytes,
            &final_dest.to_string_lossy(),
        ) {
            let reason = format!(
                "Failed recording durable publish intent before publication ({e}); verified staged output preserved for retry."
            );
            job.status = JobStatus::NeedsAttention;
            job.staged_path = Some(partial_path.to_string_lossy().to_string());
            job.staged_bytes = Some(report.output_bytes);
            job.output_bytes = Some(report.output_bytes);
            job.error_stage = Some("publishing".to_string());
            job.error_message = Some(reason);
            job.diagnostics = Some(diagnostics.to_string());
            job.updated_at = Utc::now().timestamp();
            let _ = self.db.upsert_job(job);
            self.emit_snapshot_changed();
            return;
        }

        // Final free-space & volume identity recheck before publication (preserve staged file on trouble!)
        let dest_parent = final_dest.parent().unwrap_or_else(|| Path::new("."));
        if let Ok(vs) = disk_space_for_path(dest_parent) {
            if vs.volume_id != dest_volume_id {
                let reason = "Destination drive changed before publication; staged output preserved for review.".to_string();
                if let Ok(mut bv) = self.blocked_volumes.lock() {
                    bv.insert(dest_volume_id.to_string(), reason.clone());
                }
                let _ = self
                    .db
                    .update_publish_intent_state(&intent_id, "needs_attention", None);
                job.status = JobStatus::NeedsAttention;
                job.output_bytes = Some(report.output_bytes);
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(reason);
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(job);
                return;
            }
            if reserve_bytes > 0 && vs.free_bytes < reserve_bytes {
                let reason = "Destination free space below reserve before publication; staged output preserved.".to_string();
                if let Ok(mut bv) = self.blocked_volumes.lock() {
                    bv.insert(dest_volume_id.to_string(), reason.clone());
                }
                let _ = self
                    .db
                    .update_publish_intent_state(&intent_id, "needs_attention", None);
                job.status = JobStatus::NeedsAttention;
                job.output_bytes = Some(report.output_bytes);
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(reason);
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(job);
                return;
            }
        }

        // Durable publication
        job.status = JobStatus::Publishing;
        job.updated_at = Utc::now().timestamp();
        let _ = self.db.upsert_job(job);
        self.emit_snapshot_changed();

        if job.output_mode == OutputMode::ReplaceOriginal {
            let src_path = PathBuf::from(&job.source_path);
            if job.replace_behavior == ReplaceBehavior::KeepForComparison {
                if !crate::platform::paths_refer_to_same_file(&src_path, &final_dest)
                    && !final_dest.exists()
                {
                    match publish_staged_file(partial_path, &final_dest, true) {
                        PublishOutcome::Published => {
                            let _ =
                                self.db
                                    .update_publish_intent_state(&intent_id, "published", None);
                            let _ = std::fs::remove_dir_all(staging_dir);
                            job.status = JobStatus::NeedsAttention;
                            job.output_bytes = Some(report.output_bytes);
                            job.output_fingerprint =
                                capture_file_identity_with_blake3(&final_dest).ok();
                            job.full_decode_verified = report.full_decode_verified;
                            job.error_stage = Some("confirm_replace".to_string());
                            job.error_message = Some(
                                "Encoded output saved alongside original. Compare quality before removing original."
                                    .to_string(),
                            );
                            job.cleanup_outcome = CleanupOutcome::Pending;
                            job.diagnostics = Some(diagnostics.to_string());
                            job.updated_at = Utc::now().timestamp();
                            let _ = self.db.upsert_job(job);
                            return;
                        }
                        PublishOutcome::DestinationExists | PublishOutcome::Error(_) => {}
                    }
                }
                let _ =
                    self.db
                        .update_publish_intent_state(&intent_id, "awaiting_confirmation", None);
                job.status = JobStatus::NeedsAttention;
                job.staged_path = Some(partial_path.to_string_lossy().to_string());
                job.staged_bytes = Some(report.output_bytes);
                job.output_bytes = Some(report.output_bytes);
                job.full_decode_verified = report.full_decode_verified;
                job.error_stage = Some("confirm_replace".to_string());
                job.error_message = Some(
                    "Encoded & verified. Compare Original vs Encoded before replacing (staged file preserved)."
                        .to_string(),
                );
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(job);
                return;
            }

            // Recheck protection immediately before automatic replacement mutates either path
            // (covers protection enabled before enqueue as well as toggled while encoding).
            let src_fp_for_protect = job
                .source_fingerprint
                .clone()
                .or_else(|| capture_file_identity(&src_path).ok());
            match crate::cleanup::is_file_protected(
                &self.db,
                Some(&src_path),
                src_fp_for_protect.as_ref(),
            ) {
                Ok(true) => {
                    let _ =
                        self.db
                            .update_publish_intent_state(&intent_id, "needs_attention", None);
                    job.status = JobStatus::NeedsAttention;
                    job.staged_path = Some(partial_path.to_string_lossy().to_string());
                    job.staged_bytes = Some(report.output_bytes);
                    job.output_bytes = Some(report.output_bytes);
                    job.full_decode_verified = report.full_decode_verified;
                    job.error_stage = Some("publishing".to_string());
                    job.error_message = Some(
                        "Original source file is protected (Protect / Keep Original) and cannot be replaced automatically. Original and verified staged output were preserved."
                            .to_string(),
                    );
                    job.diagnostics = Some(diagnostics.to_string());
                    job.updated_at = Utc::now().timestamp();
                    let _ = self.db.upsert_job(job);
                    return;
                }
                Err(e) => {
                    let _ =
                        self.db
                            .update_publish_intent_state(&intent_id, "needs_attention", None);
                    job.status = JobStatus::NeedsAttention;
                    job.staged_path = Some(partial_path.to_string_lossy().to_string());
                    job.staged_bytes = Some(report.output_bytes);
                    job.output_bytes = Some(report.output_bytes);
                    job.full_decode_verified = report.full_decode_verified;
                    job.error_stage = Some("publishing".to_string());
                    job.error_message = Some(format!(
                        "Cannot verify file protection state before automatic replacement ({e}); original and verified staged output were preserved."
                    ));
                    job.diagnostics = Some(diagnostics.to_string());
                    job.updated_at = Utc::now().timestamp();
                    let _ = self.db.upsert_job(job);
                    return;
                }
                Ok(false) => {}
            }

            // Never overwrite an unrelated existing sibling when the target container changes.
            if !crate::platform::paths_refer_to_same_file(&src_path, &final_dest)
                && final_dest.exists()
            {
                let _ = self
                    .db
                    .update_publish_intent_state(&intent_id, "needs_attention", None);
                job.status = JobStatus::NeedsAttention;
                job.staged_path = Some(partial_path.to_string_lossy().to_string());
                job.staged_bytes = Some(report.output_bytes);
                job.output_bytes = Some(report.output_bytes);
                job.full_decode_verified = report.full_decode_verified;
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(format!(
                    "Destination '{}' already exists as a different sibling file (source is '{}'); refusing to overwrite. Original and verified staged output were preserved — resolve to a fresh filename.",
                    final_dest.display(),
                    src_path.display()
                ));
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(job);
                return;
            }

            let prefer_trash =
                matches!(destination_capabilities(&final_dest), Ok(c) if c.supports_trash);
            match fault_tolerant_replace_file(
                partial_path,
                &src_path,
                &final_dest,
                report.output_bytes,
                job.source_fingerprint.as_ref(),
                prefer_trash,
                false,
            ) {
                Ok(_) => {
                    let _ = self
                        .db
                        .update_publish_intent_state(&intent_id, "published", None);
                    let _ = std::fs::remove_dir_all(staging_dir);
                    self.complete_published_job(
                        job,
                        Some(ffprobe_path),
                        Some(ffmpeg_path),
                        &final_dest,
                        report.output_bytes,
                        report.full_decode_verified,
                        report.summary,
                        diagnostics,
                        true,
                    );
                }
                Err(e) => {
                    let _ = self
                        .db
                        .update_publish_intent_state(&intent_id, "failed", None);
                    job.status = JobStatus::NeedsAttention;
                    job.staged_path = Some(partial_path.to_string_lossy().to_string());
                    job.staged_bytes = Some(report.output_bytes);
                    job.output_bytes = Some(report.output_bytes);
                    job.full_decode_verified = report.full_decode_verified;
                    job.error_stage = Some("publishing".to_string());
                    job.error_message = Some(e);
                    job.diagnostics = Some(diagnostics.to_string());
                    job.updated_at = Utc::now().timestamp();
                    let _ = self.db.upsert_job(job);
                }
            }
            return;
        }

        let mut publish_res = publish_staged_file(partial_path, &final_dest, true);
        if publish_res == PublishOutcome::DestinationExists {
            let mut reserved: HashSet<String> = self
                .db
                .list_all_jobs()
                .unwrap_or_default()
                .into_iter()
                .map(|j| j.destination_path.to_ascii_lowercase())
                .collect();
            let dest_root = queue
                .destination_root
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| final_dest.parent().unwrap_or(Path::new(".")).to_path_buf());
            if let Ok(resolved) = resolve_destination_path_with_config(
                Path::new(&job.source_path),
                Path::new(&job.source_rel_path),
                &dest_root,
                &job.recipe,
                &queue.output_config,
                &mut reserved,
            ) {
                final_dest = resolved;
                job.destination_path = final_dest.to_string_lossy().to_string();
                let _ = self.db.update_publish_intent_state(
                    &intent_id,
                    "pending",
                    Some(&job.destination_path),
                );
                publish_res = publish_staged_file(partial_path, &final_dest, true);
            }
        }

        match publish_res {
            PublishOutcome::Published => {
                let _ = self
                    .db
                    .update_publish_intent_state(&intent_id, "published", None);
                let _ = std::fs::remove_dir_all(staging_dir);
                self.complete_published_job(
                    job,
                    Some(ffprobe_path),
                    Some(ffmpeg_path),
                    &final_dest,
                    report.output_bytes,
                    report.full_decode_verified,
                    report.summary,
                    diagnostics,
                    false,
                );
            }
            PublishOutcome::DestinationExists => {
                let _ = self
                    .db
                    .update_publish_intent_state(&intent_id, "failed", None);
                job.status = JobStatus::NeedsAttention;
                job.output_bytes = Some(report.output_bytes);
                job.full_decode_verified = report.full_decode_verified;
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(
                    "Destination file already exists; staged output preserved for your decision."
                        .to_string(),
                );
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(job);
            }
            PublishOutcome::Error(e) => {
                let _ = self
                    .db
                    .update_publish_intent_state(&intent_id, "failed", None);
                job.status = JobStatus::NeedsAttention;
                job.output_bytes = Some(report.output_bytes);
                job.full_decode_verified = report.full_decode_verified;
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(e);
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(job);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete_published_job(
        &self,
        job: &mut JobRecord,
        ffprobe_path: Option<&Path>,
        ffmpeg_path: Option<&Path>,
        final_dest: &Path,
        output_bytes: u64,
        full_decode_verified: bool,
        summary: String,
        diagnostics: &str,
        replaced_original: bool,
    ) {
        job.status = JobStatus::Completed;
        job.destination_path = final_dest.to_string_lossy().to_string();
        job.output_bytes = Some(output_bytes);
        job.output_fingerprint = if replaced_original {
            capture_file_identity(final_dest).ok()
        } else {
            capture_file_identity_with_blake3(final_dest).ok()
        };
        job.full_decode_verified = full_decode_verified;
        job.error_stage = None;
        job.error_message = None;
        job.status_reason = Some(summary);
        if !diagnostics.is_empty() {
            job.diagnostics = Some(diagnostics.to_string());
        }
        job.cleanup_outcome = if replaced_original {
            CleanupOutcome::Trashed
        } else {
            match job.cleanup_policy {
                CleanupPolicy::KeepOriginals => CleanupOutcome::Kept,
                CleanupPolicy::ReviewAfterCompletion => CleanupOutcome::Pending,
                CleanupPolicy::TrashAfterEachFile => CleanupOutcome::Pending,
            }
        };
        job.completed_at = Some(Utc::now().timestamp());
        job.updated_at = Utc::now().timestamp();
        let _ = self.db.upsert_job(job);

        let rel_type = if job.recipe.family == PresetFamily::Remux {
            "remuxed_from"
        } else {
            "transcoded_from"
        };
        let details = serde_json::json!({
            "job_id": job.id,
            "recipe": job.recipe,
            "input_bytes": job.input_bytes,
            "output_bytes": output_bytes,
        });
        let _ = crate::catalog::register_derived_file(
            &self.db,
            &job.source_path,
            final_dest,
            rel_type,
            details,
            true,
            ffprobe_path,
        );

        if !replaced_original && job.cleanup_policy == CleanupPolicy::TrashAfterEachFile {
            let _guard = self.cleanup_lock.lock();
            let _ = execute_cleanup_for_job(&self.db, ffmpeg_path, &job.id, true);
        }
    }

    fn mark_job_failed(
        &self,
        queue: &mut QueueTab,
        job: &mut JobRecord,
        stage: &str,
        cause: &str,
        diagnostics: &str,
    ) {
        job.status = JobStatus::Failed;
        job.error_stage = Some(stage.to_string());
        job.error_message = Some(cause.to_string());
        if !diagnostics.is_empty() {
            job.diagnostics = Some(diagnostics.to_string());
        }
        job.updated_at = Utc::now().timestamp();
        let _ = self.db.upsert_job(job);

        if let Ok(Some(mut latest_q)) = self.db.get_queue(&queue.id) {
            if latest_q.error_policy == ErrorPolicy::PauseOnFirst {
                latest_q.is_paused = true;
                latest_q.waiting_reason = Some(format!("Paused on error: {cause}"));
                let _ = self.db.upsert_queue(&latest_q);
            }
        }
    }

    fn release_preflight_claim(&self, job: &mut JobRecord) {
        if job.status == JobStatus::Probing {
            let _ = self.db.release_job_dispatch_claim(&job.id);
            job.status = JobStatus::Ready;
        }
    }

    fn set_queue_waiting_reason(&self, queue_id: &str, reason: Option<String>) {
        if let Ok(Some(mut latest_q)) = self.db.get_queue(queue_id) {
            latest_q.waiting_reason = reason;
            let _ = self.db.upsert_queue(&latest_q);
        }
    }

    pub fn retry_job_with_fresh_preflight(&self, job_id: &str) -> Result<JobRecord, String> {
        let mut job = self
            .db
            .get_job(job_id)?
            .ok_or_else(|| "Job not found".to_string())?;
        if !job.status.is_retryable() {
            return Err(
                "Only failed, canceled, interrupted, or needs-attention jobs can be retried."
                    .to_string(),
            );
        }

        let ffprobe_path = self
            .ensure_valid_tool_capabilities()
            .map(|c| PathBuf::from(&c.ffprobe_path))
            .ok_or_else(|| "ffprobe is not configured".to_string())?;

        let src_path = Path::new(&job.source_path);
        let fp = match capture_file_identity(src_path) {
            Ok(fp) => fp,
            Err(e) => {
                let msg = format!("Retry preflight failed: {e}");
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(msg.clone());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
                self.emit_snapshot_changed();
                return Err(msg);
            }
        };
        let probe = match probe_file(&ffprobe_path, src_path) {
            Ok(p) => p,
            Err(e) => {
                let msg = format!("Retry preflight probe failed: {e}");
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(msg.clone());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
                self.emit_snapshot_changed();
                return Err(msg);
            }
        };
        let plan = build_track_plan(src_path, &probe, &job.recipe, &job.compat_overrides);

        // Verify destination volume matches recorded dest_volume_id (never silently fall back to boot drive!)
        let dest_parent = Path::new(&job.destination_path)
            .parent()
            .unwrap_or_else(|| Path::new("."));
        match disk_space_for_path(dest_parent) {
            Ok(vs) => {
                if let Some(ref expected_vid) = job.dest_volume_id {
                    if &vs.volume_id != expected_vid {
                        let msg = format!(
                            "Destination volume is disconnected or remounted (expected {expected_vid}, found {}). Reconnect drive or choose a new destination.",
                            vs.volume_id
                        );
                        job.error_stage = Some("preflight".to_string());
                        job.error_message = Some(msg.clone());
                        job.updated_at = Utc::now().timestamp();
                        let _ = self.db.upsert_job(&job);
                        self.emit_snapshot_changed();
                        return Err(msg);
                    }
                } else {
                    job.dest_volume_id = Some(vs.volume_id);
                }
            }
            Err(e) => {
                let msg = format!("Destination volume unavailable: {e}");
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(msg.clone());
                job.updated_at = Utc::now().timestamp();
                let _ = self.db.upsert_job(&job);
                self.emit_snapshot_changed();
                return Err(msg);
            }
        }

        // Clear any volume block for this job's volume on explicit retry/recheck
        if let Some(ref vid) = job.dest_volume_id {
            if let Ok(mut bv) = self.blocked_volumes.lock() {
                bv.remove(vid);
            }
        }

        job.source_fingerprint = Some(fp);
        job.input_bytes = probe.format.size_bytes.unwrap_or(job.input_bytes);
        job.probe = Some(probe);
        job.status = if plan.is_ready {
            JobStatus::Ready
        } else {
            JobStatus::NeedsAttention
        };
        job.plan = Some(plan);
        job.error_stage = None;
        job.error_message = None;
        job.status_reason = None;
        job.updated_at = Utc::now().timestamp();
        self.db.upsert_job(&job)?;
        self.wake_scheduler();
        self.emit_snapshot_changed();
        Ok(job)
    }

    pub fn recheck_volumes_and_resume(&self) {
        if let Ok(mut bv) = self.blocked_volumes.lock() {
            bv.clear();
        }
        if let Ok(queues) = self.db.list_queues() {
            for mut q in queues {
                if q.is_running && !q.is_paused {
                    q.waiting_reason = None;
                    let _ = self.db.upsert_queue(&q);
                }
            }
        }
        self.wake_scheduler();
        self.emit_snapshot_changed();
    }

    pub fn build_morning_summary(&self, queue_id: &str) -> Result<MorningSummary, String> {
        let jobs = self.db.list_jobs_for_queue(queue_id)?;
        Ok(self.build_morning_summary_from_jobs(queue_id, &jobs))
    }

    pub fn build_morning_summary_from_jobs(
        &self,
        queue_id: &str,
        jobs: &[JobRecord],
    ) -> MorningSummary {
        let mut s = MorningSummary {
            queue_id: queue_id.to_string(),
            completed_count: 0,
            failed_count: 0,
            needs_attention_count: 0,
            below_savings_count: 0,
            canceled_count: 0,
            interrupted_count: 0,
            total_input_bytes: 0,
            total_output_bytes: 0,
            trashed_count: 0,
            kept_count: 0,
            cleanup_failed_count: 0,
            cleanup_uncertain_count: 0,
            recoverable_bytes_by_volume: HashMap::new(),
        };

        for j in jobs {
            if j.queue_id != queue_id {
                continue;
            }
            match j.status {
                JobStatus::Completed => {
                    s.completed_count += 1;
                    s.total_input_bytes += j.input_bytes;
                    s.total_output_bytes += j.output_bytes.unwrap_or(0);
                    match j.cleanup_outcome {
                        CleanupOutcome::Trashed => s.trashed_count += 1,
                        CleanupOutcome::Failed => s.cleanup_failed_count += 1,
                        CleanupOutcome::Uncertain => s.cleanup_uncertain_count += 1,
                        _ => {
                            s.kept_count += 1;
                            if let Some(ref fp) = j.source_fingerprint {
                                *s.recoverable_bytes_by_volume
                                    .entry(fp.volume_id.clone())
                                    .or_insert(0) += j.input_bytes;
                            }
                        }
                    }
                }
                JobStatus::Failed => s.failed_count += 1,
                JobStatus::NeedsAttention => s.needs_attention_count += 1,
                JobStatus::BelowSavingsTarget => s.below_savings_count += 1,
                JobStatus::Canceled => s.canceled_count += 1,
                JobStatus::Interrupted => s.interrupted_count += 1,
                _ => {}
            }
        }
        s
    }

    pub fn collect_volume_infos(
        &self,
        queues: &[QueueTab],
        jobs: &[JobRecord],
    ) -> Vec<VolumeSpaceInfo> {
        let mut seen: HashMap<String, VolumeSpaceInfo> = HashMap::new();
        let reserves: HashMap<String, u64> = self
            .db
            .list_volume_reserves()
            .unwrap_or_default()
            .into_iter()
            .map(|(vid, _, rb)| (vid, rb))
            .collect();
        let blocked = self
            .blocked_volumes
            .lock()
            .ok()
            .map(|b| b.clone())
            .unwrap_or_default();

        let mut candidate_paths: HashSet<PathBuf> = HashSet::new();
        for q in queues {
            if let Some(ref dr) = q.destination_root {
                if !dr.starts_with("mock://") {
                    candidate_paths.insert(PathBuf::from(dr));
                }
            }
        }
        for j in jobs {
            if j.source_path.starts_with("mock://") || j.destination_path.starts_with("mock://") {
                continue;
            }
            if let Some(p) = Path::new(&j.destination_path).parent() {
                if !p.as_os_str().is_empty() {
                    candidate_paths.insert(p.to_path_buf());
                }
            }
        }

        for p in candidate_paths {
            if let Ok(vs) = disk_space_for_path(&p) {
                let res = reserves.get(&vs.volume_id).copied().unwrap_or(0);
                let blk = blocked.get(&vs.volume_id).cloned();
                seen.entry(vs.volume_id.clone()).or_insert(VolumeSpaceInfo {
                    volume_id: vs.volume_id,
                    mount_point: vs.mount_point,
                    free_bytes: vs.free_bytes,
                    total_bytes: vs.total_bytes,
                    reserve_bytes: res,
                    blocked_reason: blk,
                });
            }
        }

        seen.into_values().collect()
    }

    pub fn build_snapshot(&self) -> Result<AppSnapshot, String> {
        let t_total = std::time::Instant::now();
        const SNAPSHOT_JOB_PAGE_THRESHOLD: usize = 500;
        const SNAPSHOT_JOB_INITIAL_PAGE: usize = 200;
        const SNAPSHOT_DEDUPE_INITIAL_PAGE: usize = 50;

        let queues = self.db.list_queues()?;
        let mut active_queue_id: String =
            self.db.get_setting("active_queue_id")?.unwrap_or_default();
        if !queues.iter().any(|q| q.id == active_queue_id) {
            if let Some(first) = queues.first() {
                active_queue_id = first.id.clone();
                let _ = self.db.set_setting("active_queue_id", &active_queue_id);
            }
        }

        let t_summaries = std::time::Instant::now();
        let tab_job_summaries = self.db.list_tab_job_summaries()?;
        let summaries_ms = t_summaries.elapsed().as_secs_f64() * 1000.0;
        let active_total_jobs = tab_job_summaries
            .get(&active_queue_id)
            .map(|s| s.total_count)
            .unwrap_or(0);
        let jobs_paged = active_total_jobs > SNAPSHOT_JOB_PAGE_THRESHOLD;
        let t_jobs = std::time::Instant::now();
        let mut jobs = if jobs_paged {
            let (mut page_items, _, _) = self.db.list_jobs_for_queue_page(
                &active_queue_id,
                "position",
                false,
                None,
                0,
                SNAPSHOT_JOB_INITIAL_PAGE,
            )?;
            let mut seen_ids: std::collections::HashSet<String> =
                page_items.iter().map(|j| j.id.clone()).collect();
            for qj in self
                .db
                .list_queued_jobs_for_queue_bounded(&active_queue_id, SNAPSHOT_JOB_INITIAL_PAGE)?
            {
                if seen_ids.insert(qj.id.clone()) {
                    page_items.push(qj);
                }
            }
            page_items
        } else {
            self.db.list_jobs_for_queue(&active_queue_id)?
        };
        let jobs_ms = t_jobs.elapsed().as_secs_f64() * 1000.0;
        let active_encoding_jobs = self.db.list_active_encoding_jobs().unwrap_or_default();
        for aj in active_encoding_jobs {
            if aj.queue_id != active_queue_id && !jobs.iter().any(|j| j.id == aj.id) {
                jobs.push(aj);
            }
        }
        let profiles = self.db.list_profiles()?;
        let named_presets = self.db.list_named_presets()?;
        let tools = self
            .tool_status
            .lock()
            .map(|t| t.clone())
            .unwrap_or(ToolStatus {
                discovered: false,
                capabilities: None,
                error: None,
                repair_hint: None,
            });
        let t_volumes = std::time::Instant::now();
        let volumes = self.collect_volume_infos(&queues, &jobs);
        let volumes_ms = t_volumes.elapsed().as_secs_f64() * 1000.0;
        let morning_summary = self.build_morning_summary_from_jobs(&active_queue_id, &jobs);
        let (active_progress, active_progresses) = self.active_progress_snapshot();
        let parallel_encode_limit = self.get_parallel_encode_limit();
        let (auto_retry_interrupted_jobs, auto_resume_queue_on_launch) =
            self.get_queue_recovery_settings();
        let active_speed_history = self
            .active_speed_history
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let sample_preview = self
            .previews
            .sample_state
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let live_preview = self.previews.live_info.lock().ok().and_then(|g| g.clone());
        let power_assertion_active = self
            .power_assertion
            .lock()
            .map(|p| p.is_some())
            .unwrap_or(false);
        let scheduler_busy_reason = self.busy_reason.lock().ok().and_then(|b| b.clone());

        let repair_sessions = self.db.list_repair_sessions()?;
        let tab_meta: HashMap<String, TabWorkspaceMeta> =
            self.db.get_workspace_json("ws_tab_meta")?;
        let job_decisions: HashMap<String, String> =
            self.db.get_workspace_json("ws_job_decisions")?;
        let protected_sources: Vec<String> = self.db.get_workspace_json("ws_protected_sources")?;
        let active_is_organize = queues
            .iter()
            .find(|q| q.id == active_queue_id)
            .map(|q| q.tab_type == TabType::Organize)
            .unwrap_or(false);
        let mut tab_dedupe_groups: HashMap<String, Vec<TabDedupeGroup>> = HashMap::new();
        let mut dedupe_group_count: usize = 0;
        let mut dedupe_recommended_count: usize = 0;
        let mut dedupe_recommended_bytes: u64 = 0;
        let t_dedupe = std::time::Instant::now();
        if active_is_organize {
            let mut all_dedupe: HashMap<String, Vec<TabDedupeGroup>> =
                self.db.get_workspace_json("ws_tab_dedupe_groups")?;
            if let Some(mut active_groups) = all_dedupe.remove(&active_queue_id) {
                dedupe_group_count = active_groups.len();
                for g in &active_groups {
                    if g.match_type.starts_with("Exact") {
                        for it in &g.items {
                            if it.role == "trash" && !it.trashed {
                                dedupe_recommended_count += 1;
                                dedupe_recommended_bytes += it.input_bytes;
                            }
                        }
                    }
                }
                if active_groups.len() > SNAPSHOT_DEDUPE_INITIAL_PAGE {
                    active_groups.truncate(SNAPSHOT_DEDUPE_INITIAL_PAGE);
                }
                tab_dedupe_groups.insert(active_queue_id.clone(), active_groups);
            }
        }
        let dedupe_ms = t_dedupe.elapsed().as_secs_f64() * 1000.0;
        let tab_repair_items: HashMap<String, TabRepairItemState> =
            self.db.get_workspace_json("ws_tab_repair_items")?;
        let hash_cache_stats = self.db.get_hash_cache_stats().unwrap_or_default();
        let ui_filters: serde_json::Value = self.db.get_workspace_json("ws_ui_filters")?;
        #[cfg(debug_assertions)]
        if std::env::var_os("MEDIA_SHACK_PERF_LOG").is_some() {
            let total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::env::temp_dir().join("media-shack-perf.log"))
            {
                use std::io::Write;
                let _ = writeln!(
                    f,
                    "[perf] build_snapshot active={} total_jobs={} sent_jobs={} paged={} dedupe_groups={} | summaries={:.1}ms jobs={:.1}ms volumes={:.1}ms dedupe={:.1}ms total={:.1}ms",
                    active_queue_id,
                    active_total_jobs,
                    jobs.len(),
                    jobs_paged,
                    dedupe_group_count,
                    summaries_ms,
                    jobs_ms,
                    volumes_ms,
                    dedupe_ms,
                    total_ms
                );
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = (t_total, summaries_ms, jobs_ms, volumes_ms, dedupe_ms);

        Ok(AppSnapshot {
            queues,
            active_queue_id,
            jobs,
            jobs_paged,
            dedupe_group_count,
            dedupe_recommended_count,
            dedupe_recommended_bytes,
            tab_job_summaries,
            repair_sessions,
            tab_meta,
            job_decisions,
            protected_sources,
            tab_dedupe_groups,
            tab_repair_items,
            hash_cache_stats,
            profiles,
            named_presets,
            tools,
            volumes,
            morning_summary,
            active_progress,
            active_progresses,
            suspended_job_ids: self.suspended_job_ids(),
            active_speed_history,
            sample_preview,
            live_preview,
            power_assertion_active,
            scheduler_busy_reason,
            parallel_encode_limit,
            auto_retry_interrupted_jobs,
            auto_resume_queue_on_launch,
            ui_filters,
        })
    }

    pub fn emit_snapshot_changed(&self) {
        self.emit_event("snapshot_changed", serde_json::json!({}));
    }
}

pub fn source_fingerprint_matches(prev: &SourceFingerprint, current: &SourceFingerprint) -> bool {
    if prev.volume_id != current.volume_id
        || prev.file_id != current.file_id
        || prev.size_bytes != current.size_bytes
        || prev.mtime_ns != current.mtime_ns
        || prev.head_hash != current.head_hash
    {
        return false;
    }
    if prev.full_blake3.is_some() && prev.full_blake3 != current.full_blake3 {
        return false;
    }
    true
}

pub fn format_bytes_short(b: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if b as f64 >= GIB {
        format!("{:.2} GiB", (b as f64) / GIB)
    } else {
        format!("{:.1} MiB", (b as f64) / MIB)
    }
}

fn format_elapsed_compact(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "0.0s".to_string();
    }
    if secs < 60.0 {
        return format!("{secs:.1}s");
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else {
        format!("{m}m {s:02}s")
    }
}

/// Formats a summary of preserved encoding progress and estimates when a job is canceled.
pub fn format_canceled_stats_summary(
    job: &JobRecord,
    last_prog: Option<&JobProgressEvent>,
    elapsed_secs: f64,
) -> (Option<u64>, String) {
    let effective_elapsed = last_prog
        .map(|p| elapsed_secs.max(p.elapsed_secs))
        .unwrap_or(elapsed_secs);
    let elapsed_str = format_elapsed_compact(effective_elapsed);
    let Some(p) = last_prog else {
        return (
            None,
            format!("Canceled by user before first encoded frame ({elapsed_str})"),
        );
    };
    let dur = p
        .duration_secs
        .or_else(|| job.probe.as_ref().and_then(|pr| pr.format.duration_secs))
        .unwrap_or(0.0);
    let mut parts: Vec<String> = Vec::new();
    if dur > 0.0 && p.out_time_secs >= 0.0 {
        let pct = ((p.out_time_secs / dur) * 100.0).clamp(0.0, 100.0);
        parts.push(format!("Canceled by user at {pct:.1}%"));
    } else {
        parts.push("Canceled by user".to_string());
    }
    if p.bytes_written > 0 {
        parts.push(format!("{} written", format_bytes_short(p.bytes_written)));
    }
    let ratio_opt = p.est_final_ratio.filter(|r| r.is_finite() && *r > 0.0);
    let est_out_opt = ratio_opt.and_then(|r| {
        if job.input_bytes > 0 {
            Some(((job.input_bytes as f64) / r).round() as u64)
        } else {
            None
        }
    });
    if let Some(r) = ratio_opt {
        let saved_pct = ((1.0 - 1.0 / r) * 100.0).round() as i64;
        let delta_str = if saved_pct >= 0 {
            format!("{saved_pct}% smaller")
        } else {
            format!("+{}% larger", -saved_pct)
        };
        if let Some(est_out) = est_out_opt {
            parts.push(format!(
                "est. {r:.2}:1 ({delta_str}, ~{})",
                format_bytes_short(est_out)
            ));
        } else {
            parts.push(format!("est. {r:.2}:1 ({delta_str})"));
        }
    }
    if let Some(sp) = p.speed.filter(|s| s.is_finite() && *s > 0.0) {
        parts.push(format!("{sp:.2}x"));
    }
    parts.push(elapsed_str);
    let preserved_bytes = est_out_opt.or_else(|| (p.bytes_written > 0).then_some(p.bytes_written));
    (preserved_bytes, parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_sched_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ms_sched_{tag}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn source_fingerprint_detects_in_place_same_size_and_middle_edits() {
        let dir = temp_sched_dir("src_fp");
        let p = dir.join("clip.mp4");
        let mut buf = vec![0x41u8; 200 * 1024];
        std::fs::write(&p, &buf).unwrap();

        let prev_sampled = capture_file_identity(&p).unwrap();
        let prev_full = capture_file_identity_with_blake3(&p).unwrap();

        // 1. In-place same-size edit in sampled head region
        buf[16] = 0x5A;
        std::fs::write(&p, &buf).unwrap();
        let cur_head = capture_file_identity(&p).unwrap();
        assert!(!source_fingerprint_matches(&prev_sampled, &cur_head));

        // 2. Restore head and modify only middle region (same size, simulated restored mtime)
        buf[16] = 0x41;
        buf[100 * 1024] = 0x7F;
        std::fs::write(&p, &buf).unwrap();
        let mut cur_mid = capture_file_identity_with_blake3(&p).unwrap();
        cur_mid.mtime_ns = prev_full.mtime_ns;
        assert!(!source_fingerprint_matches(&prev_full, &cur_mid));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canceled_stats_summary_preserves_progress_ratio_and_written_bytes() {
        let job = JobRecord {
            id: "j-canceled-stats".to_string(),
            queue_id: "q1".to_string(),
            batch_id: "b1".to_string(),
            position: 0,
            source_path: "/tmp/sample.mp4".to_string(),
            source_rel_path: "sample.mp4".to_string(),
            source_root: None,
            source_fingerprint: None,
            destination_path: "/tmp/sample.hevc.mp4".to_string(),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Encoding,
            status_reason: None,
            probe: None,
            plan: None,
            input_bytes: 100 * 1024 * 1024,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: CleanupPolicy::ReviewAfterCompletion,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        };
        let prog = JobProgressEvent {
            job_id: job.id.clone(),
            queue_id: "q1".to_string(),
            status: JobStatus::Encoding,
            out_time_secs: 26.3,
            duration_secs: Some(100.0),
            speed: Some(1.25),
            fps: Some(30.0),
            bytes_written: 33 * 1024 * 1024,
            eta_secs: Some(59.0),
            est_final_ratio: Some(0.56),
            elapsed_secs: 42.5,
        };
        let (est_bytes, reason) = format_canceled_stats_summary(&job, Some(&prog), 42.5);
        assert!(est_bytes.is_some_and(|b| b > 170 * 1024 * 1024));
        assert!(reason.contains("26.3%"));
        assert!(reason.contains("33.0 MiB written"));
        assert!(reason.contains("0.56:1"));
        assert!(reason.contains("larger"));
        assert!(reason.contains("1.25x"));
        assert!(reason.contains("42.5s"));

        let (no_prog_bytes, no_prog_reason) = format_canceled_stats_summary(&job, None, 0.7);
        assert_eq!(no_prog_bytes, None);
        assert!(no_prog_reason.contains("before first encoded frame"));
    }

    #[test]
    fn ensure_valid_tool_capabilities_refreshes_when_cached_binary_missing() {
        let dir = temp_sched_dir("tool_self_heal");
        let db = Database::open(&dir).unwrap();
        let fake_bin = dir.join("fake_tools");
        std::fs::create_dir_all(&fake_bin).unwrap();
        let ff = fake_bin.join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let fp = fake_bin.join(if cfg!(windows) {
            "ffprobe.exe"
        } else {
            "ffprobe"
        });
        // Note: only verifies missing-path fallback trigger when pointed to nonexistent absolute path
        let sched = Scheduler::new(db);
        if let Ok(mut ts) = sched.tool_status.lock() {
            ts.discovered = true;
            ts.capabilities = Some(ToolCapabilities {
                ffmpeg_path: dir.join("missing/ffmpeg").to_string_lossy().to_string(),
                ffprobe_path: dir.join("missing/ffprobe").to_string_lossy().to_string(),
                ffmpeg_version: "7".to_string(),
                ffprobe_version: "7".to_string(),
                has_libx265: true,
                has_libsvtav1: true,
                has_aac: true,
                has_matroska: true,
                has_mp4: true,
                has_mov_text: true,
                available_codecs: vec![VideoCodec::Hevc, VideoCodec::Av1],
                smoke_tests: Vec::new(),
                checked_at: 0,
                identity_key: "stale".to_string(),
            });
        }
        let refreshed = sched.ensure_valid_tool_capabilities();
        // Must have replaced the stale missing identity_key ("stale") via re-discovery
        if let Some(caps) = refreshed {
            assert_ne!(caps.identity_key, "stale");
            assert!(Path::new(&caps.ffmpeg_path).is_file());
        } else {
            let ts = sched.tool_status.lock().unwrap();
            assert!(!ts.discovered);
        }
        let _ = (ff, fp, std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn publish_intent_write_failure_preserves_stage_and_source_and_allows_retry() {
        let dir = temp_sched_dir("publish_intent_fail");
        let db = Database::open(&dir).unwrap();
        let q = db.list_queues().unwrap().remove(0);

        // Inject a failure into publish_intents inserts (simulating disk/DB write error)
        {
            let conn = db.lock_conn().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER fail_publish_intent BEFORE INSERT ON publish_intents
                 BEGIN SELECT RAISE(ABORT, 'injected intent failure'); END;",
            )
            .unwrap();
        }

        // Test both ordinary publication and replacement-in-place
        for (idx, mode) in [OutputMode::TemplateFolder, OutputMode::ReplaceOriginal]
            .iter()
            .enumerate()
        {
            let src = dir.join(format!("orig_{idx}.mp4"));
            let dst = if *mode == OutputMode::ReplaceOriginal {
                src.clone()
            } else {
                dir.join(format!("out_{idx}.mp4"))
            };
            let stage_dir = dir.join(format!(".ffq-staging/att_{idx}"));
            std::fs::create_dir_all(&stage_dir).unwrap();
            let stage = stage_dir.join(format!("part_{idx}.mp4"));
            let orig_bytes = format!("original bytes {idx}").into_bytes();
            let stage_bytes = format!("verified stage bytes {idx}").into_bytes();
            std::fs::write(&src, &orig_bytes).unwrap();
            std::fs::write(&stage, &stage_bytes).unwrap();

            let job_id = format!("job-intent-{idx}");
            let mut job = JobRecord {
                id: job_id.clone(),
                queue_id: q.id.clone(),
                batch_id: "b1".to_string(),
                position: idx as i64,
                source_path: src.to_string_lossy().to_string(),
                source_rel_path: format!("orig_{idx}.mp4"),
                source_root: Some(dir.to_string_lossy().to_string()),
                source_fingerprint: capture_file_identity(&src).ok(),
                destination_path: dst.to_string_lossy().to_string(),
                dest_volume_id: None,
                output_mode: *mode,
                replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
                staged_path: None,
                staged_bytes: None,
                recipe: EncodeRecipe::archive_balanced_default(),
                compat_overrides: CompatOverrides::default(),
                status: JobStatus::Verifying,
                status_reason: None,
                probe: None,
                plan: None,
                input_bytes: orig_bytes.len() as u64,
                output_bytes: None,
                output_fingerprint: None,
                error_stage: None,
                error_message: None,
                diagnostics: None,
                cleanup_policy: CleanupPolicy::KeepOriginals,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: false,
                min_savings_pct: 0.0,
                min_savings_mb: 0.0,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: 0,
                updated_at: 0,
                completed_at: None,
            };
            db.upsert_job(&job).unwrap();

            let staged_fp = capture_file_identity(&stage).unwrap();
            let intent_err = db.save_publish_intent(
                &format!("intent-{idx}"),
                &job.id,
                &format!("att-{idx}"),
                &stage.to_string_lossy(),
                &staged_fp.volume_id,
                &staged_fp.file_id,
                stage_bytes.len() as u64,
                &dst.to_string_lossy(),
            );
            assert!(
                intent_err.is_err(),
                "injected intent insert failure must error"
            );

            // Original and staged bytes must remain completely untouched
            assert_eq!(std::fs::read(&src).unwrap(), orig_bytes);
            assert_eq!(std::fs::read(&stage).unwrap(), stage_bytes);
            if *mode == OutputMode::TemplateFolder {
                assert!(
                    !dst.exists(),
                    "ordinary final destination must remain untouched"
                );
            }
            job.staged_path = Some(stage.to_string_lossy().to_string());
            job.status = JobStatus::NeedsAttention;
            db.upsert_job(&job).unwrap();
        }

        // Remove injected failure and verify retry saves intent & publishes once cleanly
        {
            let conn = db.lock_conn().unwrap();
            conn.execute_batch("DROP TRIGGER fail_publish_intent;")
                .unwrap();
        }
        let stage0 = dir.join(".ffq-staging/att_0/part_0.mp4");
        let dst0 = dir.join("out_0.mp4");
        let staged_fp0 = capture_file_identity(&stage0).unwrap();
        db.save_publish_intent(
            "intent-retry-0",
            "job-intent-0",
            "att-0",
            &stage0.to_string_lossy(),
            &staged_fp0.volume_id,
            &staged_fp0.file_id,
            staged_fp0.size_bytes,
            &dst0.to_string_lossy(),
        )
        .unwrap();
        assert_eq!(
            publish_staged_file(&stage0, &dst0, true),
            PublishOutcome::Published
        );
        assert_eq!(std::fs::read(&dst0).unwrap(), b"verified stage bytes 0");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parallel_encode_limit_persists_clamps_and_pick_skips_in_flight_jobs() {
        let dir = temp_sched_dir("parallel_limit");
        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        assert_eq!(sched.get_parallel_encode_limit(), 1);

        // Clamps above MAX_PARALLEL_ENCODE_JOBS and persists across reload
        assert_eq!(
            sched.set_parallel_encode_limit(32).unwrap(),
            MAX_PARALLEL_ENCODE_JOBS
        );
        assert_eq!(sched.set_parallel_encode_limit(3).unwrap(), 3);
        drop(sched);

        let sched2 = Scheduler::new(db);
        assert_eq!(sched2.get_parallel_encode_limit(), 3);

        // Two Ready jobs with distinct destinations can be picked sequentially when job1 is in-flight
        let mut q = sched2.db.list_queues().unwrap().remove(0);
        q.is_running = true;
        q.is_paused = false;
        sched2.db.upsert_queue(&q).unwrap();

        let src = dir.join("clip.mp4");
        std::fs::write(&src, b"dummy").unwrap();
        let probe = ProbeResult {
            format: FormatInfo {
                format_name: "mp4".to_string(),
                format_long_name: None,
                duration_secs: Some(10.0),
                size_bytes: Some(5),
                bit_rate: Some(1000),
                tags: HashMap::new(),
            },
            streams: vec![],
            chapters: vec![],
        };
        let plan = TrackPlan {
            tracks: vec![],
            issues: vec![],
            is_ready: true,
            has_omitted_tracks: false,
            has_approved_conversions: false,
            argv: vec![],
            printable_command: "ffmpeg".to_string(),
            target_pix_fmt: None,
            target_dimensions: None,
            preserve_rotation: true,
            muxer: "matroska".to_string(),
        };
        let make_job = |id: &str, dst_name: &str| JobRecord {
            id: id.to_string(),
            queue_id: q.id.clone(),
            batch_id: "b1".to_string(),
            position: 0,
            source_path: src.to_string_lossy().to_string(),
            source_rel_path: "clip.mp4".to_string(),
            source_root: None,
            source_fingerprint: None,
            destination_path: dir.join(dst_name).to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Ready,
            status_reason: None,
            probe: Some(probe.clone()),
            plan: Some(plan.clone()),
            input_bytes: 5,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        };
        let j1 = make_job("job-p1", "out1.mkv");
        let mut j2 = make_job("job-p2", "out2.mkv");
        j2.position = 1;
        sched2.db.upsert_job(&j1).unwrap();
        sched2.db.upsert_job(&j2).unwrap();

        if let Ok(mut caps) = sched2.tool_status.lock() {
            caps.discovered = true;
            caps.capabilities = Some(ToolCapabilities {
                ffmpeg_path: "ffmpeg".to_string(),
                ffprobe_path: "ffprobe".to_string(),
                ffmpeg_version: "7".to_string(),
                ffprobe_version: "7".to_string(),
                has_libx265: true,
                has_libsvtav1: true,
                has_aac: true,
                has_matroska: true,
                has_mp4: true,
                has_mov_text: true,
                available_codecs: vec![VideoCodec::Hevc, VideoCodec::Av1],
                smoke_tests: vec![],
                checked_at: 0,
                identity_key: "test".to_string(),
            });
        }

        let mut rr = 0;
        let (_, picked1) = sched2.pick_next_job(&mut rr).expect("pick 1");
        assert_eq!(picked1.id, "job-p1");
        assert_eq!(picked1.status, JobStatus::Probing);
        sched2
            .in_flight_jobs
            .lock()
            .unwrap()
            .insert(picked1.id.clone());
        sched2
            .in_flight_dests
            .lock()
            .unwrap()
            .insert(picked1.destination_path.to_ascii_lowercase());

        let (_, picked2) = sched2.pick_next_job(&mut rr).expect("pick 2");
        assert_eq!(picked2.id, "job-p2");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_on_launch_respects_auto_retry_and_auto_resume_settings() {
        let dir = temp_sched_dir("reconcile_auto_recovery");
        let db = Database::open(&dir).unwrap();
        let mut q = db.list_queues().unwrap().remove(0);
        let src = dir.join("clip.mp4");
        std::fs::write(&src, b"dummy").unwrap();
        let probe = ProbeResult {
            format: FormatInfo {
                format_name: "mp4".to_string(),
                format_long_name: None,
                duration_secs: Some(10.0),
                size_bytes: Some(5),
                bit_rate: Some(1000),
                tags: HashMap::new(),
            },
            streams: vec![],
            chapters: vec![],
        };
        let plan = TrackPlan {
            tracks: vec![],
            issues: vec![],
            is_ready: true,
            has_omitted_tracks: false,
            has_approved_conversions: false,
            argv: vec![],
            printable_command: "ffmpeg".to_string(),
            target_pix_fmt: None,
            target_dimensions: None,
            preserve_rotation: true,
            muxer: "matroska".to_string(),
        };
        let make_job = || JobRecord {
            id: "job-int-1".to_string(),
            queue_id: q.id.clone(),
            batch_id: "b1".to_string(),
            position: 0,
            source_path: src.to_string_lossy().to_string(),
            source_rel_path: "clip.mp4".to_string(),
            source_root: None,
            source_fingerprint: None,
            destination_path: dir.join("out.mkv").to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Encoding,
            status_reason: None,
            probe: Some(probe.clone()),
            plan: Some(plan.clone()),
            input_bytes: 5,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        };

        // 1. Default (both false): interrupted job stays Interrupted, queue is paused
        q.is_running = true;
        q.is_paused = false;
        db.upsert_queue(&q).unwrap();
        db.upsert_job(&make_job()).unwrap();
        let s1 = Scheduler::new(db.clone());
        assert_eq!(
            db.get_job("job-int-1").unwrap().unwrap().status,
            JobStatus::Interrupted
        );
        let q1 = db.get_queue(&q.id).unwrap().unwrap();
        assert!(!q1.is_running && q1.is_paused);

        // 2. Both enabled: interrupted job auto-retries to Ready and queue auto-resumes
        s1.set_queue_recovery_settings(true, true).unwrap();
        drop(s1);
        q.is_running = true;
        q.is_paused = false;
        db.upsert_queue(&q).unwrap();
        let _s2 = Scheduler::new(db.clone());
        assert_eq!(
            db.get_job("job-int-1").unwrap().unwrap().status,
            JobStatus::Ready
        );
        let q2 = db.get_queue(&q.id).unwrap().unwrap();
        assert!(q2.is_running && !q2.is_paused);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn targeted_launch_reconcile_queries_filter_unrelated_jobs() {
        let dir = temp_sched_dir("targeted_launch_reconcile");
        let db = Database::open(&dir).unwrap();
        let q = db.list_queues().unwrap().remove(0);

        let mk = |id: &str, status: JobStatus, reason: Option<&str>, consent_id: Option<&str>| {
            JobRecord {
                id: id.to_string(),
                queue_id: q.id.clone(),
                batch_id: "b1".to_string(),
                position: 0,
                source_path: format!("mock://{id}.mp4"),
                source_rel_path: format!("{id}.mp4"),
                source_root: None,
                source_fingerprint: None,
                destination_path: format!("mock://{id}_out.mkv"),
                dest_volume_id: None,
                output_mode: OutputMode::TemplateFolder,
                replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
                staged_path: None,
                staged_bytes: None,
                recipe: EncodeRecipe::archive_balanced_default(),
                compat_overrides: CompatOverrides::default(),
                status,
                status_reason: reason.map(str::to_string),
                probe: None,
                plan: None,
                input_bytes: 100,
                output_bytes: None,
                output_fingerprint: None,
                error_stage: None,
                error_message: None,
                diagnostics: None,
                cleanup_policy: CleanupPolicy::KeepOriginals,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: consent_id.map(str::to_string),
                full_decode_verified: false,
                min_savings_enabled: false,
                min_savings_pct: 0.0,
                min_savings_mb: 0.0,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: 0,
                updated_at: 0,
                completed_at: None,
            }
        };

        db.upsert_job(&mk("j-listed", JobStatus::Listed, None, None))
            .unwrap();
        db.upsert_job(&mk("j-done", JobStatus::Completed, None, None))
            .unwrap();
        db.upsert_job(&mk("j-enc", JobStatus::Encoding, None, None))
            .unwrap();
        db.upsert_job(&mk(
            "j-unsel",
            JobStatus::Canceled,
            Some("Not selected"),
            None,
        ))
        .unwrap();
        db.upsert_job(&mk(
            "j-can",
            JobStatus::Canceled,
            Some("User stopped"),
            None,
        ))
        .unwrap();
        db.upsert_job(&mk("j-int", JobStatus::Interrupted, None, None))
            .unwrap();

        let mut no_int: Vec<String> = db
            .list_jobs_for_launch_reconcile(false)
            .unwrap()
            .into_iter()
            .map(|j| j.id)
            .collect();
        no_int.sort();
        assert_eq!(no_int, vec!["j-enc", "j-unsel"]);

        let mut with_int: Vec<String> = db
            .list_jobs_for_launch_reconcile(true)
            .unwrap()
            .into_iter()
            .map(|j| j.id)
            .collect();
        with_int.sort();
        assert_eq!(with_int, vec!["j-enc", "j-int", "j-unsel"]);

        assert_eq!(
            db.queue_launch_readiness_flags(&q.id).unwrap(),
            (false, false)
        );

        db.upsert_job(&mk(
            "j-ready-consented",
            JobStatus::Ready,
            None,
            Some("c-1"),
        ))
        .unwrap();
        assert_eq!(
            db.queue_launch_readiness_flags(&q.id).unwrap(),
            (true, false)
        );

        db.upsert_job(&mk("j-ready-noconsent", JobStatus::Ready, None, None))
            .unwrap();
        assert_eq!(
            db.queue_launch_readiness_flags(&q.id).unwrap(),
            (true, true)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
