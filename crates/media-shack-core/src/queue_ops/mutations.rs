#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use super::enqueue::{
    keep_pending_variants_for_comparison, plan_aliased_template_destinations, refresh_cloned_source_metadata,
    repair_aliased_template_destinations, resolve_requeue_source_for_job,
    safe_queue_for_only_good_copy, validate_preflight_before_run,
};
use super::{
    apply_config_and_recipe_to_job, clear_stale_job_attempt_state, ffprobe_from_scheduler,
    PendingJobPatch, StartQueueResponse,
};
use crate::cleanup::record_batch_cleanup_consent;
use crate::db::Database;
use crate::models::*;
use crate::planner::{
    build_track_plan, derive_destination_root_from_job, probe_file,
    resolve_destination_path_with_config,
};
use crate::platform::disk_space_for_path;
use crate::scheduler::Scheduler;
use chrono::Utc;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub fn start_queue_in_scheduler(
    sched: &Scheduler,
    queue_id: &str,
    reviewed_batch: Option<&str>,
    selected_job_ids: Option<Vec<String>>,
) -> Result<StartQueueResponse, String> {
    let _guard = sched.cleanup_lock.lock();
    let q = sched
        .db
        .get_queue(queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    let mut jobs = if selected_job_ids.is_some() {
        sched.db.list_jobs_for_queue(queue_id)?
    } else {
        sched.db.list_enqueue_context(queue_id)?
    };
    let mut pending_writes = HashSet::new();

    let ffprobe_opt = ffprobe_from_scheduler(sched);
    let mut reserved = sched.db.list_all_destination_paths()?;
    if let Some(sel_ids) = selected_job_ids {
        let sel_set: HashSet<String> = sel_ids.into_iter().collect();
        let mut next_pos = sched.db.next_job_position(queue_id)?;
        for j in &mut jobs {
            if sel_set.contains(&j.id)
                && matches!(
                    j.status,
                    JobStatus::Listed
                        | JobStatus::Canceled
                        | JobStatus::Failed
                        | JobStatus::Interrupted
                )
            {
                if let Err(e) = apply_config_and_recipe_to_job(
                    &q,
                    &q.recipe,
                    j,
                    &mut reserved,
                    ffprobe_opt.as_ref(),
                    true,
                    false,
                ) {
                    eprintln!("[queue_ops] failed to apply config/recipe to job {}: {e}", j.id);
                }
                if j.plan.as_ref().map(|p| p.is_ready).unwrap_or(false) {
                    j.status = JobStatus::Ready;
                    j.status_reason = None;
                    j.error_stage = None;
                    j.error_message = None;
                    j.position = next_pos;
                    next_pos += 1;
                    j.updated_at = Utc::now().timestamp();
                    pending_writes.insert(j.id.clone());
                }
            }
        }
        let selected_ready: Vec<JobRecord> = jobs
            .iter()
            .filter(|j| {
                sel_set.contains(&j.id) && matches!(j.status, JobStatus::Ready | JobStatus::Queued)
            })
            .cloned()
            .collect();
        if selected_ready.is_empty() {
            return Err("No checked ready files selected to encode.".to_string());
        }
    }

    pending_writes.extend(plan_aliased_template_destinations(&sched.db, &q, &mut jobs)?);
    pending_writes.extend(keep_pending_variants_for_comparison(&q, &mut jobs, &mut reserved));

    let ready_jobs: Vec<&JobRecord> = jobs.iter()
        .filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued))
        .collect();
    validate_preflight_before_run(&q, &ready_jobs)?;

    let unconsented: Vec<_> = ready_jobs.into_iter()
        .filter(|j| q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && j.consent_id.is_none())
        .collect();
    if let Some(token) = super::cleanup_review_token(
        "resume", &q, unconsented.iter().map(|j| (j.id.as_str(), *j)), reviewed_batch,
    )? {
        let total_bytes = unconsented.iter().map(|j| j.input_bytes).sum();
        return Ok(StartQueueResponse {
            started: false,
            requires_cleanup_consent: true,
            consent_batch_id: Some(token),
            consent_jobs: unconsented.into_iter().cloned().collect(),
            consent_total_bytes: total_bytes,
            destination_root: q.destination_root.clone(),
            accepted_input_ids: Vec::new(),
            skipped_input_ids: Vec::new(),
            skipped_errors: Vec::new(),
        });
    }
    for job in jobs.iter().filter(|job| pending_writes.contains(&job.id)) {
        sched.db.upsert_job(job)?;
    }
    if !unconsented.is_empty() {
        let batch_id = Uuid::new_v4().to_string();
        crate::cleanup::record_reviewed_cleanup_consent(&sched.db, queue_id, &batch_id, &unconsented)?;
    }

    sched.db.mark_queue_started(&q.id)?;
    sched.wake_scheduler();
    sched.emit_snapshot_changed();

    Ok(StartQueueResponse {
        started: true,
        requires_cleanup_consent: false,
        consent_batch_id: None,
        consent_jobs: Vec::new(),
        consent_total_bytes: 0,
        destination_root: q.destination_root,
        accepted_input_ids: Vec::new(),
        skipped_input_ids: Vec::new(),
        skipped_errors: Vec::new(),
    })
}

pub fn check_close_status_in_scheduler(sched: &Scheduler) -> Result<bool, String> {
    let has_active = sched.has_active_encode();
    let any_running = sched
        .db
        .list_queues()?
        .iter()
        .any(|q| q.is_running && !q.is_paused);
    Ok(has_active || any_running)
}

pub fn suspended_job_count_in_scheduler(sched: &Scheduler) -> usize {
    sched.suspended_job_count()
}

pub fn suspend_job_in_scheduler(sched: &Scheduler, job_id: &str) -> Result<bool, String> {
    Ok(sched.suspend_active_job(job_id))
}

pub fn resume_job_in_scheduler(sched: &Scheduler, job_id: &str) -> Result<bool, String> {
    Ok(sched.resume_active_job(job_id))
}

pub fn stop_all_queues_for_quit(sched: &Scheduler) -> Result<(), String> {
    sched.cancel_active_job(None);
    for mut q in sched.db.list_queues()? {
        if q.is_running {
            q.is_running = false;
            q.is_paused = true;
            q.waiting_reason = Some("Stopped on quit".to_string());
            if let Err(e) = sched.db.upsert_queue(&q) {
                eprintln!("[queue_ops] failed to persist stopped queue {} on quit: {e}", q.id);
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
    Ok(())
}

/// Stop a single job whether it is actively running or waiting in the queue.
pub fn stop_job_in_scheduler(sched: &Scheduler, job_id: &str) -> Result<(), String> {
    sched.cancel_active_job(Some(job_id));
    if let Some(mut job) = sched.db.get_job(job_id)? {
        if matches!(
            job.status,
            JobStatus::Queued | JobStatus::Ready | JobStatus::Probing
        ) {
            let prior_status = job.status;
            job.status = JobStatus::Canceled;
            job.status_reason = Some(match prior_status {
                JobStatus::Probing => "Canceled by user while probing".to_string(),
                _ => "Canceled by user while waiting in queue".to_string(),
            });
            job.error_message = None;
            job.updated_at = Utc::now().timestamp();
            sched.db.upsert_job(&job)?;
            sched.emit_snapshot_changed();
        }
    }
    Ok(())
}

/// Stop all active and waiting jobs in a queue and pause the queue so no further jobs start.
pub fn stop_all_queue_jobs_in_scheduler(
    sched: &Scheduler,
    queue_id: &str,
) -> Result<usize, String> {
    if let Some(mut q) = sched.db.get_queue(queue_id)? {
        q.is_paused = true;
        q.is_running = false;
        q.pause_after_current = false;
        q.waiting_reason = Some("Stopped by you".to_string());
        sched.db.upsert_queue(&q)?;
    }

    let now = Utc::now().timestamp();
    let jobs = sched.db.list_jobs_for_queue(queue_id)?;
    let mut stopped = 0usize;
    for mut job in jobs {
        match job.status {
            JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing => {
                sched.cancel_active_job(Some(&job.id));
                stopped += 1;
            }
            JobStatus::Probing => {
                sched.cancel_active_job(Some(&job.id));
                job.status = JobStatus::Canceled;
                job.status_reason = Some("Canceled by user while probing".to_string());
                job.error_message = None;
                job.updated_at = now;
                sched.db.upsert_job(&job)?;
                stopped += 1;
            }
            JobStatus::Queued | JobStatus::Ready => {
                job.status = JobStatus::Canceled;
                job.status_reason = Some("Canceled by user while waiting in queue".to_string());
                job.error_message = None;
                job.updated_at = now;
                sched.db.upsert_job(&job)?;
                stopped += 1;
            }
            _ => {}
        }
    }
    sched.emit_snapshot_changed();
    Ok(stopped)
}

pub fn resume_pending_probes_in_scheduler(sched: std::sync::Arc<Scheduler>, initial_delay_ms: u64) {
    std::thread::spawn(move || {
        if initial_delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(initial_delay_ms));
        }
        let Ok(mut all_jobs) = sched.db.list_all_jobs() else {
            return;
        };
        let fp_opt = sched
            .ensure_valid_tool_capabilities()
            .map(|c| PathBuf::from(&c.ffprobe_path));
        let Some(fp_bin) = fp_opt.filter(|p| p.is_file()) else {
            return;
        };
        let now = Utc::now().timestamp();
        let mut heal_batch = Vec::new();
        let mut to_probe = Vec::new();
        for job in &mut all_jobs {
            if job.source_path.starts_with("mock://") {
                continue;
            }
            if job.probe.is_none()
                && job.status == JobStatus::NeedsAttention
                && matches!(job.error_stage.as_deref(), Some("probe" | "preflight"))
                && job
                    .error_message
                    .as_deref()
                    .map(|m| {
                        m.contains("Failed to run ffprobe") || m.contains("ffprobe not configured")
                    })
                    .unwrap_or(false)
            {
                job.status = JobStatus::Listed;
                job.status_reason = Some("Computing media stats…".to_string());
                job.error_stage = None;
                job.error_message = None;
                job.updated_at = now;
                heal_batch.push(job.clone());
            }
            if job.probe.is_none()
                && job.error_message.is_none()
                && matches!(
                    job.status,
                    JobStatus::Listed | JobStatus::Ready | JobStatus::Queued | JobStatus::Probing
                )
            {
                to_probe.push(job.clone());
            }
        }
        if !heal_batch.is_empty() {
            if let Err(e) = sched.db.upsert_jobs_batch(&heal_batch) {
                eprintln!("[queue_ops] failed to persist healed pending-probe jobs: {e}");
            }
        }
        let any_updated = !to_probe.is_empty();
        if !to_probe.is_empty() {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(2, 8)
                .min(to_probe.len());
            let idx = std::sync::atomic::AtomicUsize::new(0);
            let finished = std::sync::Mutex::new(Vec::with_capacity(to_probe.len()));
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| loop {
                        let i = idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= to_probe.len() {
                            break;
                        }
                        let mut job = to_probe[i].clone();
                        let src = PathBuf::from(&job.source_path);
                        match probe_file(&fp_bin, &src) {
                            Ok(pr) => {
                                let pl =
                                    build_track_plan(&src, &pr, &job.recipe, &job.compat_overrides);
                                if !pl.is_ready {
                                    job.status = JobStatus::NeedsAttention;
                                    job.error_stage = Some("planning".to_string());
                                    job.error_message =
                                        pl.issues.first().map(|i| i.summary.clone());
                                } else {
                                    if !matches!(job.status, JobStatus::Queued | JobStatus::Ready) {
                                        job.status = JobStatus::Listed;
                                    }
                                    job.error_stage = None;
                                    job.error_message = None;
                                }
                                job.probe = Some(pr);
                                job.plan = Some(pl);
                                job.status_reason = None;
                            }
                            Err(err) => {
                                job.status = JobStatus::NeedsAttention;
                                job.status_reason = None;
                                job.error_stage = Some("probe".to_string());
                                job.error_message = Some(err);
                            }
                        }
                        job.updated_at = Utc::now().timestamp();
                        if let Ok(mut g) = finished.lock() {
                            g.push(job);
                        }
                    });
                }
            });
            if let Ok(updated_jobs) = finished.into_inner() {
                if !updated_jobs.is_empty() {
                    if let Err(e) = sched.db.upsert_jobs_batch(&updated_jobs) {
                        eprintln!("[queue_ops] failed to persist resumed probe batch: {e}");
                    }
                }
            }
        }
        if any_updated {
            sched.emit_snapshot_changed();
            sched.wake_scheduler();
        }
    });
}

/// Resumes all paused Encode queues that still have ready/interrupted jobs.
pub fn start_all_ready_queues_in_scheduler(
    sched: &Scheduler,
    consent_confirmed: Option<bool>,
) -> Result<StartQueueResponse, String> {
    let _guard = sched.cleanup_lock.lock();
    let queues = sched.db.list_queues()?;

    for q in &queues {
        if q.tab_type == TabType::Encode && q.is_paused {
            for j in sched.db.list_jobs_for_queue(&q.id)? {
                if j.status == JobStatus::Interrupted {
                    if let Err(e) = sched.retry_job_with_fresh_preflight(&j.id) {
                        eprintln!("[queue_ops] failed to retry interrupted job {}: {e}", j.id);
                    }
                }
            }
        }
    }

    let all_jobs = sched.db.list_all_jobs()?;
    let mut candidate_queues: Vec<(QueueTab, Vec<JobRecord>)> = Vec::new();
    for q in queues {
        if q.tab_type != TabType::Encode {
            continue;
        }
        let q_ready: Vec<JobRecord> = all_jobs
            .iter()
            .filter(|j| {
                j.queue_id == q.id
                    && matches!(j.status, JobStatus::Ready | JobStatus::Queued)
                    && j.plan.as_ref().map(|p| p.is_ready).unwrap_or(false)
            })
            .cloned()
            .collect();
        if !q_ready.is_empty() {
            candidate_queues.push((q, q_ready));
        }
    }

    if candidate_queues.is_empty() {
        return Err("No items waiting in the Encode Queue.".to_string());
    }
    let mut reserved: HashSet<String> = all_jobs
        .iter()
        .map(|job| job.destination_path.to_ascii_lowercase())
        .collect();
    for (q, q_ready) in &mut candidate_queues {
        let _ = repair_aliased_template_destinations(&sched.db, q, q_ready)?;
        let mut queue_jobs: Vec<JobRecord> = all_jobs
            .iter()
            .filter(|job| job.queue_id == q.id)
            .cloned()
            .collect();
        for ready in q_ready.iter() {
            if let Some(existing) = queue_jobs.iter_mut().find(|job| job.id == ready.id) {
                *existing = ready.clone();
            }
        }
        let variant_changes =
            keep_pending_variants_for_comparison(q, &mut queue_jobs, &mut reserved);
        for updated in queue_jobs
            .into_iter()
            .filter(|job| variant_changes.contains(&job.id))
        {
            sched.db.upsert_job(&updated)?;
            if let Some(ready) = q_ready.iter_mut().find(|job| job.id == updated.id) {
                *ready = updated;
            }
        }
        let refs: Vec<&JobRecord> = q_ready.iter().collect();
        validate_preflight_before_run(q, &refs)?;
    }

    let mut all_unconsented = Vec::new();
    for (q, q_ready) in &candidate_queues {
        if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile {
            for j in q_ready {
                if j.consent_id.is_none() {
                    all_unconsented.push(j.clone());
                }
            }
        }
    }
    if !all_unconsented.is_empty() && consent_confirmed != Some(true) {
        let total_bytes = all_unconsented.iter().map(|j| j.input_bytes).sum();
        return Ok(StartQueueResponse {
            started: false,
            requires_cleanup_consent: true,
            consent_batch_id: Some(Uuid::new_v4().to_string()),
            consent_jobs: all_unconsented,
            consent_total_bytes: total_bytes,
            destination_root: candidate_queues
                .first()
                .and_then(|(q, _)| q.destination_root.clone()),
            accepted_input_ids: Vec::new(),
            skipped_input_ids: Vec::new(),
            skipped_errors: Vec::new(),
        });
    }

    for (q, q_ready) in candidate_queues {
        if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && consent_confirmed == Some(true)
        {
            let ids: Vec<String> = q_ready
                .iter()
                .filter(|j| j.consent_id.is_none())
                .map(|j| j.id.clone())
                .collect();
            if !ids.is_empty() {
                let batch_id = Uuid::new_v4().to_string();
                let _ = record_batch_cleanup_consent(&sched.db, &q.id, &batch_id, &ids)?;
            }
        }
        sched.db.mark_queue_started(&q.id)?;
    }

    sched.wake_scheduler();
    sched.emit_snapshot_changed();
    Ok(StartQueueResponse {
        started: true,
        requires_cleanup_consent: false,
        consent_batch_id: None,
        consent_jobs: Vec::new(),
        consent_total_bytes: 0,
        destination_root: None,
        accepted_input_ids: Vec::new(),
        skipped_input_ids: Vec::new(),
        skipped_errors: Vec::new(),
    })
}

fn resume_queues_if_no_consent(
    sched: &Scheduler,
    touched_queues: &HashSet<String>,
) -> Result<(), String> {
    for qid in touched_queues {
        if let Some(mut q) = sched.db.get_queue(qid)? {
            let needs_consent = if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile {
                sched
                    .db
                    .list_jobs_for_queue(qid)?
                    .iter()
                    .any(|j| {
                        matches!(j.status, JobStatus::Ready | JobStatus::Queued)
                            && j.consent_id.is_none()
                    })
            } else {
                false
            };
            if !needs_consent {
                q.is_running = true;
                q.is_paused = false;
                q.pause_after_current = false;
                q.waiting_reason = None;
                sched.db.upsert_queue(&q)?;
            }
        }
    }
    Ok(())
}

/// Retries failed/canceled/interrupted/needs-attention jobs with fresh preflight checks.
pub fn retry_jobs_in_scheduler(sched: &Scheduler, job_ids: &[String]) -> Result<usize, String> {
    let _guard = sched.cleanup_lock.lock();
    let mut count = 0usize;
    let mut errors = Vec::new();
    let mut touched_queues = HashSet::new();
    for id in job_ids {
        match sched.retry_job_with_fresh_preflight(id) {
            Ok(job) => {
                if job.status == JobStatus::Ready {
                    touched_queues.insert(job.queue_id);
                }
                count += 1;
            }
            Err(e) => errors.push(e),
        }
    }
    resume_queues_if_no_consent(sched, &touched_queues)?;
    sched.wake_scheduler();
    sched.emit_snapshot_changed();
    if count == 0 && !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(count)
}

/// Retries failed/canceled/interrupted/needs-attention jobs with tolerant decoding enabled
/// (omits `-xerror` and adds `-err_detect ignore_err -fflags +discardcorrupt+genpts`).
pub fn retry_jobs_tolerant_in_scheduler(
    sched: &Scheduler,
    job_ids: &[String],
) -> Result<usize, String> {
    let _guard = sched.cleanup_lock.lock();
    let mut count = 0usize;
    let mut errors = Vec::new();
    let mut touched_queues = HashSet::new();
    let now = Utc::now().timestamp();
    for id in job_ids {
        let Some(mut job) = sched.db.get_job(id)? else {
            errors.push("Job not found".to_string());
            continue;
        };
        if !job.status.is_retryable() {
            errors.push(
                "Only failed, canceled, interrupted, or needs-attention jobs can be retried."
                    .to_string(),
            );
            continue;
        }
        job.recipe.tolerant_decode = true;
        job.recipe.is_custom = !job.recipe.matches_builtin_defaults();
        job.updated_at = now;
        sched.db.upsert_job(&job)?;
        match sched.retry_job_with_fresh_preflight(id) {
            Ok(mut retried) => {
                if retried.status == JobStatus::Ready {
                    retried.status_reason = Some("Retrying with tolerant decode".to_string());
                    retried.updated_at = Utc::now().timestamp();
                    sched.db.upsert_job(&retried)?;
                    touched_queues.insert(retried.queue_id);
                }
                count += 1;
            }
            Err(e) => errors.push(e),
        }
    }
    resume_queues_if_no_consent(sched, &touched_queues)?;
    sched.wake_scheduler();
    sched.emit_snapshot_changed();
    if count == 0 && !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(count)
}

fn resolve_saved_preset_recipe(
    db: &Database,
    preset_id: &str,
    preset_kind: Option<&str>,
) -> Result<(String, EncodeRecipe), String> {
    let want_preset = matches!(preset_kind, None | Some("preset"));
    let want_profile = matches!(preset_kind, None | Some("profile"));

    if want_preset {
        if let Some(p) = db
            .list_named_presets()?
            .into_iter()
            .find(|p| p.id == preset_id)
        {
            let mut r = p.recipe;
            r.preset_name = Some(p.name.clone());
            r.is_custom = !r.matches_builtin_defaults();
            return Ok((p.name, r));
        }
    }

    if want_profile {
        if let Some(prof) = db.list_profiles()?.into_iter().find(|p| p.id == preset_id) {
            let mut r = prof.recipe;
            r.preset_name = Some(prof.name.clone());
            r.is_custom = !r.matches_builtin_defaults();
            return Ok((prof.name, r));
        }
    }

    Err("Saved preset was not found.".to_string())
}

fn clone_and_enqueue_job_with_recipe_in_scheduler(
    sched: &Scheduler,
    job_id: &str,
    mut recipe: EncodeRecipe,
    compat_overrides: Option<CompatOverrides>,
    destination_path: Option<String>,
    status_reason_label: String,
    cancel_if_active: bool,
) -> Result<JobRecord, String> {
    let _guard = sched.cleanup_lock.lock();
    let job = sched
        .db
        .get_job(job_id)?
        .ok_or_else(|| "Job not found".to_string())?;
    let q = sched
        .db
        .get_queue(&job.queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;

    let resolved = resolve_requeue_source_for_job(&job)?;
    let src_path = resolved.path.as_path();

    if recipe.family == PresetFamily::Archive {
        let (min_crf, max_crf) = recipe.codec.crf_range();
        recipe.crf = recipe.crf.clamp(min_crf, max_crf);
    }
    recipe.is_custom = !recipe.matches_builtin_defaults();

    let is_active = matches!(
        job.status,
        JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
    );
    let consume_listed_in_place = job.status == JobStatus::Listed;

    let ffprobe_opt = ffprobe_from_scheduler(sched);
    let mut reserved = sched.db.list_all_destination_paths()?;
    let now = Utc::now().timestamp();

    if cancel_if_active && is_active {
        sched.cancel_active_job(Some(&job.id));
    }

    // For un-queued Listed items, transition the existing row in place so enqueueing with a
    // recipe never leaves behind a duplicate Listed twin alongside the active queue job.
    // Otherwise keep the existing job row intact and insert a fresh copy underneath.
    let mut updated = job.clone();
    clear_stale_job_attempt_state(&mut updated, compat_overrides.is_none());
    if let Some(ov) = compat_overrides {
        updated.compat_overrides = ov.clone();
        recipe.compat_overrides = ov;
    }
    updated.status = JobStatus::Listed;
    updated.updated_at = now;
    updated.completed_at = None;
    refresh_cloned_source_metadata(&mut updated, &resolved);
    if !consume_listed_in_place {
        updated.id = Uuid::new_v4().to_string();
        updated.created_at = now;
        let normalized_position = sched
            .db
            .normalize_and_shift_positions_after_job(&job.queue_id, &job.id)?;
        updated.position = normalized_position + 1;
    }

    let safe_q = if resolved.protect_only_good_copy {
        Some(safe_queue_for_only_good_copy(&q))
    } else {
        None
    };
    let target_q = safe_q.as_ref().unwrap_or(&q);

    apply_config_and_recipe_to_job(
        target_q,
        &recipe,
        &mut updated,
        &mut reserved,
        ffprobe_opt.as_ref(),
        true,
        !consume_listed_in_place,
    )?;
    if resolved.protect_only_good_copy {
        updated.output_mode = OutputMode::TemplateFolder;
        updated.cleanup_policy = CleanupPolicy::KeepOriginals;
        updated.consent_id = None;
    }

    if let Some(dp) = destination_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        if dp != job.destination_path {
            let p = PathBuf::from(&dp);
            if p == src_path && updated.output_mode != OutputMode::ReplaceOriginal {
                return Err(
                    "Destination cannot be the same as source file unless Replace Original mode is enabled."
                        .to_string(),
                );
            }
            updated.destination_path = dp;
            if let Some(parent) = p.parent() {
                if let Ok(vs) = disk_space_for_path(parent) {
                    updated.dest_volume_id = Some(vs.volume_id);
                }
            }
        }
    }

    if updated.status == JobStatus::Ready {
        updated.status_reason = Some(if resolved.used_output_fallback {
            format!("Encoding current output · {status_reason_label}")
        } else {
            status_reason_label
        });
    }

    sched.db.upsert_job(&updated)?;

    // Keep multiple variants for the same source in comparison mode so re-queuing with
    // another recipe in ReplaceOriginal mode cannot overwrite the source before siblings finish.
    let mut queue_jobs = sched.db.list_jobs_for_queue(&job.queue_id)?;
    let variant_changes = keep_pending_variants_for_comparison(&q, &mut queue_jobs, &mut reserved);
    for changed_job in queue_jobs {
        if !variant_changes.contains(&changed_job.id) {
            continue;
        }
        if changed_job.id == updated.id {
            updated = changed_job.clone();
        }
        sched.db.upsert_job(&changed_job)?;
    }

    if updated.status == JobStatus::Ready {
        let mut touched = HashSet::new();
        touched.insert(updated.queue_id.clone());
        resume_queues_if_no_consent(sched, &touched)?;
    }
    sched.wake_scheduler();
    sched.emit_snapshot_changed();
    Ok(updated)
}

/// Retries a job (including larger completed/below-savings or active jobs) using a saved
/// `NamedPreset` or workflow `Profile`. If the job is currently active (`Encoding`, etc.), stops the
/// active attempt cleanly and queues a fresh job row with the chosen preset so there is no worker race.
pub fn retry_job_with_preset_in_scheduler(
    sched: &Scheduler,
    job_id: &str,
    preset_id: &str,
    preset_kind: Option<&str>,
) -> Result<JobRecord, String> {
    let (preset_name, preset_recipe) =
        resolve_saved_preset_recipe(&sched.db, preset_id, preset_kind)?;
    clone_and_enqueue_job_with_recipe_in_scheduler(
        sched,
        job_id,
        preset_recipe,
        None,
        None,
        format!("Retrying with preset \"{preset_name}\""),
        true,
    )
}

/// Re-queues any job (completed, active, or pending) as a brand-new job directly underneath the
/// original row using a custom edited recipe/overrides without modifying the original job.
pub fn requeue_job_with_recipe_in_scheduler(
    sched: &Scheduler,
    job_id: &str,
    recipe: EncodeRecipe,
    compat_overrides: Option<CompatOverrides>,
    destination_path: Option<String>,
) -> Result<JobRecord, String> {
    let is_listed = sched
        .db
        .get_job(job_id)?
        .is_some_and(|j| j.status == JobStatus::Listed);
    let reason = if is_listed {
        match recipe
            .preset_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(name) => format!("Queued with preset \"{name}\""),
            None => "Queued with custom recipe".to_string(),
        }
    } else {
        "Re-queued with custom recipe".to_string()
    };
    clone_and_enqueue_job_with_recipe_in_scheduler(
        sched,
        job_id,
        recipe,
        compat_overrides,
        destination_path,
        reason,
        false,
    )
}

/// Updates a single pending or needs-attention job's recipe, overrides, or destination path.
pub fn update_pending_job_in_scheduler(
    sched: &Scheduler,
    job_id: &str,
    patch: PendingJobPatch,
) -> Result<JobRecord, String> {
    let mut job = sched
        .db
        .get_job(job_id)?
        .ok_or_else(|| "Job not found".to_string())?;
    if !job.status.is_pending_editable() {
        return Err("Only pending or needs-attention jobs can be modified.".to_string());
    }

    if let Some(mut r) = patch.recipe {
        if r.family == PresetFamily::Archive {
            let (min_crf, max_crf) = r.codec.crf_range();
            r.crf = r.crf.clamp(min_crf, max_crf);
        }
        if let Some(ref ov) = patch.compat_overrides {
            r.compat_overrides = ov.clone();
        }
        if patch.destination_path.is_none() && r != job.recipe {
            let mut reserved: HashSet<String> = sched
                .db
                .list_all_jobs()?
                .into_iter()
                .filter(|j| j.id != job.id)
                .map(|j| j.destination_path.to_ascii_lowercase())
                .collect();
            let q_opt = sched.db.get_queue(&job.queue_id)?;
            let out_cfg = q_opt
                .as_ref()
                .map(|q| q.output_config.clone())
                .unwrap_or_default();
            let q_root = q_opt
                .and_then(|q| q.destination_root)
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    derive_destination_root_from_job(
                        Path::new(&job.destination_path),
                        Path::new(&job.source_rel_path),
                    )
                });
            let new_dest = resolve_destination_path_with_config(
                Path::new(&job.source_path),
                Path::new(&job.source_rel_path),
                &q_root,
                &r,
                &out_cfg,
                &mut reserved,
            )?;
            job.destination_path = new_dest.to_string_lossy().to_string();
        }
        job.recipe = r;
        job.consent_id = None;
    }
    if let Some(ov) = patch.compat_overrides {
        job.compat_overrides = ov;
    }
    if let Some(dp) = patch.destination_path {
        let p = PathBuf::from(&dp);
        if p == Path::new(&job.source_path) && job.output_mode != OutputMode::ReplaceOriginal {
            return Err("Destination cannot be the same as source file unless Replace Original mode is enabled.".to_string());
        }
        job.destination_path = dp;
    }

    if let Some(parent) = Path::new(&job.destination_path).parent() {
        if let Ok(vs) = disk_space_for_path(parent) {
            job.dest_volume_id = Some(vs.volume_id);
        }
    }

    let probe_res = if let Some(cached) = job.probe.clone() {
        Ok(cached)
    } else if let Some(fp_bin) = ffprobe_from_scheduler(sched) {
        probe_file(&fp_bin, Path::new(&job.source_path))
    } else {
        Err("ffprobe not available".to_string())
    };
    match probe_res {
        Ok(probe) => {
            let plan = build_track_plan(
                Path::new(&job.source_path),
                &probe,
                &job.recipe,
                &job.compat_overrides,
            );
            let was_listed = job.status == JobStatus::Listed
                || (job.status == JobStatus::NeedsAttention
                    && matches!(
                        job.error_stage.as_deref(),
                        Some("probe" | "planning" | "preflight") | None
                    ));
            if plan.is_ready {
                job.status = if was_listed {
                    JobStatus::Listed
                } else {
                    JobStatus::Ready
                };
                job.error_stage = None;
                job.error_message = None;
                job.status_reason = None;
            } else {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("planning".to_string());
                job.error_message = plan.issues.first().map(|i| i.summary.clone());
            }
            job.probe = Some(probe);
            job.plan = Some(plan);
        }
        Err(e) => {
            if job.probe.is_none() && ffprobe_from_scheduler(sched).is_some() {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(e);
            }
        }
    }

    sched.previews.mark_sample_stale_if_matching(&job.id);
    job.updated_at = Utc::now().timestamp();
    sched.db.upsert_job(&job)?;
    sched.emit_snapshot_changed();
    Ok(job)
}

