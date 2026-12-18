#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use super::{
    format_bytes_short, format_canceled_stats_summary, source_fingerprint_matches,
    tool_capabilities_paths_valid, PendingSampleRequest, Scheduler,
};
use crate::cleanup::execute_cleanup_for_job;
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, build_track_plan, probe_file, resolve_destination_path_with_config,
};
use crate::platform::{
    capture_file_identity, capture_file_identity_with_blake3, capture_full_blake3_for_path,
    destination_capabilities, disk_space_for_path, fault_tolerant_replace_file_with_staged_check,
    publish_staged_file, validate_destination_volume_mount, PowerAssertion, PublishOutcome,
};
use crate::runner::{
    run_ffmpeg_attempt_with_pid, EarlyAbortPolicy, EncodeRunOutcome, PreviewPacketBuffer,
    RunEncodeParams,
};
use crate::verify::{needs_coverage, verify_with_cancel};
use chrono::Utc;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use uuid::Uuid;

fn is_sqlite_busy_err(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("sqlite_busy")
        || lower.contains("database is locked")
        || lower.contains("database table is locked")
}

fn retry_on_sqlite_busy<F, E>(mut op: F) -> Result<(), String>
where
    F: FnMut() -> Result<(), E>,
    E: std::fmt::Display,
{
    const MAX_ATTEMPTS: u32 = 5;
    let mut last_err = String::new();
    for attempt in 1..=MAX_ATTEMPTS {
        match op() {
            Ok(()) => return Ok(()),
            Err(e) => {
                let msg = e.to_string();
                if attempt < MAX_ATTEMPTS && is_sqlite_busy_err(&msg) {
                    std::thread::sleep(std::time::Duration::from_millis(25 * u64::from(attempt)));
                    last_err = msg;
                    continue;
                }
                return Err(msg);
            }
        }
    }
    Err(last_err)
}


fn remove_file_if_exists_logged(path: &Path) {
    if let Err(e) = std::fs::remove_file(path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            eprintln!("[scheduler] failed to remove file {}: {e}", path.display());
        }
    }
}

fn remove_dir_if_exists_logged(path: &Path) {
    if let Err(e) = std::fs::remove_dir(path) {
        if !matches!(
            e.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
        ) {
            eprintln!("[scheduler] failed to remove staging dir {}: {e}", path.display());
        }
    }
}

impl Scheduler {
    fn upsert_job_logged(&self, job: &JobRecord) {
        if let Err(e) = retry_on_sqlite_busy(|| self.db.upsert_job(job)) {
            eprintln!("[scheduler] failed to upsert job {}: {e}", job.id);
        }
    }

    fn upsert_queue_logged(&self, queue: &QueueTab) {
        if let Err(e) = retry_on_sqlite_busy(|| self.db.upsert_queue(queue)) {
            eprintln!("[scheduler] failed to upsert queue {}: {e}", queue.id);
        }
    }

    fn record_attempt_finish_logged(
        &self,
        attempt_id: &str,
        exit_code: Option<i32>,
        outcome: &str,
    ) {
        if let Err(e) = retry_on_sqlite_busy(|| {
            self.db
                .record_attempt_finish(attempt_id, exit_code, outcome)
        }) {
            eprintln!(
                "[scheduler] failed to record attempt finish ({attempt_id}, {outcome}): {e}"
            );
        }
    }

    fn update_publish_intent_state_logged(
        &self,
        intent_id: &str,
        state: &str,
        final_dest: Option<&str>,
    ) {
        if let Err(e) = retry_on_sqlite_busy(|| {
            self.db
                .update_publish_intent_state(intent_id, state, final_dest)
        }) {
            eprintln!(
                "[scheduler] failed to update publish intent {intent_id} -> {state}: {e}"
            );
        }
    }

    fn release_job_dispatch_claim_logged(&self, job_id: &str) {
        if let Err(e) = retry_on_sqlite_busy(|| self.db.release_job_dispatch_claim(job_id)) {
            eprintln!("[scheduler] failed to release dispatch claim for job {job_id}: {e}");
        }
    }

    fn upsert_job_with_retry(&self, job: &JobRecord) -> Result<(), String> {
        retry_on_sqlite_busy(|| self.db.upsert_job(job))
    }

    fn mark_publish_intent_needs_attention(&self, intent_id: &str, context: &str) {
        if let Err(e) = retry_on_sqlite_busy(|| {
            self.db
                .update_publish_intent_state(intent_id, "needs_attention", None)
        }) {
            eprintln!(
                "[scheduler::dispatch] failed to mark publish intent {intent_id} as needs_attention ({context}): {e}"
            );
        }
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
                if active_now < sched.get_parallel_encode_limit() {
                    // Samples share the encode budget, but may use any free slot. Requiring
                    // complete idleness starves previews whenever another queue stays busy.
                    let sample_req = sched.update_drain.lock().ok().and_then(|phase| {
                        if *phase != super::UpdateDrain::Idle {
                            return None;
                        }
                        let request = sched.pending_sample.lock().ok().and_then(|mut g| g.take())?;
                        sched.update_sample_running.store(true, Ordering::Release);
                        Some(request)
                    });
                    if let Some(req) = sample_req {
                        idle_ticks = 0;
                        sched.execute_sample_request(req);
                        sched.update_sample_running.store(false, Ordering::Release);
                        continue;
                    }
                }

                let mut dispatched_any = false;
                while sched.active_workers.load(Ordering::Acquire)
                    < sched.get_parallel_encode_limit()
                {
                    let Ok(admissions) = sched.update_drain.lock() else { break };
                    if *admissions != super::UpdateDrain::Idle {
                        break;
                    }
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
                    drop(admissions);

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
            self.finish_sample_request_with_error(&req, "FFmpeg tools are unavailable. Locate FFmpeg tools and retry the preview.");
            return;
        };
        let Ok(Some(job)) = self.db.get_job(&req.job_id) else {
            self.finish_sample_request_with_error(&req, "The preview job could not be found. Reopen the job and retry the preview.");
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

    fn finish_sample_request_with_error(&self, req: &PendingSampleRequest, message: &str) {
        if let Ok(mut state) = self.previews.sample_state.lock() {
            if let Some(state) = state.as_mut().filter(|state| state.job_id == req.job_id) {
                state.status = "failed".to_string();
                state.progress_pct = 0.0;
                state.error = Some(message.to_string());
                state.waiting_reason = None;
            }
        }
        if let Ok(mut br) = self.busy_reason.lock() {
            *br = None;
        }
        if let Some(state) = self.previews.sample_state.lock().ok().and_then(|g| g.clone()) {
            if state.job_id == req.job_id {
                self.emit_event("sample_preview_updated", serde_json::to_value(state).unwrap_or_default());
            }
        }
        self.emit_snapshot_changed();
    }

    pub(super) fn pick_next_job(&self, rr_cursor: &mut usize) -> Option<(QueueTab, JobRecord)> {
        let mut queues = match self.db.list_queues() {
            Ok(q) => q,
            Err(e) => {
                eprintln!("[scheduler] failed to list queues in pick_next_job: {e}");
                return None;
            }
        };
        if queues.is_empty() {
            return None;
        }
        let n = queues.len();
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
        let mut tools_caps = self
            .tool_status
            .lock()
            .ok()
            .and_then(|t| t.capabilities.clone());
        if tools_caps
            .as_ref()
            .is_some_and(|caps| !tool_capabilities_paths_valid(caps))
        {
            tools_caps = self.ensure_valid_tool_capabilities();
        }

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
            let mut db_error = false;
            let mut block_reason: Option<String> = None;
            let mut cand_offset = 0usize;
            const CAND_BATCH: usize = 32;

            loop {
                let Ok(cands) = self
                    .db
                    .list_pending_candidates_for_queue(&q.id, cand_offset, CAND_BATCH)
                else {
                    db_error = true;
                    break;
                };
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
                    match self.db.get_job(&c.id) {
                        Ok(Some(full_job)) => {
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
                            match self.db.claim_job_for_dispatch(&c.id) {
                                Ok(Some(claimed_job)) => {
                                    found_ready = Some(claimed_job);
                                    break;
                                }
                                Ok(None) => continue,
                                Err(e) => {
                                    db_error = true;
                                    block_reason = Some(format!(
                                        "Database error claiming queued job: {e}"
                                    ));
                                    break;
                                }
                            }
                        }
                        Ok(None) => continue,
                        Err(e) => {
                            db_error = true;
                            block_reason = Some(format!(
                                "Database error reading queued job: {e}"
                            ));
                            break;
                        }
                    }
                }
                if found_ready.is_some() || db_error || batch_len < CAND_BATCH {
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
                            self.upsert_queue_logged(oq);
                        } else if o_idx == idx && q.waiting_reason.is_some() {
                            q.waiting_reason = None;
                            self.upsert_queue_logged(&q);
                        }
                    }
                } else if q.waiting_reason.is_some() {
                    q.waiting_reason = None;
                    self.upsert_queue_logged(&q);
                }
                return Some((q, job));
            } else if db_error {
                let reason = block_reason.or_else(|| {
                    Some("Database error while dispatching queue; will retry automatically.".to_string())
                });
                if q.waiting_reason != reason {
                    q.waiting_reason = reason;
                    self.upsert_queue_logged(&q);
                    self.emit_snapshot_changed();
                }
            } else {
                if !has_pending_work {
                    q.is_running = false;
                    q.pause_after_current = false;
                    q.waiting_reason = None;
                    self.upsert_queue_logged(&q);
                    self.emit_snapshot_changed();
                } else if block_reason.is_some() && q.waiting_reason != block_reason {
                    q.waiting_reason = block_reason;
                    self.upsert_queue_logged(&q);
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

    // An interrupted encode may be inspected and removed, never published.
    // Save its physical identity while we still own this running attempt.
    fn remember_stopped_partial(&self, job: &JobRecord, path: &Path, bytes: u64) -> Result<(), String> {
        let attempt = job.current_attempt_id.as_deref().ok_or("Missing encode attempt")?;
        let fp = capture_file_identity(path)?;
        if fp.size_bytes != bytes || fp.file_id.is_empty() || fp.volume_id.is_empty()
            || fp.head_hash.is_empty() || fp.link_count != 1
        {
            return Err("Partial file changed or is linked to another file.".into());
        }
        self.db.save_encode_intent_with_state(
            &Uuid::new_v4().to_string(), &job.id, attempt, &path.to_string_lossy(),
            &fp.volume_id, &fp.file_id, fp.size_bytes, &job.destination_path,
            Some(&fp.head_hash), "stopped_partial",
        )
    }

    fn execute_job(&self, mut queue: QueueTab, mut job: JobRecord) {
        self.acquire_power_assertion_if_needed(&queue);

        let Some(caps) = self.ensure_valid_tool_capabilities() else {
            self.set_queue_waiting_reason(
                &queue.id,
                Some("FFmpeg tools missing — click Locate FFmpeg tools".to_string()),
            );
            self.release_preflight_claim(&mut job);
            self.emit_snapshot_changed();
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
            if job.source_fingerprint.as_ref().is_some_and(|fp| fp.sampled_blake3.is_some()) {
                crate::platform::common::capture_paired_file_identity(src_path)
            } else {
                capture_file_identity_with_blake3(src_path)
            }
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
            self.upsert_job_logged(&job);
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
            self.upsert_job_logged(&job);
            self.emit_snapshot_changed();
            return;
        }
        // Validate actual destination mount unconditionally (trust saved path, never compare
        // historical volume IDs) BEFORE checking writability (on macOS, an offline
        // /Volumes/<Drive> falls back to root-owned /Volumes on "/", which would otherwise
        // falsely report read-only).
        let vol_stats = match disk_space_for_path(dest_parent) {
            Ok(vs) => vs,
            Err(e) => {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(format!(
                    "Destination drive unavailable for {}: {e}",
                    dest_path.display()
                ));
                job.updated_at = Utc::now().timestamp();
                self.upsert_job_logged(&job);
                self.emit_snapshot_changed();
                return;
            }
        };

        if let Err(mount_err) = validate_destination_volume_mount(&dest_path, &vol_stats) {
            job.status = JobStatus::NeedsAttention;
            job.error_stage = Some("preflight".to_string());
            job.error_message = Some(format!(
                "Destination drive disconnected for {} ({mount_err}). Refusing to write to fallback local mount.",
                dest_path.display()
            ));
            job.updated_at = Utc::now().timestamp();
            self.upsert_job_logged(&job);
            self.emit_snapshot_changed();
            return;
        }
        // Refresh current volume bookkeeping for space/cache only.
        if let Ok(mut bv) = self.blocked_volumes.lock() {
            bv.remove(&vol_stats.volume_id);
        }
        if job.dest_volume_id.as_deref() != Some(vol_stats.volume_id.as_str()) {
            job.dest_volume_id = Some(vol_stats.volume_id.clone());
            self.upsert_job_logged(&job);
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
                self.upsert_job_logged(&job);
                self.emit_snapshot_changed();
                return;
            }
        }

        let reserve_bytes = self
            .db
            .get_volume_reserve(&vol_stats.volume_id)
            .ok()
            .flatten()
            .unwrap_or(0);
        if reserve_bytes > 0 && vol_stats.free_bytes < reserve_bytes {
            let reason = format!(
                "Insufficient free space on {} for {} (free {} < reserve {}). Free space or choose another destination.",
                vol_stats.mount_point,
                dest_path.display(),
                format_bytes_short(vol_stats.free_bytes),
                format_bytes_short(reserve_bytes)
            );
            if let Ok(mut bv) = self.blocked_volumes.lock() {
                bv.insert(vol_stats.volume_id.clone(), reason.clone());
            }
            job.status = JobStatus::NeedsAttention;
            job.error_stage = Some("preflight".to_string());
            job.error_message = Some(reason);
            job.updated_at = Utc::now().timestamp();
            self.upsert_job_logged(&job);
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
                "Insufficient working space on {} for {} (free above reserve {} < needed {}). Free space or choose another destination.",
                vol_stats.mount_point,
                dest_path.display(),
                format_bytes_short(vol_stats.free_bytes.saturating_sub(reserve_bytes)),
                format_bytes_short(working_needed)
            );
            if let Ok(mut bv) = self.blocked_volumes.lock() {
                bv.insert(vol_stats.volume_id.clone(), reason.clone());
            }
            job.status = JobStatus::NeedsAttention;
            job.error_stage = Some("preflight".to_string());
            job.error_message = Some(reason);
            job.updated_at = Utc::now().timestamp();
            self.upsert_job_logged(&job);
            self.emit_snapshot_changed();
            return;
        }

        // Fast path: if an identical source file with matching encode settings already completed
        // in this queue, reuse its verified encoded output instead of encoding a second time.
        if self.try_reuse_completed_duplicate_encode(
            &queue,
            &mut job,
            Some(&ffprobe_path),
            Some(&ffmpeg_path),
        ) {
            if let Ok(Some(mut latest_q)) = self.db.get_queue(&queue.id) {
                if latest_q.pause_after_current {
                    latest_q.pause_after_current = false;
                    latest_q.is_paused = true;
                    latest_q.waiting_reason = Some("Paused by you".to_string());
                    self.upsert_queue_logged(&latest_q);
                }
            }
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

        if let Some(ref probe) = job.probe {
            let fresh_plan = build_track_plan(
                Path::new(&job.source_path),
                probe,
                &job.recipe,
                &job.compat_overrides,
            );
            if fresh_plan.is_ready {
                job.plan = Some(fresh_plan);
            }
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
        self.upsert_job_logged(&job);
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
        let speed_histories_arc = self.active_speed_histories.clone();
        if let Ok(mut map) = speed_histories_arc.lock() {
            map.insert(job.id.clone(), Vec::new());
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
                    previews_for_cb.update_live_media_time_for_job(&ev.job_id, ev.out_time_secs);
                    if let Ok(mut map) = progresses_arc.lock() {
                        map.insert(ev.job_id.clone(), ev.clone());
                    }
                    if let Ok(mut ap) = progress_arc.lock() {
                        *ap = Some(ev.clone());
                    }
                    if let Some(sp) = ev.speed {
                        if let Ok(mut map) = speed_histories_arc.lock() {
                            let sh = map.entry(ev.job_id.clone()).or_default();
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

        self.previews.clear_active_encode_source_for_job(&job.id);
        // Verification and any bounded recovery still belong to this job.
        if !matches!(outcome, EncodeRunOutcome::Finished { .. }) {
            self.unregister_job_controls(&job.id);
        }
        let last_progress = self
            .active_progresses
            .lock()
            .ok()
            .and_then(|m| m.get(&job.id).cloned());
        self.clear_job_progress(&job.id);

        let attempt_elapsed_secs = encode_started.elapsed().as_secs_f64();
        match outcome {
            EncodeRunOutcome::Canceled {
                mut diagnostics,
                preserved_partial_path,
                preserved_partial_bytes,
            } => {
                if let (Some(path), Some(bytes)) = (preserved_partial_path.as_deref(), preserved_partial_bytes) {
                    if let Err(e) = self.remember_stopped_partial(&job, path, bytes) {
                        diagnostics.push_str(&format!(
                            "\nCould not verify the stopped output ({e}). Inspect '{}' manually before removing it.",
                            path.display()
                        ));
                    }
                }
                self.record_attempt_finish_logged(&attempt_id, None, "canceled");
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
                self.upsert_job_logged(&job);
            }
            EncodeRunOutcome::EarlyAbortedBelowSavings {
                progress_pct,
                est_savings_pct,
                required_savings_pct,
                est_output_bytes,
                diagnostics,
            } => {
                self.record_attempt_finish_logged(&attempt_id, None, "below_savings_early");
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
                self.upsert_job_logged(&job);
            }
            EncodeRunOutcome::DiskReserveCrossed {
                free_bytes,
                reserve_bytes,
                diagnostics,
            } => {
                self.record_attempt_finish_logged(&attempt_id, None, "reserve_crossed");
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
                self.upsert_job_logged(&job);
                self.set_queue_waiting_reason(&queue.id, Some(reason));
            }
            EncodeRunOutcome::Failed {
                exit_code,
                error_message,
                diagnostics,
            } => {
                if is_missing_tool_spawn_error(exit_code, &error_message, &diagnostics) {
                    let _ = self.refresh_tools(true);
                }
                self.record_attempt_finish_logged(&attempt_id, exit_code, "failed");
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
                self.record_attempt_finish_logged(&attempt_id, Some(0), "encoded");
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
                    &cancel_flag,
                    &suspend_flag,
                );
            }
        }

        // Respect Pause after current file
        if let Ok(Some(mut latest_q)) = self.db.get_queue(&queue.id) {
            if latest_q.pause_after_current {
                latest_q.pause_after_current = false;
                latest_q.is_paused = true;
                latest_q.waiting_reason = Some("Paused by you".to_string());
                self.upsert_queue_logged(&latest_q);
            }
        }

        self.emit_snapshot_changed();
    }

    pub(super) fn clear_job_progress(&self, job_id: &str) {
        if let Ok(mut map) = self.active_progresses.lock() {
            map.remove(job_id);
        }
        if let Ok(mut ap) = self.active_progress.lock() {
            if ap.as_ref().map(|p| p.job_id == job_id).unwrap_or(true) {
                *ap = self
                    .active_progresses
                    .lock()
                    .ok()
                    .and_then(|m| m.values().next().cloned());
            }
        }
        if let Ok(mut map) = self.active_speed_histories.lock() {
            map.remove(job_id);
        }
        if !self.has_active_encode() {
            if let Ok(mut sh) = self.active_speed_history.lock() {
                sh.clear();
            }
        }

    }

    fn unregister_job_controls(&self, job_id: &str) {
        if let Ok(mut flags) = self.active_cancel_flags.lock() {
            flags.remove(job_id);
        }
        if let Ok(mut flags) = self.active_suspend_flags.lock() {
            flags.remove(job_id);
        }
        if let Ok(mut cf) = self.active_cancel_flag.lock() {
            if cf.as_ref().map(|(id, _)| id == job_id).unwrap_or(false) {
                *cf = self
                    .active_cancel_flags
                    .lock()
                    .ok()
                    .and_then(|flags| flags.iter().next().map(|(k, v)| (k.clone(), v.clone())));
            }
        }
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
        _dest_volume_id: &str,
        reserve_bytes: u64,
        diagnostics: &str,
        cancel_flag: &Arc<AtomicBool>,
        suspend_flag: &Arc<AtomicBool>,
    ) {
        job.status = JobStatus::Verifying;
        if needs_coverage(job) {
            job.status_reason = Some("Checking actual video timestamps against the source…".into());
        }
        job.updated_at = Utc::now().timestamp();
        self.upsert_job_logged(job);
        self.emit_snapshot_changed();

        let Some(ref src_probe) = job.probe else {
            self.unregister_job_controls(&job.id);
            remove_file_if_exists_logged(partial_path);
            remove_dir_if_exists_logged(staging_dir);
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
            self.unregister_job_controls(&job.id);
            remove_file_if_exists_logged(partial_path);
            remove_dir_if_exists_logged(staging_dir);
            self.mark_job_failed(queue, job, "verifying", "Missing track plan", diagnostics);
            return;
        };

        let require_full_decode =
            queue.full_decode_verify || job.cleanup_policy == CleanupPolicy::TrashAfterEachFile;

        let mut gap = None;
        let mut report = verify_with_cancel(
            ffprobe_path,
            ffmpeg_path,
            Path::new(&job.source_path),
            src_probe,
            partial_path,
            &job.recipe,
            plan,
            require_full_decode,
            Some(cancel_flag),
            &mut gap,
        );

        let mut details = diagnostics.to_string();
        let mut review = None;
        if let Some(interruption) = gap {
            match self.handle_video_interruption(queue, job, ffmpeg_path, ffprobe_path, staging_dir,
                partial_path, attempt_id, reserve_bytes, cancel_flag, suspend_flag, interruption,
                &mut report, &mut details) {
                Ok(reason) => review = reason,
                Err(e) => {
                    report.passed = false;
                    report.details.push_str(&format!("\nRecovery stopped: {e}"));
                }
            }
        }
        let diagnostics = details.as_str();
        self.unregister_job_controls(&job.id);
        if cancel_flag.load(Ordering::Relaxed) {
            remove_file_if_exists_logged(partial_path);
            remove_dir_if_exists_logged(staging_dir);
            job.status = JobStatus::Canceled;
            job.status_reason = Some("Canceled before publication · original kept".into());
            job.full_decode_verified = false;
            job.cleanup_outcome = CleanupOutcome::Kept;
            job.updated_at = Utc::now().timestamp();
            self.upsert_job_logged(job);
            return;
        }

        let mut verification_override_reason: Option<String> = None;
        if !report.passed && review.is_none() {
            let is_overridable_warning = job.recipe.tolerant_decode
                && report.output_bytes > 0
                && partial_path.is_file()
                && (report.details.contains("Video coverage check failed")
                    || report.details.contains("Incomplete moving-video coverage")
                    || report.details.contains("Duration mismatch"));
            if is_overridable_warning {
                verification_override_reason = Some(format!("{}: {}", report.summary, report.details));
            } else {
                job.status_reason = None;
                job.full_decode_verified = false;
                job.cleanup_outcome = CleanupOutcome::Kept;
                remove_file_if_exists_logged(partial_path);
                remove_dir_if_exists_logged(staging_dir);
                self.mark_job_failed(
                    queue,
                    job,
                    "verifying",
                    &format!("{}: {}", report.summary, report.details),
                    diagnostics,
                );
                return;
            }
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
                remove_file_if_exists_logged(partial_path);
                remove_dir_if_exists_logged(staging_dir);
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
                self.upsert_job_logged(job);
                return;
            }
        }

        // Persist staged output intent immediately after verification so staged file is always recoverable
        // Automatic Replace can wait on duplicate checks after verification.
        // Bind the output now, not to whatever occupies this path later.
        let staged_identity = if job.output_mode == OutputMode::ReplaceOriginal
            && job.replace_behavior != ReplaceBehavior::KeepForComparison
        {
            crate::platform::capture_file_identity_with_sampled_blake3(partial_path, None, None)
        } else {
            capture_file_identity(partial_path)
        };
        let staged_fp = match staged_identity {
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
        let copy_review = if review.is_none()
            && verification_override_reason.is_none()
            && job.output_mode == OutputMode::ReplaceOriginal
        {
            crate::queue_ops::copy_review::needs_copy_review(self, job)
        } else {
            Ok(false)
        };
        let defer_to_copy_review = !matches!(&copy_review, Ok(false));
        let initial_state = if review.is_some() || verification_override_reason.is_some() {
            "needs_attention"
        } else if defer_to_copy_review {
            "awaiting_exact_path_review"
        } else {
            "pending"
        };
        if let Err(e) = self.db.save_encode_intent_with_state(
            &intent_id,
            &job.id,
            attempt_id,
            &partial_path.to_string_lossy(),
            &staged_fp.volume_id,
            &staged_fp.file_id,
            report.output_bytes,
            &final_dest.to_string_lossy(),
            Some(&staged_fp.head_hash),
            initial_state,
        ) {
            if review.is_some() {
                remove_file_if_exists_logged(partial_path);
                remove_dir_if_exists_logged(staging_dir);
                self.mark_job_failed(queue, job, "verifying", &format!("Could not safely stage video for review: {e}"), diagnostics);
                return;
            }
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
            if let Err(e) = self.upsert_job_with_retry(job) {
                eprintln!("[scheduler::dispatch] failed to persist pre-review job {}: {e}", job.id);
            }
            self.emit_snapshot_changed();
            return;
        }

        if let Some(reason) = verification_override_reason {
            let message = format!(
                "This output video may be problematic ({reason}). Do you still want to keep the output video? Inspect the staged file, then choose Keep / Save Output… to use it or Discard to remove it."
            );
            job.status = JobStatus::NeedsAttention;
            job.cleanup_outcome = CleanupOutcome::Kept;
            job.full_decode_verified = false;
            job.staged_path = Some(partial_path.to_string_lossy().into_owned());
            job.staged_bytes = Some(report.output_bytes);
            job.output_bytes = Some(report.output_bytes);
            job.status_reason = Some(message.clone());
            job.error_message = Some(message);
            job.error_stage = Some("verification_override".into());
            job.diagnostics = Some(diagnostics.into());
            job.updated_at = Utc::now().timestamp();
            if let Err(e) = self.upsert_job_with_retry(job) {
                eprintln!("[scheduler::dispatch] failed to persist verification_override job {}: {e}", job.id);
                self.mark_publish_intent_needs_attention(&intent_id, "verification_override upsert failure");
            }
            self.emit_snapshot_changed();
            return;
        }

        if let Some(reason) = review {
            let message = format!("{reason} Original kept. Review the staged output and choose Keep Both or Discard.");
            job.status = JobStatus::NeedsAttention;
            job.cleanup_policy = CleanupPolicy::KeepOriginals;
            job.cleanup_outcome = CleanupOutcome::Kept;
            job.consent_id = None;
            job.full_decode_verified = false;
            job.staged_path = Some(partial_path.to_string_lossy().into_owned());
            job.staged_bytes = Some(report.output_bytes);
            job.output_bytes = Some(report.output_bytes);
            job.status_reason = Some(message.clone());
            job.error_message = Some(message);
            job.error_stage = Some("video_gap_review".into());
            job.diagnostics = Some(diagnostics.into());
            job.updated_at = Utc::now().timestamp();
            if let Err(e) = self.upsert_job_with_retry(job) {
                eprintln!("[scheduler::dispatch] failed to persist video_gap_review job {}: {e}", job.id);
                self.mark_publish_intent_needs_attention(&intent_id, "video_gap_review upsert failure");
            }
            self.emit_snapshot_changed();
            return;
        }

        // Final free-space & mount recheck before publication (preserve staged file on trouble!)
        let dest_parent = final_dest.parent().unwrap_or_else(|| Path::new("."));
        if let Ok(vs) = disk_space_for_path(dest_parent) {
            if let Err(mount_err) = validate_destination_volume_mount(&final_dest, &vs) {
                let reason = format!(
                    "Destination drive changed before publication ({mount_err}); staged output preserved for review."
                );
                if let Ok(mut bv) = self.blocked_volumes.lock() {
                    bv.insert(vs.volume_id.clone(), reason.clone());
                }
                self.mark_publish_intent_needs_attention(&intent_id, "mount validation failed");
                job.status = JobStatus::NeedsAttention;
                job.output_bytes = Some(report.output_bytes);
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(reason);
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                if let Err(e) = self.upsert_job_with_retry(job) {
                    eprintln!("[scheduler::dispatch] failed to persist mount-error job {}: {e}", job.id);
                }
                return;
            }
            if let Ok(mut bv) = self.blocked_volumes.lock() {
                bv.remove(&vs.volume_id);
            }
            job.dest_volume_id = Some(vs.volume_id.clone());
            if reserve_bytes > 0 && vs.free_bytes < reserve_bytes {
                let reason = "Destination free space below reserve before publication; staged output preserved.".to_string();
                if let Ok(mut bv) = self.blocked_volumes.lock() {
                    bv.insert(vs.volume_id.clone(), reason.clone());
                }
                self.mark_publish_intent_needs_attention(&intent_id, "low free space before publication");
                job.status = JobStatus::NeedsAttention;
                job.output_bytes = Some(report.output_bytes);
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(reason);
                job.diagnostics = Some(diagnostics.to_string());
                job.updated_at = Utc::now().timestamp();
                if let Err(e) = self.upsert_job_with_retry(job) {
                    eprintln!("[scheduler::dispatch] failed to persist low-space job {}: {e}", job.id);
                }
                return;
            }
        }

        if defer_to_copy_review {
            job.status = JobStatus::NeedsAttention;
            job.staged_path = Some(partial_path.to_string_lossy().to_string());
            job.staged_bytes = Some(report.output_bytes);
            job.output_bytes = Some(report.output_bytes);
            job.full_decode_verified = report.full_decode_verified;
            job.error_stage = Some("exact_copy_review".into());
            job.error_message = Some(match copy_review {
                Ok(_) => "Matching original copies found. Choose what to do with each path; all originals are kept until you apply choices.".into(),
                Err(err) => format!("Original paths could not be verified: {err}. Encoded output was staged; originals were not changed."),
            });
            job.updated_at = Utc::now().timestamp();
            if let Err(e) = self.upsert_job_with_retry(job) {
                eprintln!("[scheduler::dispatch] failed to persist exact_copy_review job {}: {e}", job.id);
                self.mark_publish_intent_needs_attention(&intent_id, "exact_copy_review upsert failure");
            }
            self.emit_snapshot_changed();
            return;
        }

        // Keep the pre-replace full digest only when it already exists or a
        // separate ready/queued source actually matches the quick fingerprint.
        // Equal file size alone does not justify a whole-file read.
        let saved_full = job.source_fingerprint.as_ref().and_then(|fp| fp.full_blake3.clone());
        let primary_source_full_blake3 = saved_full.or_else(|| {
            if !self.db.has_same_size_sibling_in_queue(&queue.id, &job.id, job.input_bytes).ok()? {
                return None;
            }
            let candidates = self.db.list_ready_or_queued_jobs_for_queue(&queue.id).ok()?;
            candidates.iter().any(|candidate| {
                candidate.id != job.id && !needs_coverage(candidate)
                    && candidate.plan.as_ref().is_some_and(|plan| plan.is_ready)
                    && jobs_share_encode_settings(job, candidate)
                    && quick_source_content_may_match(job, candidate)
            }).then(|| {
                ensure_source_full_blake3(job.source_fingerprint.as_mut(), Path::new(&job.source_path))
            }).flatten()
        });

        // Durable publication
        job.status = JobStatus::Publishing;
        job.updated_at = Utc::now().timestamp();
        if let Err(e) = self.upsert_job_with_retry(job) {
            eprintln!("[scheduler::dispatch] failed to persist publishing status for job {}: {e}", job.id);
        }
        self.emit_snapshot_changed();

        let published = self.publish_staged_to_destination(
            queue,
            job,
            &intent_id,
            staging_dir,
            partial_path,
            &staged_fp,
            &mut final_dest,
            report.output_bytes,
            report.full_decode_verified,
            report.summary,
            Some(diagnostics),
            false,
            Some(ffprobe_path),
            Some(ffmpeg_path),
        );
        if published {
            if let Some(ref b3) = primary_source_full_blake3 {
                self.fan_out_duplicate_jobs(
                    queue,
                    job,
                    &final_dest,
                    report.output_bytes,
                    report.full_decode_verified,
                    b3,
                    Some(ffprobe_path),
                    Some(ffmpeg_path),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_staged_to_destination(
        &self,
        queue: &QueueTab,
        job: &mut JobRecord,
        intent_id: &str,
        staging_dir: &Path,
        partial_path: &Path,
        staged_fp: &SourceFingerprint,
        final_dest: &mut PathBuf,
        output_bytes: u64,
        full_decode_verified: bool,
        status_summary: String,
        diagnostics: Option<&str>,
        is_reuse: bool,
        ffprobe_path: Option<&Path>,
        ffmpeg_path: Option<&Path>,
    ) -> bool {
        if job.output_mode == OutputMode::ReplaceOriginal {
            let src_path = PathBuf::from(&job.source_path);
            // A byte match makes the encode reusable, not the authority to
            // replace a second path. Keep the reused output for this exact
            // job's explicit confirmation, including late/completed reuse.
            if is_reuse || job.replace_behavior == ReplaceBehavior::KeepForComparison {
                if !is_reuse
                    && !crate::platform::paths_refer_to_same_file(&src_path, final_dest)
                    && !final_dest.exists()
                    && publish_staged_file(partial_path, final_dest, true)
                        == PublishOutcome::Published
                {
                    self.update_publish_intent_state_logged(intent_id, "published", None);
                    remove_dir_if_exists_logged(staging_dir);
                    job.status = JobStatus::NeedsAttention;
                    job.output_bytes = Some(output_bytes);
                    job.output_fingerprint = capture_file_identity_with_blake3(final_dest).ok();
                    job.full_decode_verified = full_decode_verified;
                    job.error_stage = Some("confirm_replace".to_string());
                    job.error_message = Some(
                        "Encoded output saved alongside original. Compare quality before removing original."
                            .to_string(),
                    );
                    job.cleanup_outcome = CleanupOutcome::Pending;
                    if let Some(diag) = diagnostics {
                        job.diagnostics = Some(diag.to_string());
                    }
                    job.updated_at = Utc::now().timestamp();
                    self.upsert_job_logged(job);
                    return false;
                }
                self.update_publish_intent_state_logged(
                        intent_id,
                        if is_reuse { "awaiting_exact_path_review" } else { "awaiting_confirmation" },
                        None,
                    );
                job.status = JobStatus::NeedsAttention;
                job.staged_path = Some(partial_path.to_string_lossy().to_string());
                job.staged_bytes = Some(output_bytes);
                job.output_bytes = Some(output_bytes);
                job.full_decode_verified = full_decode_verified;
                if is_reuse {
                    job.status_reason = Some(status_summary);
                }
                job.error_stage = Some(
                    if is_reuse { "exact_copy_review" } else { "confirm_replace" }.to_string()
                );
                job.error_message = Some(if is_reuse {
                    "Reused encode is staged. Review this exact original path before replacing it; other copies have not been changed by this action."
                        .to_string()
                } else {
                    "Encoded & verified. Compare Original vs Encoded before replacing (staged file preserved)."
                        .to_string()
                });
                if let Some(diag) = diagnostics {
                    job.diagnostics = Some(diag.to_string());
                }
                job.updated_at = Utc::now().timestamp();
                self.upsert_job_logged(job);
                return false;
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
                    self.update_publish_intent_state_logged(intent_id, "needs_attention", None);
                    job.status = JobStatus::NeedsAttention;
                    job.staged_path = Some(partial_path.to_string_lossy().to_string());
                    job.staged_bytes = Some(output_bytes);
                    job.output_bytes = Some(output_bytes);
                    job.full_decode_verified = full_decode_verified;
                    job.error_stage = Some("publishing".to_string());
                    job.error_message = Some(
                        "Original source file is protected (Protect / Keep Original) and cannot be replaced automatically. Original and verified staged output were preserved."
                            .to_string(),
                    );
                    if let Some(diag) = diagnostics {
                        job.diagnostics = Some(diag.to_string());
                    }
                    job.updated_at = Utc::now().timestamp();
                    self.upsert_job_logged(job);
                    return false;
                }
                Err(e) => {
                    self.update_publish_intent_state_logged(intent_id, "needs_attention", None);
                    job.status = JobStatus::NeedsAttention;
                    job.staged_path = Some(partial_path.to_string_lossy().to_string());
                    job.staged_bytes = Some(output_bytes);
                    job.output_bytes = Some(output_bytes);
                    job.full_decode_verified = full_decode_verified;
                    job.error_stage = Some("publishing".to_string());
                    job.error_message = Some(format!(
                        "Cannot verify file protection state before automatic replacement ({e}); original and verified staged output were preserved."
                    ));
                    if let Some(diag) = diagnostics {
                        job.diagnostics = Some(diag.to_string());
                    }
                    job.updated_at = Utc::now().timestamp();
                    self.upsert_job_logged(job);
                    return false;
                }
                Ok(false) => {}
            }

            // Never overwrite an unrelated existing sibling when the target container changes.
            if !crate::platform::paths_refer_to_same_file(&src_path, final_dest)
                && final_dest.exists()
            {
                self.update_publish_intent_state_logged(intent_id, "needs_attention", None);
                job.status = JobStatus::NeedsAttention;
                job.staged_path = Some(partial_path.to_string_lossy().to_string());
                job.staged_bytes = Some(output_bytes);
                job.output_bytes = Some(output_bytes);
                job.full_decode_verified = full_decode_verified;
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(format!(
                    "Destination '{}' already exists as a different sibling file (source is '{}'); refusing to overwrite. Original and verified staged output were preserved — resolve to a fresh filename.",
                    final_dest.display(),
                    src_path.display()
                ));
                if let Some(diag) = diagnostics {
                    job.diagnostics = Some(diag.to_string());
                }
                job.updated_at = Utc::now().timestamp();
                self.upsert_job_logged(job);
                return false;
            }

            let prefer_trash =
                matches!(destination_capabilities(final_dest), Ok(c) if c.supports_trash);
            let replacement = job.source_fingerprint.as_ref()
                .ok_or_else(|| "Cannot verify the original. Keep Both to save the encoded copy separately.".to_string())
                .and_then(|original| {
                    fault_tolerant_replace_file_with_staged_check(
                        partial_path,
                        &src_path,
                        final_dest,
                        output_bytes,
                        Some(original),
                        prefer_trash,
                        false,
                        Some(staged_fp),
                        None,
                    )
                });
            match replacement {
                Ok(_) => {
                    self.update_publish_intent_state_logged(intent_id, "published", None);
                    remove_dir_if_exists_logged(staging_dir);
                    self.complete_published_job(
                        job,
                        ffprobe_path,
                        ffmpeg_path,
                        final_dest,
                        output_bytes,
                        full_decode_verified,
                        status_summary,
                        diagnostics.unwrap_or(""),
                        true,
                    );
                    return true;
                }
                Err(e) => {
                    self.update_publish_intent_state_logged(intent_id, "failed", None);
                    job.status = JobStatus::NeedsAttention;
                    job.staged_path = Some(partial_path.to_string_lossy().to_string());
                    job.staged_bytes = Some(output_bytes);
                    job.output_bytes = Some(output_bytes);
                    job.full_decode_verified = full_decode_verified;
                    job.error_stage = Some("publishing".to_string());
                    job.error_message = Some(e);
                    if let Some(diag) = diagnostics {
                        job.diagnostics = Some(diag.to_string());
                    }
                    job.updated_at = Utc::now().timestamp();
                    self.upsert_job_logged(job);
                    return false;
                }
            }
        }

        let mut publish_res = publish_staged_file(partial_path, final_dest, true);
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
                *final_dest = resolved;
                job.destination_path = final_dest.to_string_lossy().to_string();
                self.update_publish_intent_state_logged(
                    intent_id,
                    "pending",
                    Some(&job.destination_path),
                );
                publish_res = publish_staged_file(partial_path, final_dest, true);
            }
        }

        match publish_res {
            PublishOutcome::Published => {
                self.update_publish_intent_state_logged(intent_id, "published", None);
                remove_dir_if_exists_logged(staging_dir);
                self.complete_published_job(
                    job,
                    ffprobe_path,
                    ffmpeg_path,
                    final_dest,
                    output_bytes,
                    full_decode_verified,
                    status_summary,
                    diagnostics.unwrap_or(""),
                    false,
                );
                true
            }
            PublishOutcome::DestinationExists => {
                self.update_publish_intent_state_logged(intent_id, "failed", None);
                job.status = JobStatus::NeedsAttention;
                job.output_bytes = Some(output_bytes);
                job.full_decode_verified = full_decode_verified;
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(
                    "Destination file already exists; staged output preserved for your decision."
                        .to_string(),
                );
                if let Some(diag) = diagnostics {
                    job.diagnostics = Some(diag.to_string());
                }
                job.updated_at = Utc::now().timestamp();
                self.upsert_job_logged(job);
                false
            }
            PublishOutcome::Error(e) => {
                self.update_publish_intent_state_logged(intent_id, "failed", None);
                job.status = JobStatus::NeedsAttention;
                job.output_bytes = Some(output_bytes);
                job.full_decode_verified = full_decode_verified;
                job.error_stage = Some("publishing".to_string());
                job.error_message = Some(e);
                if let Some(diag) = diagnostics {
                    job.diagnostics = Some(diag.to_string());
                }
                job.updated_at = Utc::now().timestamp();
                self.upsert_job_logged(job);
                false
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
        self.invalidate_volume_info_cache();
        let old_source_path = job.source_path.clone();
        let final_dest_str = final_dest.to_string_lossy().to_string();
        job.status = JobStatus::Completed;
        job.destination_path = final_dest_str.clone();
        job.output_bytes = Some(output_bytes);
        let new_fp = if replaced_original {
            capture_file_identity(final_dest).ok()
        } else {
            crate::platform::common::capture_paired_file_identity(final_dest).ok()
        };
        if replaced_original {
            if job.original_source_path.is_none() {
                job.original_source_path = Some(old_source_path.clone());
            }
            if job.original_probe.is_none() {
                job.original_probe = job.probe.clone();
            }
            if let Some(mut new_probe) = ffprobe_path.and_then(|fp| probe_file(fp, final_dest).ok())
            {
                if new_probe.format.duration_secs.is_none() {
                    new_probe.format.duration_secs =
                        job.probe.as_ref().and_then(|p| p.format.duration_secs);
                }
                job.probe = Some(new_probe);
            }
            job.source_path = final_dest_str;
            if let Some(new_name) = final_dest.file_name().and_then(|n| n.to_str()) {
                let rel_p = Path::new(&job.source_rel_path);
                job.source_rel_path = match rel_p.parent().filter(|p| !p.as_os_str().is_empty()) {
                    Some(parent) => parent.join(new_name).to_string_lossy().replace('\\', "/"),
                    None => new_name.to_string(),
                };
            }
            job.source_fingerprint = new_fp.clone();
        }
        job.output_fingerprint = new_fp;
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
        self.upsert_job_logged(job);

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
        if let Err(e) = crate::catalog::register_derived_file(
            &self.db,
            &old_source_path,
            final_dest,
            rel_type,
            details,
            true,
            ffprobe_path,
        ) {
            eprintln!("[scheduler] failed to register derived file for job {}: {e}", job.id);
        }

        if replaced_original {
            crate::cache::purge_owner(&self.db, "source", &old_source_path);
            if let Some(fp) = job.output_fingerprint.as_ref() {
                if let Err(e) = crate::catalog::rebind_replaced_catalog_location(
                    &self.db,
                    Path::new(&old_source_path),
                    final_dest,
                    fp,
                ) {
                    eprintln!(
                        "[scheduler::dispatch] rebind_replaced_catalog_location failed for {}: {e}",
                        final_dest.display()
                    );
                }
            }
        }

        if !replaced_original && job.cleanup_policy == CleanupPolicy::TrashAfterEachFile {
            let _guard = self.cleanup_lock.lock();
            if let Err(e) = execute_cleanup_for_job(&self.db, ffmpeg_path, &job.id, true) {
                eprintln!("[scheduler] failed to execute cleanup for job {}: {e}", job.id);
            }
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
        self.upsert_job_logged(job);

        if let Ok(Some(mut latest_q)) = self.db.get_queue(&queue.id) {
            if latest_q.error_policy == ErrorPolicy::PauseOnFirst {
                latest_q.is_paused = true;
                latest_q.waiting_reason = Some(format!("Paused on error: {cause}"));
                self.upsert_queue_logged(&latest_q);
            }
        }
    }

    fn release_preflight_claim(&self, job: &mut JobRecord) {
        if job.status == JobStatus::Probing {
            self.release_job_dispatch_claim_logged(&job.id);
            job.status = JobStatus::Ready;
        }
    }

    fn set_queue_waiting_reason(&self, queue_id: &str, reason: Option<String>) {
        if let Ok(Some(mut latest_q)) = self.db.get_queue(queue_id) {
            latest_q.waiting_reason = reason;
            self.upsert_queue_logged(&latest_q);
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
                self.upsert_job_logged(&job);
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
                self.upsert_job_logged(&job);
                self.emit_snapshot_changed();
                return Err(msg);
            }
        };
        let plan = build_track_plan(src_path, &probe, &job.recipe, &job.compat_overrides);

        // Validate actual destination mount unconditionally (never silently fall back to boot drive!)
        let dest_parent = Path::new(&job.destination_path)
            .parent()
            .unwrap_or_else(|| Path::new("."));
        match disk_space_for_path(dest_parent) {
            Ok(vs) => {
                if let Err(mount_err) =
                    validate_destination_volume_mount(Path::new(&job.destination_path), &vs)
                {
                    let msg = format!(
                        "Destination volume is disconnected ({mount_err}). Reconnect drive or choose a new destination."
                    );
                    job.error_stage = Some("preflight".to_string());
                    job.error_message = Some(msg.clone());
                    job.updated_at = Utc::now().timestamp();
                    self.upsert_job_logged(&job);
                    self.emit_snapshot_changed();
                    return Err(msg);
                }
                if let Ok(mut bv) = self.blocked_volumes.lock() {
                    bv.remove(&vs.volume_id);
                }
                job.dest_volume_id = Some(vs.volume_id);
            }
            Err(e) => {
                let msg = format!("Destination volume unavailable: {e}");
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(msg.clone());
                job.updated_at = Utc::now().timestamp();
                self.upsert_job_logged(&job);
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
        if plan.is_ready {
            job.status = JobStatus::Ready;
            job.error_stage = None;
            job.error_message = None;
            job.status_reason = None;
        } else {
            job.status = JobStatus::NeedsAttention;
            job.error_stage = Some("planning".to_string());
            job.error_message = plan.issues.first().map(|i| i.summary.clone());
            job.status_reason = None;
        }
        job.plan = Some(plan);
        job.updated_at = Utc::now().timestamp();
        self.db.upsert_job(&job)?;
        self.wake_scheduler();
        self.emit_snapshot_changed();
        Ok(job)
    }

    pub fn recheck_volumes_and_resume(&self) {
        self.invalidate_volume_info_cache();
        if let Ok(mut bv) = self.blocked_volumes.lock() {
            bv.clear();
        }
        if let Ok(queues) = self.db.list_queues() {
            for mut q in queues {
                if q.is_running && !q.is_paused {
                    q.waiting_reason = None;
                    self.upsert_queue_logged(&q);
                }
                if let Ok(jobs) = self.db.list_jobs_for_queue(&q.id) {
                    for mut job in jobs {
                        if matches!(
                            job.status,
                            JobStatus::Completed
                                | JobStatus::Canceled
                                | JobStatus::Probing
                                | JobStatus::Encoding
                                | JobStatus::Verifying
                                | JobStatus::Publishing
                        ) {
                            continue;
                        }
                        if job.destination_path.is_empty() {
                            continue;
                        }
                        let is_stale_vol_err = job
                            .error_message
                            .as_deref()
                            .map(|m| {
                                let lower = m.to_ascii_lowercase();
                                lower.contains("disconnected or remounted")
                                    || lower.contains("destination drive disconnected")
                                    || lower.contains("destination drive unavailable")
                                    || lower.contains("destination drive changed before publication")
                                    || lower.contains("destination volume is disconnected")
                                    || lower.contains("destination volume unavailable")
                                    || lower.contains("insufficient free space")
                                    || lower.contains("insufficient working space")
                            })
                            .unwrap_or(false);
                        // Only stat jobs that actually failed on a stale volume/space check;
                        // avoid unnecessary statfs calls across large Listed/Ready queues.
                        if !(is_stale_vol_err
                            && matches!(job.status, JobStatus::Failed | JobStatus::NeedsAttention))
                        {
                            continue;
                        }
                        let dest_p = Path::new(&job.destination_path);
                        let dest_parent = dest_p.parent().unwrap_or_else(|| Path::new("."));
                        let Ok(vs) = disk_space_for_path(dest_parent) else {
                            continue;
                        };
                        if validate_destination_volume_mount(dest_p, &vs).is_err() {
                            continue;
                        }
                        job.dest_volume_id = Some(vs.volume_id.clone());
                        job.error_stage = None;
                        job.error_message = None;
                        if job.plan.as_ref().map(|p| p.is_ready).unwrap_or(false) {
                            job.status = JobStatus::Ready;
                        }
                        job.updated_at = Utc::now().timestamp();
                        self.upsert_job_logged(&job);
                    }
                }
            }
        }
        self.wake_scheduler();
        self.emit_snapshot_changed();
    }

    fn try_reuse_completed_duplicate_encode(
        &self,
        queue: &QueueTab,
        job: &mut JobRecord,
        ffprobe_path: Option<&Path>,
        ffmpeg_path: Option<&Path>,
    ) -> bool {
        // Historical tolerant encodes may predate packet timeline checks.
        if needs_coverage(job) {
            return false;
        }
        let Ok(completed_jobs) = self.db.list_completed_jobs_for_queue(&queue.id) else {
            return false;
        };
        let matching_candidates: Vec<JobRecord> = completed_jobs
            .into_iter()
            .filter(|c| {
                c.id != job.id
                    && !needs_coverage(c)
                    && quick_source_content_may_match(job, c)
                    && jobs_share_encode_settings(job, c)
                    && Path::new(&c.destination_path).is_file()
            })
            .collect();
        if matching_candidates.is_empty() {
            return false;
        }

        let Some(job_b3) =
            ensure_source_full_blake3(job.source_fingerprint.as_mut(), Path::new(&job.source_path))
        else {
            return false;
        };

        for mut cand in matching_candidates {
            // For ReplaceOriginal, cand.source_path now holds the encoded bytes after replacement,
            // so we must only trust the pre-replace full_blake3 recorded in source_fingerprint.
            let cand_b3 = if cand.output_mode == OutputMode::ReplaceOriginal {
                cand.source_fingerprint
                    .as_ref()
                    .and_then(|fp| fp.full_blake3.clone())
            } else {
                ensure_source_full_blake3(
                    cand.source_fingerprint.as_mut(),
                    Path::new(&cand.source_path),
                )
            };
            if cand_b3.as_deref() != Some(job_b3.as_str()) {
                continue;
            }

            let encoded_path = Path::new(&cand.destination_path);
            let Ok(encoded_fp) = capture_file_identity(encoded_path) else {
                continue;
            };
            if let Some(ref expected_out_fp) = cand.output_fingerprint {
                if encoded_fp.size_bytes != expected_out_fp.size_bytes
                    || encoded_fp.head_hash != expected_out_fp.head_hash
                {
                    continue;
                }
            }
            let output_bytes = cand.output_bytes.unwrap_or(encoded_fp.size_bytes);
            let primary_name = Path::new(&cand.source_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| cand.source_rel_path.clone());

            if self.publish_reused_output_for_job(
                queue,
                job,
                &primary_name,
                encoded_path,
                output_bytes,
                cand.full_decode_verified,
                ffprobe_path,
                ffmpeg_path,
            ) {
                return true;
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn fan_out_duplicate_jobs(
        &self,
        queue: &QueueTab,
        primary: &JobRecord,
        encoded_file: &Path,
        output_bytes: u64,
        full_decode_verified: bool,
        primary_full_blake3: &str,
        ffprobe_path: Option<&Path>,
        ffmpeg_path: Option<&Path>,
    ) {
        if needs_coverage(primary) || !encoded_file.is_file() {
            return;
        }
        let Ok(candidates) = self.db.list_ready_or_queued_jobs_for_queue(&queue.id) else {
            return;
        };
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
        let primary_name = Path::new(&primary.source_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| primary.source_rel_path.clone());

        let mut any_fanned_out = false;
        for mut cand in candidates {
            if self.update_holds_admissions() {
                break;
            }
            if cand.id == primary.id
                || needs_coverage(&cand)
                || in_flight_jobs.contains(&cand.id)
                || !cand.plan.as_ref().map(|p| p.is_ready).unwrap_or(false)
                || !quick_source_content_may_match(primary, &cand)
                || !jobs_share_encode_settings(primary, &cand)
            {
                continue;
            }
            let dest_key = if cand.output_mode == OutputMode::ReplaceOriginal {
                cand.source_path.to_ascii_lowercase()
            } else {
                cand.destination_path.to_ascii_lowercase()
            };
            if in_flight_dests.contains(&dest_key) {
                continue;
            }

            let Some(cand_b3) = ensure_source_full_blake3(
                cand.source_fingerprint.as_mut(),
                Path::new(&cand.source_path),
            ) else {
                continue;
            };
            if cand_b3 != primary_full_blake3 {
                continue;
            }

            let Ok(admissions) = self.update_drain.lock() else { break };
            if *admissions != super::UpdateDrain::Idle {
                break;
            }
            let Ok(Some(mut claimed)) = self.db.claim_job_for_dispatch(&cand.id) else {
                continue;
            };
            // This additional file is now admitted as part of the active
            // primary worker. The updater still waits for that worker to exit.
            drop(admissions);
            if let Some(ref mut fp) = claimed.source_fingerprint {
                if fp.full_blake3.is_none() {
                    fp.full_blake3 = Some(cand_b3);
                }
            }
            if self.publish_reused_output_for_job(
                queue,
                &mut claimed,
                &primary_name,
                encoded_file,
                output_bytes,
                full_decode_verified,
                ffprobe_path,
                ffmpeg_path,
            ) {
                any_fanned_out = true;
            }
        }
        if any_fanned_out {
            self.emit_snapshot_changed();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_reused_output_for_job(
        &self,
        queue: &QueueTab,
        job: &mut JobRecord,
        primary_source_name: &str,
        encoded_file: &Path,
        output_bytes: u64,
        full_decode_verified: bool,
        ffprobe_path: Option<&Path>,
        ffmpeg_path: Option<&Path>,
    ) -> bool {
        let src_path = PathBuf::from(&job.source_path);
        let mut final_dest = PathBuf::from(&job.destination_path);
        let dest_parent = final_dest.parent().unwrap_or_else(|| Path::new("."));

        // Re-verify duplicate source file has not changed since import/enqueue.
        let fp_res = if job
            .source_fingerprint
            .as_ref()
            .and_then(|p| p.full_blake3.as_ref())
            .is_some()
        {
            if job.source_fingerprint.as_ref().is_some_and(|fp| fp.sampled_blake3.is_some()) {
                crate::platform::common::capture_paired_file_identity(&src_path)
            } else {
                capture_file_identity_with_blake3(&src_path)
            }
        } else {
            capture_file_identity(&src_path)
        };
        match fp_res {
            Ok(mut fp) => {
                if let Some(ref prev_fp) = job.source_fingerprint {
                    if !source_fingerprint_matches(prev_fp, &fp) {
                        self.release_preflight_claim(job);
                        return false;
                    }
                    if fp.full_blake3.is_none() {
                        fp.full_blake3 = prev_fp.full_blake3.clone();
                    }
                }
                job.source_fingerprint = Some(fp);
            }
            Err(_) => {
                self.release_preflight_claim(job);
                return false;
            }
        }

        if job.output_mode == OutputMode::TemplateFolder && final_dest == src_path {
            self.release_preflight_claim(job);
            return false;
        }
        if let Ok(caps) = destination_capabilities(dest_parent) {
            if caps.is_read_only || !caps.is_writable {
                self.release_preflight_claim(job);
                return false;
            }
        }

        let Ok(vol_stats) = disk_space_for_path(dest_parent) else {
            self.release_preflight_claim(job);
            return false;
        };
        if validate_destination_volume_mount(&final_dest, &vol_stats).is_err() {
            self.release_preflight_claim(job);
            return false;
        }
        job.dest_volume_id = Some(vol_stats.volume_id.clone());
        let reserve_bytes = self
            .db
            .get_volume_reserve(&vol_stats.volume_id)
            .ok()
            .flatten()
            .unwrap_or(0);
        if vol_stats.free_bytes.saturating_sub(reserve_bytes) < output_bytes {
            self.release_preflight_claim(job);
            return false;
        }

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
            "reuse.{}.{}.ffq-part",
            attempt_id,
            job.recipe.container.ext()
        ));

        if let Err(e) = std::fs::create_dir_all(&staging_dir)
            .and_then(|_| std::fs::copy(encoded_file, &partial_path).map(|_| ()))
        {
            eprintln!(
                "[scheduler] failed to stage reused output {} -> {}: {e}",
                encoded_file.display(),
                partial_path.display()
            );
            remove_file_if_exists_logged(&partial_path);
            remove_dir_if_exists_logged(&staging_dir);
            self.release_preflight_claim(job);
            return false;
        }

        let Ok(staged_fp) = capture_file_identity(&partial_path) else {
            remove_file_if_exists_logged(&partial_path);
            remove_dir_if_exists_logged(&staging_dir);
            self.release_preflight_claim(job);
            return false;
        };
        let intent_id = Uuid::new_v4().to_string();
        if self
            .db
            .save_encode_intent_with_state(
                &intent_id,
                &job.id,
                &attempt_id,
                &partial_path.to_string_lossy(),
                &staged_fp.volume_id,
                &staged_fp.file_id,
                output_bytes,
                &final_dest.to_string_lossy(),
                Some(&staged_fp.head_hash),
                if job.output_mode == OutputMode::ReplaceOriginal {
                    "awaiting_exact_path_review"
                } else {
                    "pending"
                },
            )
            .is_err()
        {
            remove_file_if_exists_logged(&partial_path);
            remove_dir_if_exists_logged(&staging_dir);
            self.release_preflight_claim(job);
            return false;
        }

        // Publishing a non-destructive reused output is useful, but must
        // not kick off per-file automatic Trash for that separate original.
        if job.output_mode != OutputMode::ReplaceOriginal
            && job.cleanup_policy == CleanupPolicy::TrashAfterEachFile
        {
            job.cleanup_policy = CleanupPolicy::ReviewAfterCompletion;
        }
        job.current_attempt_id = Some(attempt_id);
        job.status = JobStatus::Publishing;
        job.encode_elapsed_secs = Some(0.0);
        job.updated_at = Utc::now().timestamp();
        self.upsert_job_logged(job);
        self.emit_snapshot_changed();

        let reuse_summary = format!("Reused encode from {primary_source_name}");

        let _ = self.publish_staged_to_destination(
            queue,
            job,
            &intent_id,
            &staging_dir,
            &partial_path,
            &staged_fp,
            &mut final_dest,
            output_bytes,
            full_decode_verified,
            reuse_summary,
            None,
            true,
            ffprobe_path,
            ffmpeg_path,
        );
        true
    }
}

fn is_missing_tool_spawn_error(
    exit_code: Option<i32>,
    error_message: &str,
    diagnostics: &str,
) -> bool {
    if exit_code == Some(127) {
        return true;
    }
    let combined = format!("{error_message}\n{diagnostics}").to_ascii_lowercase();
    (combined.contains("supervisor failed to spawn")
        || combined.contains("failed to spawn ffmpeg"))
        && (combined.contains("no such file or directory")
            || combined.contains("not found")
            || combined.contains("cannot find the path specified")
            || combined.contains("permission denied"))
}

fn jobs_share_encode_settings(a: &JobRecord, b: &JobRecord) -> bool {
    if !a.recipe.matches_settings(&b.recipe) || a.compat_overrides != b.compat_overrides {
        return false;
    }
    if a.min_savings_enabled != b.min_savings_enabled {
        return false;
    }
    if a.min_savings_enabled
        && ((a.min_savings_pct - b.min_savings_pct).abs() > 1e-6
            || (a.min_savings_mb - b.min_savings_mb).abs() > 1e-6)
    {
        return false;
    }
    true
}

fn quick_source_content_may_match(a: &JobRecord, b: &JobRecord) -> bool {
    if a.input_bytes == 0 || a.input_bytes != b.input_bytes {
        return false;
    }
    let (Some(afp), Some(bfp)) = (a.source_fingerprint.as_ref(), b.source_fingerprint.as_ref()) else {
        return false;
    };
    if afp.head_hash.is_empty() || afp.head_hash != bfp.head_hash
        || a.source_path == b.source_path
        || afp.volume_id.is_empty() || bfp.volume_id.is_empty()
        || afp.file_id.is_empty() || bfp.file_id.is_empty()
        || (afp.volume_id == bfp.volume_id && afp.file_id == bfp.file_id)
    {
        return false;
    }
    if let (Some(sa), Some(sb)) = (afp.sampled_blake3.as_deref(), bfp.sampled_blake3.as_deref()) {
        if sa != sb {
            return false;
        }
    }
    if let (Some(fa), Some(fb)) = (afp.full_blake3.as_deref(), bfp.full_blake3.as_deref()) {
        if fa != fb {
            return false;
        }
    }
    true
}

fn ensure_source_full_blake3(fp: Option<&mut SourceFingerprint>, path: &Path) -> Option<String> {
    if let Some(existing) = fp.as_ref().and_then(|f| f.full_blake3.clone()) {
        return Some(existing);
    }
    let computed = capture_full_blake3_for_path(path, None, None).ok()?;
    if let Some(f) = fp {
        f.full_blake3 = Some(computed.clone());
    }
    Some(computed)
}

#[cfg(test)]
mod real_replace;

#[cfg(test)]
mod duplicate_reuse_tests {
    use super::*;
    use crate::db::Database;

    fn make_ready_plan() -> TrackPlan {
        TrackPlan {
            tracks: Vec::new(),
            issues: Vec::new(),
            is_ready: true,
            has_omitted_tracks: false,
            has_approved_conversions: false,
            argv: Vec::new(),
            printable_command: String::new(),
            target_pix_fmt: None,
            target_dimensions: None,
            preserve_rotation: true,
            muxer: "matroska".to_string(),
        }
    }

    fn make_job(
        queue_id: &str,
        id: &str,
        position: i64,
        src: &Path,
        dest: &Path,
        output_mode: OutputMode,
        status: JobStatus,
    ) -> JobRecord {
        let fp = capture_file_identity(src).expect("capture fp");
        let now = Utc::now().timestamp();
        JobRecord {
            id: id.to_string(),
            queue_id: queue_id.to_string(),
            batch_id: "batch-1".to_string(),
            position,
            source_path: src.to_string_lossy().to_string(),
            source_rel_path: src
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_string(),
            source_root: src.parent().map(|p| p.to_string_lossy().to_string()),
            source_fingerprint: Some(fp.clone()),
            destination_path: dest.to_string_lossy().to_string(),
            dest_volume_id: Some(fp.volume_id),
            output_mode,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: Some(make_ready_plan()),
            input_bytes: fp.size_bytes,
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
            min_savings_pct: 15.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }
    }

    #[test]
    fn stopped_partial_can_only_be_removed_as_the_original_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let service = crate::AppService::new_for_test(dir.path().to_owned()).unwrap();
        let sched = &service.scheduler;
        let db = &sched.db;
        let queue = db.list_queues().unwrap().remove(0);
        let source = dir.path().join("original.mkv");
        let dest = dir.path().join("encoded.mkv");
        std::fs::write(&source, b"original").unwrap();
        let mut job = make_job(
            &queue.id, "stopped", 0, &source, &dest, OutputMode::TemplateFolder, JobStatus::Encoding,
        );
        let folder = dir.path().join(".ffq-staging").join("attempt");
        let stage = folder.join("partial.ffq-part");
        let path = stage.to_string_lossy();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&stage, [31; 8192]).unwrap();
        job.current_attempt_id = Some("attempt".into());
        db.upsert_job(&job).unwrap();
        db.record_attempt_start("attempt", &job.id, &queue.id, &folder.to_string_lossy(), &path).unwrap();
        sched.remember_stopped_partial(&job, &stage, 8192).unwrap();
        db.record_attempt_finish("attempt", None, "canceled").unwrap();
        job.status = JobStatus::Canceled;
        job.status_reason = Some("Stopped".into());
        db.upsert_job(&job).unwrap();
        sched.reconcile_on_launch().unwrap();
        let ids = std::slice::from_ref(&job.id);
        for record in [
            db.get_job(&job.id).unwrap().unwrap(),
            db.list_jobs_for_queue(&queue.id).unwrap().remove(0),
            db.list_jobs_for_queue_page(&queue.id, "name", false, None, 0, 10).unwrap().0.remove(0),
            db.list_queued_jobs_for_queue(&queue.id).unwrap().remove(0),
            db.list_queued_jobs_for_queue_bounded(&queue.id, 1).unwrap().remove(0),
            db.list_jobs_by_ids(ids).unwrap().remove(0),
            db.find_job_by_media_path(&path, None).unwrap().unwrap(),
        ] {
            assert_eq!(record.status, JobStatus::Canceled);
            assert_eq!(record.staged_path.as_deref(), Some(path.as_ref()));
            assert_eq!(record.staged_bytes, Some(8192));
        }
        assert!(db.is_authorized_job_media_path(&path, true).unwrap());
        assert!(!db.is_authorized_job_media_path(&path, false).unwrap());
        for action in ["publish_no_replace", "keep_both", "fault_tolerant_replace", "mark_completed_manual"] {
            assert!(service.resolve_staged_publish(&job.id, action, None, true).is_err(), "{action}");
        }
        assert!(!dest.exists());
        assert!(db.list_pending_publish_intents().unwrap().is_empty());

        let moved = folder.join("saved");
        std::fs::rename(&stage, &moved).unwrap();
        std::fs::write(&stage, [31; 8192]).unwrap();
        assert!(service.delete_job_outputs(ids, false).unwrap()[0].1.is_err());
        assert!(stage.exists());
        std::fs::rename(&stage, folder.join("foreign")).unwrap();
        std::fs::rename(&moved, &stage).unwrap();
        assert!(service.delete_job_outputs(ids, false).unwrap()[0].1.is_ok());
        assert!(!stage.exists());
        assert!(folder.join("foreign").is_file());
        std::fs::write(&stage, b"do not revive this pathname").unwrap();
        assert!(db.get_job(&job.id).unwrap().unwrap().staged_path.is_none());
        assert!(!db.is_authorized_job_media_path(&path, true).unwrap());
        assert!(db.find_job_by_media_path(&path, None).unwrap().is_none());
        assert!(service.delete_job_outputs(ids, false).unwrap()[0].1.is_err());
        assert_eq!(std::fs::read(&stage).unwrap(), b"do not revive this pathname");
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[test]
    fn auto_replace_rechecks_the_exact_source_and_verified_stage() {
        for case in ["missing", "no-identity", "new-source", "new-stage", "changed-stage"] {
            let dir = tempfile::tempdir().unwrap();
            let db = Database::open(dir.path()).unwrap();
            let sched = Scheduler::new(db.clone());
            let queue = db.list_queues().unwrap().remove(0);
            let source = dir.path().join("original.mkv");
            std::fs::write(&source, b"original").unwrap();
            let mut job = make_job(
                &queue.id, case, 0, &source, &source,
                OutputMode::ReplaceOriginal, JobStatus::Publishing,
            );
            job.current_attempt_id = Some("attempt".into());
            let staging_dir = dir.path().join(".ffq-staging").join("attempt");
            std::fs::create_dir_all(&staging_dir).unwrap();
            let stage = staging_dir.join("output.ffq-part");
            std::fs::write(&stage, b"encoded").unwrap();
            let saved = crate::platform::capture_file_identity_with_sampled_blake3(
                &stage, None, None,
            ).unwrap();
            let moved = dir.path().join("moved.mkv");
            match case {
                "missing" => std::fs::rename(&source, &moved).unwrap(),
                "no-identity" => job.source_fingerprint = None,
                "new-source" | "new-stage" => {
                    let path = if case == "new-source" { &source } else { &stage };
                    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
                    std::fs::rename(path, &moved).unwrap();
                    std::fs::copy(&moved, path).unwrap();
                    std::fs::File::options().write(true).open(path).unwrap()
                        .set_times(std::fs::FileTimes::new().set_modified(modified)).unwrap();
                }
                "changed-stage" => std::fs::write(&stage, b"foreign").unwrap(),
                _ => unreachable!(),
            }
            let before_source = capture_file_identity(&source).ok();
            let before_stage = capture_file_identity(&stage).unwrap();
            db.upsert_job(&job).unwrap();
            db.save_publish_intent_with_hash(
                "intent", &job.id, "attempt", &stage.to_string_lossy(),
                &saved.volume_id, &saved.file_id, saved.size_bytes, &job.destination_path,
                Some(&saved.head_hash),
            ).unwrap();
            let mut dest = source.clone();
            let published = sched.publish_staged_to_destination(
                &queue, &mut job, "intent", &staging_dir, &stage, &saved, &mut dest,
                saved.size_bytes, true, "Encoded".into(), None, false, None, None,
            );
            assert!(!published, "{case}");
            assert_eq!(job.status, JobStatus::NeedsAttention, "{case}");
            assert_eq!(capture_file_identity(&source).ok(), before_source, "{case}");
            assert_eq!(capture_file_identity(&stage).unwrap(), before_stage, "{case}");
            assert_eq!(db.get_latest_publish_intent_for_job(&job.id).unwrap().unwrap().state, "failed");
        }
    }

    // Generated by scripts/test-indeo-coverage.py, never the user's media or DB.
    #[cfg(unix)]
    #[test]
    #[ignore = "requires local FFmpeg Indeo5 fixture and libx265"]
    fn indeo5_real_queue_entry() {
        let dir = PathBuf::from(std::env::var_os("MEDIA_SHACK_INDEO_TEST_DIR").unwrap());
        let db = Database::open(&dir.join("db")).unwrap();
        let ffmpeg = dir.join("tools/ffmpeg");
        let ffprobe = dir.join("tools/ffprobe");
        db.set_setting("ffmpeg_path", &ffmpeg.to_string_lossy()).unwrap();
        db.set_setting("ffprobe_path", &ffprobe.to_string_lossy()).unwrap();
        let sched = Scheduler::new(db.clone());
        let mut queue = db.list_queues().unwrap().remove(0);
        queue.destination_root = Some(dir.to_string_lossy().to_string());
        queue.output_config.early_abort_enabled = false;
        queue.is_running = true;
        queue.is_paused = false;
        db.upsert_queue(&queue).unwrap();
        for (i, label) in ["input", "runout", "rewind", "slice"].iter().enumerate() {
            let src = dir.join(format!("{label}.avi"));
            let dest = dir.join(format!("{label}.mkv"));
            let before = capture_file_identity_with_blake3(&src).unwrap();
            let mut job = make_job(&queue.id, label, i as i64, &src, &dest, OutputMode::TemplateFolder, JobStatus::Ready);
            job.recipe.effort = "ultrafast".into();
            job.compat_overrides.allow_pix_fmt_convert = true;
            let probe = probe_file(&ffprobe, &src).unwrap();
            let plan = build_track_plan(&src, &probe, &job.recipe, &job.compat_overrides);
            assert!(plan.is_ready, "{:?}", plan.issues);
            assert!(plan.argv.iter().any(|a| a == "-max_error_rate"));
            job.plan = Some(plan);
            job.probe = Some(probe);
            db.upsert_job(&job).unwrap();
            sched.execute_job(queue.clone(), job);
            let saved = db.get_job(label).unwrap().unwrap();
            let summary = saved.status_reason.clone().unwrap_or_default();
            eprintln!("{label} = {:?}: {} {:?} {:?}", saved.status, summary, saved.error_message, saved.tool_versions);
            assert_eq!(capture_file_identity_with_blake3(&src).unwrap().full_blake3, before.full_blake3);
            assert!(db.list_pending_publish_intents().unwrap().is_empty());
            assert!(!sched.active_cancel_flags.lock().unwrap().contains_key(*label));
            match *label {
                "input" => {
                    assert_eq!(saved.status, JobStatus::Completed);
                    assert!(dest.is_file());
                }
                "runout" => {
                    assert_eq!(saved.status, JobStatus::Failed);
                    assert!(saved.error_message.unwrap().contains("62 of 870"));
                    assert!(!dest.exists());
                }
                "rewind" => {
                    assert_eq!(saved.status, JobStatus::Completed);
                    assert!(dest.is_file() && saved.full_decode_verified);
                    assert!(summary.contains("Indeo5"));
                }
                "slice" => {
                    assert_eq!(saved.status, JobStatus::NeedsAttention);
                    assert!(!dest.exists() && !saved.full_decode_verified);
                    assert!(saved.staged_path.as_deref().is_some_and(|p| Path::new(p).is_file()));
                    assert_eq!(saved.cleanup_policy, CleanupPolicy::KeepOriginals);
                    assert_eq!(saved.error_stage.as_deref(), Some("video_gap_review"));
                    sched.reconcile_on_launch().unwrap();
                    assert!(!dest.exists());
                    for action in ["fault_tolerant_replace", "confirm_delete_original", "mark_completed_manual", "publish_no_replace"] {
                        assert!(crate::queue_ops::execute_single_job_resolution(&sched, label, action, None, false).is_err());
                    }
                    let kept = crate::queue_ops::execute_single_job_resolution(&sched, label, "keep_both", None, false).unwrap();
                    assert!(dest.is_file());
                    assert!(kept.status_reason.as_deref().unwrap().contains("Missing video"));
                    assert!(crate::queue_ops::replace_original_with_completed_output_in_db_with_probe(&db, label, Some(&ffprobe)).is_err());
                    assert!(crate::cleanup::execute_cleanup_for_job(&db, Some(&ffmpeg), label, true).is_err());
                    assert_eq!(capture_file_identity_with_blake3(&src).unwrap().full_blake3, before.full_blake3);
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn fan_out_stages_duplicate_for_exact_path_review_without_reencoding() {
        let dir = std::env::temp_dir().join(format!("ms-dup-fanout-{}", Uuid::new_v4()));
        let dir_a = dir.join("a");
        let dir_b = dir.join("b");
        let dir_c = dir.join("c");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::create_dir_all(&dir_c).unwrap();

        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let queue = db.list_queues().unwrap().remove(0);

        let same_payload = vec![0x42u8; 4096];
        let other_payload = vec![0x99u8; 4096];
        let encoded_payload = b"encoded-hevc-output-bytes".to_vec();

        let src_a = dir_a.join("clip.mkv");
        let src_b = dir_b.join("clip_copy.mkv");
        let src_c = dir_c.join("different.mkv");
        std::fs::write(&src_a, &same_payload).unwrap();
        std::fs::write(&src_b, &same_payload).unwrap();
        std::fs::write(&src_c, &other_payload).unwrap();

        let primary_b3 = capture_full_blake3_for_path(&src_a, None, None).unwrap();
        let mut primary = make_job(
            &queue.id,
            "job-a",
            0,
            &src_a,
            &src_a,
            OutputMode::ReplaceOriginal,
            JobStatus::Completed,
        );
        if let Some(ref mut fp) = primary.source_fingerprint {
            fp.full_blake3 = Some(primary_b3.clone());
        }
        // Simulate primary already replaced on disk with encoded output
        std::fs::write(&src_a, &encoded_payload).unwrap();
        primary.output_bytes = Some(encoded_payload.len() as u64);
        primary.output_fingerprint = capture_file_identity(&src_a).ok();

        let dup_b = make_job(
            &queue.id,
            "job-b",
            1,
            &src_b,
            &src_b,
            OutputMode::ReplaceOriginal,
            JobStatus::Ready,
        );
        let diff_c = make_job(
            &queue.id,
            "job-c",
            2,
            &src_c,
            &src_c,
            OutputMode::ReplaceOriginal,
            JobStatus::Ready,
        );
        assert!(quick_source_content_may_match(&primary, &dup_b));
        assert!(!quick_source_content_may_match(&primary, &diff_c));
        let mut alias = dup_b.clone();
        alias.source_fingerprint = primary.source_fingerprint.clone();
        assert!(!quick_source_content_may_match(&primary, &alias));
        db.upsert_job(&primary).unwrap();
        db.upsert_job(&dup_b).unwrap();
        db.upsert_job(&diff_c).unwrap();

        let fan_out = || {
            sched.fan_out_duplicate_jobs(
                &queue,
                &primary,
                &src_a,
                encoded_payload.len() as u64,
                true,
                &primary_b3,
                None,
                None,
            );
        };
        *sched.update_drain.lock().unwrap() = crate::scheduler::UpdateDrain::Waiting;
        fan_out();
        assert_eq!(db.get_job("job-b").unwrap().unwrap().status, JobStatus::Ready);
        *sched.update_drain.lock().unwrap() = crate::scheduler::UpdateDrain::Idle;
        fan_out();

        let after_b = db.get_job("job-b").unwrap().unwrap();
        assert_eq!(after_b.status, JobStatus::NeedsAttention);
        assert_eq!(after_b.error_stage.as_deref(), Some("exact_copy_review"));
        assert_eq!(
            after_b.status_reason.as_deref(),
            Some("Reused encode from clip.mkv")
        );
        assert_eq!(std::fs::read(&src_b).unwrap(), same_payload);
        assert_eq!(
            std::fs::read(after_b.staged_path.as_ref().unwrap()).unwrap(),
            encoded_payload
        );
        assert_eq!(std::fs::read(&src_a).unwrap(), encoded_payload);

        let after_c = db.get_job("job-c").unwrap().unwrap();
        assert_eq!(after_c.status, JobStatus::Ready);
        assert_eq!(std::fs::read(&src_c).unwrap(), other_payload);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_review_replaces_only_explicit_paths_and_reports_changed_targets() {
        use crate::queue_ops::copy_review::{apply, prepare, CopyChoice, CopyDisposition};
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let sched = Scheduler::new(db.clone());
        let queue = db.list_queues().unwrap().remove(0);
        let original = b"original match";
        let encoded = b"new encode";
        let a = dir.path().join("a.mkv");
        let b = dir.path().join("b.mkv");
        let c = dir.path().join("c.mkv");
        let published = dir.path().join("encoded.mkv");
        for path in [&a, &b, &c] { std::fs::write(path, original).unwrap(); }
        std::fs::write(&published, encoded).unwrap();
        let mut primary = make_job(&queue.id, "a", 0, &a, &published, OutputMode::TemplateFolder, JobStatus::Completed);
        primary.output_bytes = Some(encoded.len() as u64);
        primary.output_fingerprint = capture_file_identity(&published).ok();
        let mut owner = make_job(&queue.id, "b", 1, &b, &b, OutputMode::ReplaceOriginal, JobStatus::Probing);
        let untouched = make_job(&queue.id, "c", 2, &c, &c, OutputMode::ReplaceOriginal, JobStatus::Listed);
        for job in [&primary, &owner, &untouched] { db.upsert_job(job).unwrap(); }
        assert!(sched.try_reuse_completed_duplicate_encode(&queue, &mut owner, None, None));

        let (view, saved) = prepare(&sched, "b").unwrap().unwrap();
        assert_eq!(view.rows.len(), 3);
        assert!(view.rows.iter().all(|row| row.replace_blocked.is_none()));
        std::fs::rename(&a, dir.path().join("renamed-a.mkv")).unwrap();
        std::fs::write(&a, original).unwrap();
        let results = apply(&sched, saved, &view.token, vec![
            CopyChoice { path: a.to_string_lossy().into_owned(), disposition: CopyDisposition::Replace },
            CopyChoice { path: c.to_string_lossy().into_owned(), disposition: CopyDisposition::Replace },
        ]).unwrap();
        assert!(results[0].error.as_deref().unwrap().contains("changed"));
        let backup = results[1].backup_path.as_deref().unwrap();
        assert_eq!(std::fs::read(backup).unwrap(), original);
        assert_eq!(std::fs::read(&a).unwrap(), original);
        assert_eq!(std::fs::read(&b).unwrap(), original);
        assert_eq!(std::fs::read(&c).unwrap(), encoded);
        let owner = db.get_job("b").unwrap().unwrap();
        assert_eq!(std::fs::read(owner.staged_path.unwrap()).unwrap(), encoded);
    }

    #[test]
    fn copy_review_replaces_two_exact_paths_from_one_encode() {
        use crate::queue_ops::copy_review::{apply, prepare, CopyChoice, CopyDisposition};
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let sched = Scheduler::new(db.clone());
        let queue = db.list_queues().unwrap().remove(0);
        let original = b"original match";
        let encoded = b"new encode";
        let a = dir.path().join("a.mp4");
        let b = dir.path().join("b.mkv");
        let c = dir.path().join("c.mkv");
        let published = dir.path().join("encoded.mkv");
        for path in [&a, &b, &c] { std::fs::write(path, original).unwrap(); }
        std::fs::write(&published, encoded).unwrap();
        let mut primary = make_job(&queue.id, "a", 0, &a, &published, OutputMode::TemplateFolder, JobStatus::Completed);
        primary.output_bytes = Some(encoded.len() as u64);
        primary.output_fingerprint = capture_file_identity(&published).ok();
        let mut owner = make_job(&queue.id, "b", 1, &b, &b, OutputMode::ReplaceOriginal, JobStatus::Probing);
        let untouched = make_job(&queue.id, "c", 2, &c, &c, OutputMode::ReplaceOriginal, JobStatus::Listed);
        for job in [&primary, &owner, &untouched] { db.upsert_job(job).unwrap(); }
        let (completed_view, _) = prepare(&sched, "a").unwrap().unwrap();
        assert_eq!(completed_view.rows.len(), 3, "completed Replace starts with the same list");
        assert_eq!(std::fs::read(&a).unwrap(), original);
        assert_eq!(std::fs::read(&published).unwrap(), encoded);
        assert!(sched.try_reuse_completed_duplicate_encode(&queue, &mut owner, None, None));

        let (view, saved) = prepare(&sched, "b").unwrap().unwrap();
        assert_eq!(view.rows.len(), 3);
        assert!(view.rows.iter().all(|row| row.replace_blocked.is_none()));
        let results = apply(&sched, saved, &view.token, vec![
            CopyChoice { path: a.to_string_lossy().into_owned(), disposition: CopyDisposition::Replace },
            CopyChoice { path: c.to_string_lossy().into_owned(), disposition: CopyDisposition::Replace },
        ]).unwrap();
        assert!(results.iter().all(|r| r.error.is_none()), "{results:?}");
        assert_eq!(std::fs::read(results[0].backup_path.as_deref().unwrap()).unwrap(), original);
        assert_eq!(std::fs::read(results[1].backup_path.as_deref().unwrap()).unwrap(), original);
        assert!(!a.exists(), "old extension retired after its backup was secured");
        assert_eq!(std::fs::read(a.with_extension("mkv")).unwrap(), encoded);
        assert_eq!(std::fs::read(&b).unwrap(), original);
        assert_eq!(std::fs::read(&c).unwrap(), encoded);
        let owner = db.get_job("b").unwrap().unwrap();
        assert_eq!(std::fs::read(owner.staged_path.unwrap()).unwrap(), encoded);
    }

    #[test]
    fn fan_out_preserves_protected_duplicate_without_overwriting() {
        let dir = std::env::temp_dir().join(format!("ms-dup-protect-{}", Uuid::new_v4()));
        let dir_a = dir.join("a");
        let dir_b = dir.join("b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let queue = db.list_queues().unwrap().remove(0);

        let same_payload = vec![0x55u8; 4096];
        let encoded_payload = b"encoded-protected-check".to_vec();

        let src_a = dir_a.join("clip.mkv");
        let src_b = dir_b.join("protected_copy.mkv");
        std::fs::write(&src_a, &same_payload).unwrap();
        std::fs::write(&src_b, &same_payload).unwrap();

        let primary_b3 = capture_full_blake3_for_path(&src_a, None, None).unwrap();
        let mut primary = make_job(
            &queue.id,
            "job-a",
            0,
            &src_a,
            &src_a,
            OutputMode::ReplaceOriginal,
            JobStatus::Completed,
        );
        if let Some(ref mut fp) = primary.source_fingerprint {
            fp.full_blake3 = Some(primary_b3.clone());
        }
        std::fs::write(&src_a, &encoded_payload).unwrap();

        let dup_b = make_job(
            &queue.id,
            "job-b",
            1,
            &src_b,
            &src_b,
            OutputMode::ReplaceOriginal,
            JobStatus::Ready,
        );
        db.upsert_job(&primary).unwrap();
        db.upsert_job(&dup_b).unwrap();

        crate::cleanup::sync_protection_entry(&db, &src_b, true, None).unwrap();

        sched.fan_out_duplicate_jobs(
            &queue,
            &primary,
            &src_a,
            encoded_payload.len() as u64,
            true,
            &primary_b3,
            None,
            None,
        );

        let after_b = db.get_job("job-b").unwrap().unwrap();
        assert_eq!(after_b.status, JobStatus::NeedsAttention);
        assert_eq!(std::fs::read(&src_b).unwrap(), same_payload);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn try_reuse_completed_duplicate_encode_publishes_template_folder_copy() {
        let dir = std::env::temp_dir().join(format!("ms-dup-reuse-tpl-{}", Uuid::new_v4()));
        let src_dir = dir.join("src");
        let out_dir = dir.join("out");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&out_dir).unwrap();

        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let mut queue = db.list_queues().unwrap().remove(0);
        queue.destination_root = Some(out_dir.to_string_lossy().to_string());
        db.upsert_queue(&queue).unwrap();

        let same_payload = vec![0x77u8; 4096];
        let encoded_payload = b"encoded-template-output".to_vec();

        let src_a = src_dir.join("one.mp4");
        let src_b = src_dir.join("two.mp4");
        let dst_a = out_dir.join("one.hevc.mkv");
        let dst_b = out_dir.join("two.hevc.mkv");
        std::fs::write(&src_a, &same_payload).unwrap();
        std::fs::write(&src_b, &same_payload).unwrap();
        std::fs::write(&dst_a, &encoded_payload).unwrap();

        let mut primary = make_job(
            &queue.id,
            "job-1",
            0,
            &src_a,
            &dst_a,
            OutputMode::TemplateFolder,
            JobStatus::Completed,
        );
        primary.output_bytes = Some(encoded_payload.len() as u64);
        primary.output_fingerprint = capture_file_identity(&dst_a).ok();
        primary.full_decode_verified = true;

        let mut late_dup = make_job(
            &queue.id,
            "job-2",
            1,
            &src_b,
            &dst_b,
            OutputMode::TemplateFolder,
            JobStatus::Probing,
        );
        late_dup.cleanup_policy = CleanupPolicy::TrashAfterEachFile;
        db.upsert_job(&primary).unwrap();
        db.upsert_job(&late_dup).unwrap();

        assert!(sched.try_reuse_completed_duplicate_encode(&queue, &mut late_dup, None, None));
        let after = db.get_job("job-2").unwrap().unwrap();
        assert_eq!(after.status, JobStatus::Completed);
        assert_eq!(after.cleanup_policy, CleanupPolicy::ReviewAfterCompletion);
        assert_eq!(after.cleanup_outcome, CleanupOutcome::Pending);
        assert_eq!(std::fs::read(&src_b).unwrap(), same_payload);
        assert_eq!(
            after.status_reason.as_deref(),
            Some("Reused encode from one.mp4")
        );
        assert_eq!(std::fs::read(&dst_b).unwrap(), encoded_payload);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn try_reuse_completed_duplicate_encode_stages_late_replace_for_exact_path_review() {
        let dir = std::env::temp_dir().join(format!("ms-dup-reuse-replace-{}", Uuid::new_v4()));
        let src_dir = dir.join("src");
        let out_dir = dir.join("out");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&out_dir).unwrap();

        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let mut queue = db.list_queues().unwrap().remove(0);
        queue.destination_root = Some(out_dir.to_string_lossy().to_string());
        db.upsert_queue(&queue).unwrap();

        let same_payload = vec![0x77u8; 4096];
        let encoded_payload = b"encoded-template-output".to_vec();

        let src_a = src_dir.join("one.mp4");
        let src_b = src_dir.join("two.mp4");
        let dst_a = out_dir.join("one.hevc.mkv");
        let dst_b = src_b.clone();
        std::fs::write(&src_a, &same_payload).unwrap();
        std::fs::write(&src_b, &same_payload).unwrap();
        std::fs::write(&dst_a, &encoded_payload).unwrap();

        let mut primary = make_job(
            &queue.id,
            "job-1",
            0,
            &src_a,
            &dst_a,
            OutputMode::TemplateFolder,
            JobStatus::Completed,
        );
        primary.output_bytes = Some(encoded_payload.len() as u64);
        primary.output_fingerprint = capture_file_identity(&dst_a).ok();
        primary.full_decode_verified = true;

        let mut late_dup = make_job(
            &queue.id,
            "job-2",
            1,
            &src_b,
            &dst_b,
            OutputMode::ReplaceOriginal,
            JobStatus::Probing,
        );
        db.upsert_job(&primary).unwrap();
        db.upsert_job(&late_dup).unwrap();

        assert!(sched.try_reuse_completed_duplicate_encode(&queue, &mut late_dup, None, None));
        let after = db.get_job("job-2").unwrap().unwrap();
        assert_eq!(after.status, JobStatus::NeedsAttention);
        assert_eq!(after.error_stage.as_deref(), Some("exact_copy_review"));
        assert_eq!(
            after.status_reason.as_deref(),
            Some("Reused encode from one.mp4")
        );
        assert_eq!(std::fs::read(&dst_b).unwrap(), same_payload);
        assert_eq!(std::fs::read(&src_a).unwrap(), same_payload);
        assert_eq!(
            std::fs::read(after.staged_path.as_ref().unwrap()).unwrap(),
            encoded_payload
        );

        let intent = db.get_latest_publish_intent_for_job("job-2").unwrap().unwrap();
        assert_eq!(intent.state, "awaiting_exact_path_review");
        // Persisted intent, but the worker did not finish saving its UI state.
        late_dup.status = JobStatus::Publishing;
        late_dup.staged_path = None;
        late_dup.staged_bytes = None;
        db.upsert_job(&late_dup).unwrap();
        sched.reconcile_on_launch().unwrap();
        let recovered = db.get_job("job-2").unwrap().unwrap();
        assert_eq!(recovered.status, JobStatus::NeedsAttention);
        assert_eq!(recovered.staged_path.as_deref(), Some(intent.staged_path.as_str()));
        assert_eq!(std::fs::read(&dst_b).unwrap(), same_payload);
        assert_eq!(std::fs::read(&intent.staged_path).unwrap(), encoded_payload);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod queue_blocking_tests {
    use super::*;
    use crate::db::Database;

    fn make_ready_plan() -> TrackPlan {
        TrackPlan {
            tracks: Vec::new(),
            issues: Vec::new(),
            is_ready: true,
            has_omitted_tracks: false,
            has_approved_conversions: false,
            argv: Vec::new(),
            printable_command: String::new(),
            target_pix_fmt: None,
            target_dimensions: None,
            preserve_rotation: true,
            muxer: "matroska".to_string(),
        }
    }

    fn make_job(
        queue_id: &str,
        id: &str,
        position: i64,
        src: &Path,
        dest: &Path,
        dest_volume_id: Option<String>,
        status: JobStatus,
    ) -> JobRecord {
        let now = Utc::now().timestamp();
        JobRecord {
            id: id.to_string(),
            queue_id: queue_id.to_string(),
            batch_id: "batch-1".to_string(),
            position,
            source_path: src.to_string_lossy().to_string(),
            source_rel_path: src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "file.mp4".to_string()),
            source_root: src.parent().map(|p| p.to_string_lossy().to_string()),
            source_fingerprint: None,
            destination_path: dest.to_string_lossy().to_string(),
            dest_volume_id,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: Some(make_ready_plan()),
            input_bytes: 1024,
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
            min_savings_pct: 15.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }
    }

    #[test]
    fn detects_missing_tool_spawn_failures() {
        assert!(is_missing_tool_spawn_error(
            Some(127),
            "FFmpeg exited with 127",
            ""
        ));
        assert!(is_missing_tool_spawn_error(
            Some(1),
            "Supervisor failed to spawn /Applications/Media Shack.app/Contents/MacOS/ffmpeg: No such file or directory (os error 2)",
            ""
        ));
        assert!(is_missing_tool_spawn_error(
            None,
            "encode failed",
            "Failed to spawn FFmpeg supervisor: not found"
        ));
        assert!(!is_missing_tool_spawn_error(
            Some(1),
            "Invalid data found when processing input",
            "moov atom not found"
        ));
    }

    #[test]
    fn pick_next_job_does_not_let_blocked_volumes_inhibit_healthy_path() {
        let dir = std::env::temp_dir().join(format!("ms-skip-blocked-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let mut q = db.list_queues().unwrap().remove(0);
        q.is_running = true;
        q.is_paused = false;
        db.upsert_queue(&q).unwrap();

        let src_ok = dir.join("ok.mp4");
        let dst_ok = dir.join("ok.mkv");
        std::fs::write(&src_ok, b"valid").unwrap();

        let j_stale_vid = make_job(
            &q.id,
            "j-stale-vid",
            0,
            &src_ok,
            &dst_ok,
            Some("dev:stale-blocked-999".to_string()),
            JobStatus::Ready,
        );
        db.upsert_job(&j_stale_vid).unwrap();

        sched.blocked_volumes.lock().unwrap().insert(
            "dev:stale-blocked-999".to_string(),
            "Destination drive disconnected".to_string(),
        );

        if let Ok(mut ts) = sched.tool_status.lock() {
            ts.discovered = true;
            ts.capabilities = Some(ToolCapabilities {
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
        let (_, picked) = sched
            .pick_next_job(&mut rr)
            .expect("cached blocked_volumes must not inhibit healthy path");
        assert_eq!(picked.id, "j-stale-vid");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unavailable_destination_marks_job_needs_attention_and_does_not_block_healthy_job() {
        let dir = std::env::temp_dir().join(format!("ms-unavail-dest-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let mut q = db.list_queues().unwrap().remove(0);
        q.is_running = true;
        q.is_paused = false;
        db.upsert_queue(&q).unwrap();

        let src_ok = dir.join("clip.mp4");
        std::fs::write(&src_ok, b"valid-media-bytes").unwrap();
        let offline_dest = PathBuf::from("/Volumes/MediaShackOfflineTest999/out.mkv");
        let healthy_dest = dir.join("healthy.mkv");

        db.upsert_job(&make_job(
            &q.id,
            "j-offline",
            0,
            &src_ok,
            &offline_dest,
            None,
            JobStatus::Ready,
        ))
        .unwrap();
        db.upsert_job(&make_job(
            &q.id,
            "j-healthy",
            1,
            &src_ok,
            &healthy_dest,
            None,
            JobStatus::Ready,
        ))
        .unwrap();

        if let Ok(mut ts) = sched.tool_status.lock() {
            ts.discovered = true;
            ts.capabilities = Some(ToolCapabilities {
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
        let (picked_q, picked_first) = sched.pick_next_job(&mut rr).expect("pick first");
        assert_eq!(picked_first.id, "j-offline");
        sched.execute_job(picked_q, picked_first);

        let after_offline = db.get_job("j-offline").unwrap().unwrap();
        assert_eq!(after_offline.status, JobStatus::NeedsAttention);
        assert_eq!(after_offline.error_stage.as_deref(), Some("preflight"));
        let msg = after_offline.error_message.unwrap_or_default();
        assert!(msg.contains("MediaShackOfflineTest999/out.mkv"), "got: {msg}");

        let (_, picked_second) = sched
            .pick_next_job(&mut rr)
            .expect("healthy next job must not starve");
        assert_eq!(picked_second.id, "j-healthy");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recheck_volumes_clears_drive_unavailable_and_publication_errors() {
        let dir = std::env::temp_dir().join(format!("ms-recheck-extra-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let q = db.list_queues().unwrap().remove(0);

        let dest_path = dir.join("out.mkv");
        let live_vid = disk_space_for_path(&dir).unwrap().volume_id;

        for (id, msg) in [
            (
                "j-unavail",
                "Destination drive unavailable: statfs failed",
            ),
            (
                "j-pub-chg",
                "Destination drive changed before publication (offline); staged output preserved for review.",
            ),
        ] {
            let mut job = make_job(
                &q.id,
                id,
                0,
                &dir.join("src.mp4"),
                &dest_path,
                Some("dev:stale-123".to_string()),
                JobStatus::NeedsAttention,
            );
            job.error_stage = Some("preflight".to_string());
            job.error_message = Some(msg.to_string());
            db.upsert_job(&job).unwrap();
        }
        let mut active_job = make_job(
            &q.id,
            "j-running",
            1,
            &dir.join("src.mp4"),
            &dest_path,
            Some("dev:stale-123".to_string()),
            JobStatus::Encoding,
        );
        active_job.updated_at = 42;
        db.upsert_job(&active_job).unwrap();

        sched.recheck_volumes_and_resume();

        for id in ["j-unavail", "j-pub-chg"] {
            let updated = db.get_job(id).unwrap().unwrap();
            assert_eq!(updated.dest_volume_id.as_deref(), Some(live_vid.as_str()));
            assert_eq!(updated.status, JobStatus::Ready);
            assert!(updated.error_message.is_none());
            assert!(updated.error_stage.is_none());
        }
        let still_running = db.get_job("j-running").unwrap().unwrap();
        assert_eq!(still_running.status, JobStatus::Encoding);
        assert_eq!(still_running.dest_volume_id.as_deref(), Some("dev:stale-123"));
        assert_eq!(still_running.updated_at, 42);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pick_next_job_self_heals_stale_tool_capabilities_before_dispatch() {
        let dir = std::env::temp_dir().join(format!("ms-pick-heal-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let mut q = db.list_queues().unwrap().remove(0);
        q.is_running = true;
        q.is_paused = false;
        db.upsert_queue(&q).unwrap();

        let src = dir.join("clip.mp4");
        let dst = dir.join("out.mkv");
        std::fs::write(&src, b"valid").unwrap();
        db.upsert_job(&make_job(&q.id, "j-heal", 0, &src, &dst, None, JobStatus::Ready))
            .unwrap();

        if let Ok(mut ts) = sched.tool_status.lock() {
            ts.discovered = true;
            ts.capabilities = Some(ToolCapabilities {
                ffmpeg_path: dir
                    .join("Old Media Shack.app/Contents/MacOS/ffmpeg")
                    .to_string_lossy()
                    .to_string(),
                ffprobe_path: dir
                    .join("Old Media Shack.app/Contents/MacOS/ffprobe")
                    .to_string_lossy()
                    .to_string(),
                ffmpeg_version: "old".to_string(),
                ffprobe_version: "old".to_string(),
                has_libx265: true,
                has_libsvtav1: true,
                has_aac: true,
                has_matroska: true,
                has_mp4: true,
                has_mov_text: true,
                available_codecs: vec![VideoCodec::Hevc, VideoCodec::Av1],
                smoke_tests: vec![],
                checked_at: 0,
                identity_key: "stale-app-bundle".to_string(),
            });
        }

        let mut rr = 0;
        let _ = sched.pick_next_job(&mut rr);

        let ts = sched.tool_status.lock().unwrap();
        if let Some(ref caps) = ts.capabilities {
            assert_ne!(caps.identity_key, "stale-app-bundle");
            assert!(tool_capabilities_paths_valid(caps));
        } else {
            assert!(!ts.discovered);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
