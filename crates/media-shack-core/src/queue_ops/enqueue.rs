use super::{
    apply_queue_config_to_job, clear_stale_job_attempt_state, delete_single_job_output_in_db,
    StartQueueResponse,
};
use crate::cleanup::record_batch_cleanup_consent;
use crate::db::Database;
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, derive_destination_root_from_job, probe_file,
    resolve_destination_path_with_config,
};
use crate::platform::{destination_capabilities, disk_space_for_path};
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// When a source has multiple ready variants, save each result alongside the source
/// so one encode cannot replace the input before its siblings finish. The user can
/// then choose a completed variant from the Multiple Codec view.
pub(super) fn keep_pending_variants_for_comparison(
    q: &QueueTab,
    jobs: &mut [JobRecord],
    reserved: &mut HashSet<String>,
) -> HashSet<String> {
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, job) in jobs.iter().enumerate() {
        if !matches!(
            job.status,
            JobStatus::Ready | JobStatus::Queued | JobStatus::Completed
        ) {
            continue;
        }
        let key = job
            .source_fingerprint
            .as_ref()
            .map(|fp| format!("{}:{}", fp.volume_id, fp.file_id))
            .unwrap_or_else(|| {
                crate::catalog::normalize_display_path(Path::new(&job.source_path)).to_lowercase()
            });
        groups.entry(key).or_default().push(index);
    }

    let mut changed = HashSet::new();
    for indexes in groups.values().filter(|indexes| indexes.len() > 1) {
        let has_auto_replace = indexes.iter().any(|&index| {
            let job = &jobs[index];
            matches!(job.status, JobStatus::Ready | JobStatus::Queued)
                && job.output_mode == OutputMode::ReplaceOriginal
        });
        if !has_auto_replace {
            continue;
        }
        for &index in indexes {
            let job = &mut jobs[index];
            if !matches!(job.status, JobStatus::Ready | JobStatus::Queued)
                || job.output_mode != OutputMode::ReplaceOriginal
            {
                continue;
            }
            reserved.remove(&job.destination_path.to_ascii_lowercase());
            let dest_root = q
                .destination_root
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    derive_destination_root_from_job(
                        Path::new(&job.destination_path),
                        Path::new(&job.source_rel_path),
                    )
                });
            let mut template_config = q.output_config.clone();
            template_config.mode = OutputMode::TemplateFolder;
            let base = resolve_destination_path_with_config(
                Path::new(&job.source_path),
                Path::new(&job.source_rel_path),
                &dest_root,
                &job.recipe,
                &template_config,
                reserved,
            )
            .unwrap_or_else(|_| {
                dest_root.join(format!(
                    "video.{}.{}",
                    job.recipe.filename_tag(),
                    job.recipe.container.ext()
                ))
            });
            reserved.remove(&base.to_string_lossy().to_ascii_lowercase());
            let base_stem = base
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "video".to_string());
            let sanitize = |value: &str| {
                let safe = crate::planner::sanitize_path_segment(value);
                let mut result = String::new();
                for character in safe.chars() {
                    if character.is_ascii_alphanumeric() {
                        result.push(character.to_ascii_lowercase());
                    } else if !result.is_empty() && !result.ends_with('-') {
                        result.push('-');
                    }
                }
                result.trim_matches('-').to_string()
            };
            let setting_tag = if job.recipe.family == crate::models::PresetFamily::Remux {
                "remux".to_string()
            } else {
                format!(
                    "{}-crf{}-{}-{}{}",
                    job.recipe.codec.short_tag(),
                    job.recipe.crf,
                    sanitize(&format!("{:?}", job.recipe.variant)),
                    sanitize(&job.recipe.effort),
                    job.recipe
                        .preset_name
                        .as_deref()
                        .filter(|name| !name.trim().is_empty())
                        .map(|name| format!("-{}", sanitize(name)))
                        .unwrap_or_default(),
                )
            };
            let unique_tag = &job.id[..job.id.len().min(8)];
            let ext = job.recipe.container.ext();
            let mut suffix = 0u32;
            let destination = loop {
                let extra = if suffix == 0 {
                    String::new()
                } else {
                    format!("-{suffix}")
                };
                let candidate = base.parent().unwrap_or(&dest_root).join(format!(
                    "{base_stem}.{setting_tag}.{unique_tag}{extra}.{ext}"
                ));
                let key = candidate.to_string_lossy().to_ascii_lowercase();
                if !reserved.contains(&key) && !candidate.exists() {
                    reserved.insert(key);
                    break candidate;
                }
                suffix = suffix.saturating_add(1);
            };
            job.output_mode = OutputMode::TemplateFolder;
            job.destination_path = destination.to_string_lossy().to_string();
            job.status_reason = Some(
                "Multiple variants queued; output saved separately for comparison.".to_string(),
            );
            job.updated_at = Utc::now().timestamp();
            changed.insert(job.id.clone());
        }
    }
    changed
}

/// Repairs any waiting/ready jobs whose `destination_path` still aliases `source_path`
/// in TemplateFolder mode (e.g., placeholder paths from initial folder scan or mode switches).
pub(super) fn repair_aliased_template_destinations(
    db: &Database,
    q: &QueueTab,
    jobs: &mut [JobRecord],
) -> Result<bool, String> {
    let needs_repair = jobs.iter().any(|j| {
        matches!(j.status, JobStatus::Ready | JobStatus::Queued)
            && j.output_mode == OutputMode::TemplateFolder
            && Path::new(&j.destination_path) == Path::new(&j.source_path)
    });
    if !needs_repair {
        return Ok(false);
    }
    let mut reserved = db.list_all_destination_paths()?;
    let mut changed = false;
    let now = Utc::now().timestamp();
    for j in jobs.iter_mut() {
        if !matches!(j.status, JobStatus::Ready | JobStatus::Queued)
            || j.output_mode != OutputMode::TemplateFolder
            || Path::new(&j.destination_path) != Path::new(&j.source_path)
        {
            continue;
        }
        if q.output_config.mode == OutputMode::ReplaceOriginal {
            j.output_mode = OutputMode::ReplaceOriginal;
            j.replace_behavior = q.output_config.replace_behavior;
            j.updated_at = now;
            db.upsert_job(j)?;
            changed = true;
            continue;
        }
        let src = Path::new(&j.source_path);
        let dest_root = q
            .destination_root
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                src.parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf()
            });
        let mut resolved = resolve_destination_path_with_config(
            src,
            Path::new(&j.source_rel_path),
            &dest_root,
            &j.recipe,
            &q.output_config,
            &mut reserved,
        )
        .ok();
        if resolved.as_deref() == Some(src) || resolved.is_none() {
            // Fall back to default non-aliasing template (`<stem>.<tag>.<ext>`)
            let fallback_cfg = OutputConfig {
                mode: OutputMode::TemplateFolder,
                replace_behavior: q.output_config.replace_behavior,
                path_template: None,
                regex_find: q.output_config.regex_find.clone(),
                regex_replace: q.output_config.regex_replace.clone(),
                ..OutputConfig::default()
            };
            resolved = resolve_destination_path_with_config(
                src,
                Path::new(&j.source_rel_path),
                &dest_root,
                &j.recipe,
                &fallback_cfg,
                &mut reserved,
            )
            .ok();
        }
        if let Some(new_dest) = resolved {
            if new_dest != src {
                j.destination_path = new_dest.to_string_lossy().to_string();
                if let Some(dp) = new_dest.parent() {
                    if let Ok(vs) = disk_space_for_path(dp) {
                        j.dest_volume_id = Some(vs.volume_id);
                    }
                }
                j.updated_at = now;
                db.upsert_job(j)?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// Validates output path safety and destination write permissions before starting jobs.
pub fn validate_preflight_before_run(q: &QueueTab, jobs: &[&JobRecord]) -> Result<(), String> {
    apply_output_regex_to_stem("check", &q.output_config)?;
    let mut seen_dirs: HashMap<PathBuf, DestinationCapabilities> = HashMap::new();
    for j in jobs {
        let src = Path::new(&j.source_path);
        if !src.is_file() {
            return Err(format!(
                "Source file missing before start: {}",
                j.source_path
            ));
        }
        let dst = Path::new(&j.destination_path);
        if j.output_mode == OutputMode::TemplateFolder && dst == src {
            return Err(format!(
                "Output path aliases source for '{}'. Switch to Replace Original mode or adjust template.",
                j.source_rel_path
            ));
        }
        if j.output_mode == OutputMode::ReplaceOriginal
            && dst.exists()
            && !crate::platform::paths_refer_to_same_file(src, dst)
        {
            return Err(format!(
                "Destination '{}' already exists as a different sibling file for '{}'. Refusing to overwrite unrelated file; switch output folder or choose a distinct filename.",
                dst.display(),
                j.source_rel_path
            ));
        }
        let parent = dst.parent().unwrap_or_else(|| Path::new("."));
        let caps = if let Some(c) = seen_dirs.get(parent) {
            Some(c.clone())
        } else if let Ok(c) = destination_capabilities(parent) {
            seen_dirs.insert(parent.to_path_buf(), c.clone());
            Some(c)
        } else {
            None
        };
        if let Some(c) = caps {
            if c.is_read_only || !c.is_writable {
                return Err(format!(
                    "Destination '{}' on {} ({}) is read-only or not writable.",
                    parent.display(),
                    c.mount_point,
                    c.fs_type
                ));
            }
        }
    }
    Ok(())
}

/// Moves checked Listed/Terminal items into the active Encode Queue with the tab's active recipe.
pub fn enqueue_jobs_in_db(
    db: &Database,
    ffprobe_opt: Option<&PathBuf>,
    queue_id: &str,
    job_ids: &[String],
    consent_confirmed: Option<bool>,
) -> Result<(StartQueueResponse, Vec<String>), String> {
    let mut q = db
        .get_queue(queue_id)?
        .ok_or_else(|| "Tab not found".to_string())?;
    let sel_set: HashSet<String> = job_ids.iter().cloned().collect();
    if sel_set.is_empty() {
        return Err("Select at least one video to add to the Queue.".to_string());
    }

    let selected_jobs = db.list_jobs_by_ids(job_ids)?;
    let selected_map: HashMap<String, JobRecord> = selected_jobs
        .into_iter()
        .filter(|j| j.queue_id == queue_id)
        .map(|j| (j.id.clone(), j))
        .collect();
    for jid in job_ids {
        if !selected_map.contains_key(jid) {
            return Err(format!(
                "Selected item '{jid}' does not belong to this tab."
            ));
        }
    }

    let mut jobs = db.list_jobs_for_queue(queue_id)?;
    apply_output_regex_to_stem("check", &q.output_config)?;
    let mut reserved = db.list_all_destination_paths()?;

    let now = Utc::now().timestamp();
    // Pre-probe any unprobed selected jobs in parallel before applying config & reserving paths.
    let mut preprobed_map: HashMap<String, ProbeResult> = HashMap::new();
    if let Some(fp_bin) = ffprobe_opt {
        let to_probe: Vec<(String, PathBuf)> = job_ids
            .iter()
            .filter_map(|jid| selected_map.get(jid))
            .filter(|j| j.probe.is_none() && !j.source_path.starts_with("mock://"))
            .map(|j| (j.id.clone(), PathBuf::from(&j.source_path)))
            .collect();
        if to_probe.len() > 1 {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(2, 8)
                .min(to_probe.len());
            let idx = std::sync::atomic::AtomicUsize::new(0);
            let collected = std::sync::Mutex::new(Vec::with_capacity(to_probe.len()));
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| loop {
                        let i = idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= to_probe.len() {
                            break;
                        }
                        let (ref id, ref path) = to_probe[i];
                        if let Ok(pr) = probe_file(fp_bin, path) {
                            if let Ok(mut g) = collected.lock() {
                                g.push((id.clone(), pr));
                            }
                        }
                    });
                }
            });
            if let Ok(g) = collected.into_inner() {
                for (id, pr) in g {
                    preprobed_map.insert(id, pr);
                }
            }
        }
    }
    let mut staged_candidates: Vec<(String, JobRecord)> = Vec::new();
    let mut blocked_reasons: Vec<String> = Vec::new();

    for jid in job_ids {
        let Some(existing) = selected_map.get(jid) else {
            continue;
        };
        let is_done = matches!(
            existing.status,
            JobStatus::Completed | JobStatus::BelowSavingsTarget
        );
        let is_running = matches!(
            existing.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        let is_queued_diff_setup = matches!(existing.status, JobStatus::Ready | JobStatus::Queued)
            && existing.destination_path != existing.source_path
            && (existing.recipe != q.recipe
                || existing.output_mode != q.output_config.mode
                || existing.replace_behavior != q.output_config.replace_behavior);
        let should_clone = is_done || is_running || is_queued_diff_setup;
        if !should_clone
            && !matches!(
                existing.status,
                JobStatus::Listed
                    | JobStatus::Ready
                    | JobStatus::Queued
                    | JobStatus::Canceled
                    | JobStatus::Failed
                    | JobStatus::Interrupted
                    | JobStatus::NeedsAttention
            )
        {
            continue;
        }
        let mut updated = existing.clone();
        if updated.probe.is_none() {
            if let Some(pr) = preprobed_map.get(jid) {
                updated.probe = Some(pr.clone());
            }
        }
        if should_clone
            || matches!(
                existing.status,
                JobStatus::Interrupted
                    | JobStatus::Failed
                    | JobStatus::Canceled
                    | JobStatus::NeedsAttention
            )
        {
            let clear_compat = should_clone || existing.recipe != q.recipe;
            clear_stale_job_attempt_state(&mut updated, clear_compat);
        }
        if should_clone {
            if !Path::new(&existing.source_path).is_file() {
                blocked_reasons.push(format!(
                    "Source file missing: {} (cannot re-queue without original).",
                    existing.source_rel_path
                ));
                continue;
            }
            updated.id = Uuid::new_v4().to_string();
            updated.status = JobStatus::Listed;
            updated.created_at = now;
            updated.completed_at = None;
        }
        apply_queue_config_to_job(
            &q,
            &mut updated,
            &mut reserved,
            ffprobe_opt,
            true,
            should_clone,
        )?;
        if updated.status == JobStatus::Ready
            && updated.plan.as_ref().map(|p| p.is_ready).unwrap_or(false)
        {
            staged_candidates.push((jid.clone(), updated));
        } else if let Some(reason) = updated.error_message.or_else(|| {
            updated
                .plan
                .as_ref()
                .and_then(|p| p.issues.first().map(|i| i.summary.clone()))
        }) {
            blocked_reasons.push(reason);
        }
    }

    let mut variants_by_id: HashMap<String, JobRecord> = jobs
        .iter()
        .map(|job| (job.id.clone(), job.clone()))
        .collect();
    for (_, candidate) in &staged_candidates {
        variants_by_id.insert(candidate.id.clone(), candidate.clone());
    }
    let mut variant_jobs: Vec<JobRecord> = variants_by_id.into_values().collect();
    let variant_changes =
        keep_pending_variants_for_comparison(&q, &mut variant_jobs, &mut reserved);
    for updated in variant_jobs {
        if !variant_changes.contains(&updated.id) {
            continue;
        }
        if let Some((_, candidate)) = staged_candidates
            .iter_mut()
            .find(|(_, candidate)| candidate.id == updated.id)
        {
            *candidate = updated;
        } else {
            db.upsert_job(&updated)?;
            if let Some(existing) = jobs.iter_mut().find(|job| job.id == updated.id) {
                *existing = updated;
            }
        }
    }

    let candidate_ids: Vec<String> = staged_candidates
        .iter()
        .map(|(_, j)| j.id.clone())
        .collect();
    if candidate_ids.is_empty()
        && !jobs.iter().any(|j| {
            sel_set.contains(&j.id) && matches!(j.status, JobStatus::Ready | JobStatus::Queued)
        })
    {
        return Err(blocked_reasons.into_iter().next().unwrap_or_else(|| {
            "No checked ready videos could be added to the Queue.".to_string()
        }));
    }

    if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && consent_confirmed != Some(true) {
        let mut unconsented: Vec<(String, JobRecord)> = staged_candidates
            .iter()
            .filter(|(_, j)| j.consent_id.is_none())
            .cloned()
            .chain(
                jobs.iter()
                    .filter(|j| {
                        matches!(j.status, JobStatus::Ready | JobStatus::Queued)
                            && j.consent_id.is_none()
                    })
                    .map(|j| (j.id.clone(), j.clone())),
            )
            .collect();
        if !unconsented.is_empty() {
            unconsented.sort_by_key(|(orig_id, _)| {
                job_ids
                    .iter()
                    .position(|id| id == orig_id)
                    .unwrap_or(usize::MAX)
            });
            let consent_jobs: Vec<JobRecord> = unconsented.into_iter().map(|(_, j)| j).collect();
            let total_bytes = consent_jobs.iter().map(|j| j.input_bytes).sum();
            return Ok((
                StartQueueResponse {
                    started: false,
                    requires_cleanup_consent: true,
                    consent_batch_id: Some(Uuid::new_v4().to_string()),
                    consent_jobs,
                    consent_total_bytes: total_bytes,
                    destination_root: q.destination_root,
                },
                Vec::new(),
            ));
        }
    }

    let start_pos = db.next_job_position(queue_id)?;
    // Only preflight-validate the jobs being enqueued right now so an unrelated/unselected
    // job sitting in the tab never blocks adding the user's selected video(s).
    let preflight_targets: Vec<&JobRecord> = staged_candidates.iter().map(|(_, j)| j).collect();
    validate_preflight_before_run(&q, &preflight_targets)?;
    let _ = repair_aliased_template_destinations(db, &q, &mut jobs)?;

    let mut updated_ids = Vec::with_capacity(staged_candidates.len());
    for (next_pos, (_, mut updated)) in (start_pos..).zip(staged_candidates) {
        updated.status = JobStatus::Ready;
        updated.status_reason = None;
        updated.error_stage = None;
        updated.error_message = None;
        updated.output_bytes = None;
        updated.output_fingerprint = None;
        updated.encode_elapsed_secs = None;
        updated.consent_id = None;
        updated.position = next_pos;
        updated.updated_at = now;
        db.upsert_job(&updated)?;
        updated_ids.push(updated.id.clone());
        if let Some(slot) = jobs.iter_mut().find(|x| x.id == updated.id) {
            *slot = updated;
        } else {
            jobs.push(updated);
        }
    }

    if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && consent_confirmed == Some(true) {
        let unconsented_ids: Vec<String> = jobs
            .iter()
            .filter(|j| {
                matches!(j.status, JobStatus::Ready | JobStatus::Queued) && j.consent_id.is_none()
            })
            .map(|j| j.id.clone())
            .collect();
        if !unconsented_ids.is_empty() {
            let batch_id = Uuid::new_v4().to_string();
            let _ = record_batch_cleanup_consent(db, queue_id, &batch_id, &unconsented_ids)?;
        }
    }

    q.is_running = true;
    q.is_paused = false;
    q.pause_after_current = false;
    q.waiting_reason = None;
    db.upsert_queue(&q)?;

    Ok((
        StartQueueResponse {
            started: true,
            requires_cleanup_consent: false,
            consent_batch_id: None,
            consent_jobs: Vec::new(),
            consent_total_bytes: 0,
            destination_root: q.destination_root,
        },
        updated_ids,
    ))
}

/// Returns queued items to Listed without deleting files on disk.
pub fn dequeue_jobs_in_db(db: &Database, job_ids: &[String]) -> Result<usize, String> {
    dequeue_jobs_with_cleanup_in_db(db, job_ids, None)
}

/// Returns queued items to Listed, optionally deleting unused encoded outputs or canceled
/// partial files on disk (`Some(true)` = move to Trash, `Some(false)` = delete permanently,
/// `None` = keep files on disk).
pub fn dequeue_jobs_with_cleanup_in_db(
    db: &Database,
    job_ids: &[String],
    delete_outputs: Option<bool>,
) -> Result<usize, String> {
    let now = Utc::now().timestamp();
    let mut touched_queues = HashSet::new();
    let mut removed = 0usize;

    for jid in job_ids {
        let Some(mut job) = db.get_job(jid)? else {
            continue;
        };
        if matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        ) {
            return Err(format!(
                "Cannot remove '{}' while actively processing. Cancel it first.",
                job.source_rel_path
            ));
        }
        touched_queues.insert(job.queue_id.clone());
        let is_preflight_issue = job.status == JobStatus::NeedsAttention
            && matches!(
                job.error_stage.as_deref(),
                Some("probe" | "planning" | "preflight") | None
            );
        if is_preflight_issue {
            continue;
        }
        if let Some(move_to_trash) = delete_outputs {
            let has_separate_completed = job.status == JobStatus::Completed
                && job.cleanup_outcome != CleanupOutcome::Trashed
                && !job.destination_path.is_empty()
                && job.destination_path != job.source_path;
            let has_preserved_partial = job
                .staged_path
                .as_deref()
                .map(|p| !p.trim().is_empty())
                .unwrap_or(false);
            if has_separate_completed || has_preserved_partial {
                delete_single_job_output_in_db(db, jid, move_to_trash)?;
                if let Some(refreshed) = db.get_job(jid)? {
                    job = refreshed;
                }
            }
        }
        job.staged_path = None;
        job.staged_bytes = None;
        job.status = JobStatus::Listed;
        job.status_reason = None;
        job.error_stage = None;
        job.error_message = None;
        job.consent_id = None;
        job.output_bytes = None;
        job.output_fingerprint = None;
        job.full_decode_verified = false;
        job.cleanup_outcome = CleanupOutcome::None;
        job.cleanup_error = None;
        job.updated_at = now;
        db.upsert_job(&job)?;
        removed += 1;
    }

    for qid in touched_queues {
        if let Ok(Some(mut q)) = db.get_queue(&qid) {
            let still_ready = db
                .list_jobs_for_queue(&qid)?
                .iter()
                .any(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued));
            if !still_ready && q.is_running {
                q.is_running = false;
                q.pause_after_current = false;
                q.waiting_reason = None;
                db.upsert_queue(&q)?;
            }
        }
    }

    Ok(removed)
}


/// Checks output path collisions, regex validity, writability, and trash/atomic rename support.
pub fn check_queue_preflight_in_db(
    db: &Database,
    queue_id: &str,
    output_config_override: Option<OutputConfig>,
    destination_root_override: Option<String>,
) -> Result<QueuePreflightReport, String> {
    let q = db
        .get_queue(queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    let cfg = output_config_override.unwrap_or_else(|| q.output_config.clone());
    let dest_root_opt = destination_root_override.or_else(|| q.destination_root.clone());

    if let Err(regex_err) = apply_output_regex_to_stem("check", &cfg) {
        return Ok(QueuePreflightReport {
            ok: false,
            regex_error: Some(regex_err.clone()),
            blocking_errors: vec![regex_err],
            warnings: Vec::new(),
            previews: Vec::new(),
        });
    }

    let queue_jobs = db.list_jobs_for_queue(queue_id)?;
    let pending: Vec<JobRecord> = queue_jobs
        .into_iter()
        .filter(|j| {
            !matches!(
                j.status,
                JobStatus::Completed | JobStatus::BelowSavingsTarget
            )
        })
        .collect();
    let mut reserved: HashSet<String> = HashSet::new();
    let mut blocking_errors = Vec::new();
    let mut warnings_set: HashSet<String> = HashSet::new();
    let mut previews = Vec::new();
    let mut dir_caps: HashMap<PathBuf, Result<DestinationCapabilities, String>> = HashMap::new();

    for (idx, j) in pending.iter().enumerate() {
        let src_path = Path::new(&j.source_path);
        let root = dest_root_opt
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                src_path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf()
            });
        let resolved_res = resolve_destination_path_with_config(
            src_path,
            Path::new(&j.source_rel_path),
            &root,
            &j.recipe,
            &cfg,
            &mut reserved,
        );
        let mut item_warnings = Vec::new();
        let mut item_error: Option<String> = None;

        let dest_path = match resolved_res {
            Ok(p) => p,
            Err(e) => {
                item_error = Some(e.clone());
                if !blocking_errors.contains(&e) {
                    blocking_errors.push(e);
                }
                PathBuf::from(&j.destination_path)
            }
        };

        let collides_with_source = cfg.mode == OutputMode::TemplateFolder && dest_path == src_path;
        if collides_with_source {
            let msg = "Output path matches source path in Folder/Template mode.".to_string();
            item_error = Some(msg.clone());
            if !blocking_errors.contains(&msg) {
                blocking_errors.push(msg);
            }
        }
        let target_exists = dest_path.exists();
        if target_exists && cfg.mode == OutputMode::ReplaceOriginal {
            if !crate::platform::paths_refer_to_same_file(src_path, &dest_path) {
                let msg = format!(
                    "Destination '{}' already exists as a different sibling file; refusing to overwrite unrelated file.",
                    dest_path.display()
                );
                item_error = Some(msg.clone());
                if !blocking_errors.contains(&msg) {
                    blocking_errors.push(msg);
                }
            } else {
                item_warnings
                    .push("Original will be replaced via fault-tolerant staging".to_string());
            }
        } else if target_exists {
            item_warnings
                .push("Target file already exists; next free suffix will be used".to_string());
        }

        let parent = dest_path.parent().unwrap_or_else(|| Path::new("."));
        let caps_res = dir_caps
            .entry(parent.to_path_buf())
            .or_insert_with(|| destination_capabilities(parent));

        let (fs_type, atomic_no_replace_supported, trash_supported) = match caps_res {
            Ok(c) => {
                if c.is_read_only || !c.is_writable {
                    let msg = format!(
                        "Destination '{}' on {} ({}) is read-only or not writable.",
                        parent.display(),
                        c.mount_point,
                        c.fs_type
                    );
                    item_error = Some(msg.clone());
                    if !blocking_errors.contains(&msg) {
                        blocking_errors.push(msg);
                    }
                }
                if !c.supports_atomic_no_replace {
                    let w = format!(
                        "Filesystem '{}' ({}) does not support atomic no-replace rename — fault-tolerant safe publish will be used instead.",
                        c.fs_type, c.mount_point
                    );
                    item_warnings.push(w.clone());
                    warnings_set.insert(w);
                }
                if (cfg.mode == OutputMode::ReplaceOriginal
                    || q.cleanup_policy == CleanupPolicy::TrashAfterEachFile)
                    && !c.supports_trash
                {
                    let note = c.trash_note.clone().unwrap_or_else(|| {
                        "OS Trash unavailable on destination filesystem.".to_string()
                    });
                    let w = format!(
                        "{note} Replacement will keep or permanently delete original only after verification."
                    );
                    item_warnings.push(w.clone());
                    warnings_set.insert(w);
                }
                (
                    Some(c.fs_type.clone()),
                    Some(c.supports_atomic_no_replace),
                    Some(c.supports_trash),
                )
            }
            Err(e) => {
                let w = format!("Destination check warning: {e}");
                item_warnings.push(w.clone());
                warnings_set.insert(w);
                (None, None, None)
            }
        };

        if idx < 25 {
            previews.push(OutputPathPreviewItem {
                job_id: j.id.clone(),
                source_path: j.source_path.clone(),
                destination_path: dest_path.to_string_lossy().to_string(),
                collides_with_source,
                target_exists,
                fs_type,
                atomic_no_replace_supported,
                trash_supported,
                warnings: item_warnings,
                error: item_error,
            });
        }
    }

    let mut warnings: Vec<String> = warnings_set.into_iter().collect();
    warnings.sort();

    Ok(QueuePreflightReport {
        ok: blocking_errors.is_empty(),
        regex_error: None,
        blocking_errors,
        warnings,
        previews,
    })
}

