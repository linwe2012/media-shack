use super::{
    format_bytes_short, format_canceled_stats_summary, source_fingerprint_matches,
    PendingSampleRequest, Scheduler,
};
use crate::cleanup::execute_cleanup_for_job;
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, build_track_plan, probe_file, resolve_destination_path_with_config,
};
use crate::platform::{
    capture_file_identity, capture_file_identity_with_blake3, destination_capabilities,
    disk_space_for_path, fault_tolerant_replace_file, publish_staged_file,
    validate_destination_volume_mount, PowerAssertion, PublishOutcome,
};
use crate::runner::{
    run_ffmpeg_attempt_with_pid, EarlyAbortPolicy, EncodeRunOutcome, PreviewPacketBuffer,
    RunEncodeParams,
};
use crate::verify::verify_staged_output;
use chrono::Utc;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use uuid::Uuid;

impl Scheduler {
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

    pub(super) fn pick_next_job(&self, rr_cursor: &mut usize) -> Option<(QueueTab, JobRecord)> {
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
                match validate_destination_volume_mount(&dest_path, &vol_stats) {
                    Ok(()) => {
                        // Drive was legitimately remounted (macOS assigns a new st_dev on reconnect).
                        if let Ok(mut bv) = self.blocked_volumes.lock() {
                            bv.remove(expected_vid);
                        }
                        job.dest_volume_id = Some(vol_stats.volume_id.clone());
                        let _ = self.db.upsert_job(&job);
                    }
                    Err(mount_err) => {
                        let reason = format!(
                            "Destination drive disconnected ({mount_err}). Refusing to write to fallback local mount."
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
                }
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
                match validate_destination_volume_mount(&final_dest, &vs) {
                    Ok(()) => {
                        if let Ok(mut bv) = self.blocked_volumes.lock() {
                            bv.remove(dest_volume_id);
                        }
                        job.dest_volume_id = Some(vs.volume_id.clone());
                    }
                    Err(mount_err) => {
                        let reason = format!(
                            "Destination drive changed before publication ({mount_err}); staged output preserved for review."
                        );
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
        if replaced_original {
            if let Some(mut new_probe) = ffprobe_path.and_then(|fp| probe_file(fp, final_dest).ok())
            {
                if new_probe.format.duration_secs.is_none() {
                    new_probe.format.duration_secs =
                        job.probe.as_ref().and_then(|p| p.format.duration_secs);
                }
                job.probe = Some(new_probe);
            }
        }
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
                        match validate_destination_volume_mount(Path::new(&job.destination_path), &vs) {
                            Ok(()) => {
                                if let Ok(mut bv) = self.blocked_volumes.lock() {
                                    bv.remove(expected_vid);
                                }
                                job.dest_volume_id = Some(vs.volume_id);
                            }
                            Err(mount_err) => {
                                let msg = format!(
                                    "Destination volume is disconnected ({mount_err}). Reconnect drive or choose a new destination."
                                );
                                job.error_stage = Some("preflight".to_string());
                                job.error_message = Some(msg.clone());
                                job.updated_at = Utc::now().timestamp();
                                let _ = self.db.upsert_job(&job);
                                self.emit_snapshot_changed();
                                return Err(msg);
                            }
                        }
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
                if let Ok(jobs) = self.db.list_jobs_for_queue(&q.id) {
                    for mut job in jobs {
                        if matches!(job.status, JobStatus::Completed | JobStatus::Canceled) {
                            continue;
                        }
                        if job.destination_path.is_empty() {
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
                        let mut changed = false;
                        if job.dest_volume_id.as_deref() != Some(vs.volume_id.as_str()) {
                            job.dest_volume_id = Some(vs.volume_id.clone());
                            changed = true;
                        }
                        let is_stale_vol_err = job
                            .error_message
                            .as_deref()
                            .map(|m| {
                                let lower = m.to_ascii_lowercase();
                                lower.contains("disconnected or remounted")
                                    || lower.contains("destination drive disconnected")
                                    || lower.contains("destination volume is disconnected")
                                    || lower.contains("destination volume unavailable")
                            })
                            .unwrap_or(false);
                        if is_stale_vol_err
                            && matches!(job.status, JobStatus::Failed | JobStatus::NeedsAttention)
                        {
                            job.error_stage = None;
                            job.error_message = None;
                            if job.plan.as_ref().map(|p| p.is_ready).unwrap_or(false) {
                                job.status = JobStatus::Ready;
                            }
                            changed = true;
                        }
                        if changed {
                            job.updated_at = Utc::now().timestamp();
                            let _ = self.db.upsert_job(&job);
                        }
                    }
                }
            }
        }
        self.wake_scheduler();
        self.emit_snapshot_changed();
    }

}
