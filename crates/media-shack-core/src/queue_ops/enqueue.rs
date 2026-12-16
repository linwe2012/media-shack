use super::{
    apply_config_and_recipe_to_job, clear_stale_job_attempt_state, RemovalTracker,
    StartQueueResponse,
};
use crate::cleanup::record_reviewed_cleanup_consent;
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
    let changed = plan_aliased_template_destinations(db, q, jobs)?;
    for j in jobs.iter().filter(|j| changed.contains(&j.id)) {
        db.upsert_job(j)?;
    }
    Ok(!changed.is_empty())
}

pub(super) fn plan_aliased_template_destinations(
    db: &Database,
    q: &QueueTab,
    jobs: &mut [JobRecord],
) -> Result<HashSet<String>, String> {
    let needs_repair = jobs.iter().any(|j| {
        matches!(j.status, JobStatus::Ready | JobStatus::Queued)
            && j.output_mode == OutputMode::TemplateFolder
            && Path::new(&j.destination_path) == Path::new(&j.source_path)
    });
    if !needs_repair {
        return Ok(HashSet::new());
    }
    let mut reserved = db.list_all_destination_paths()?;
    let mut changed = HashSet::new();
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
            changed.insert(j.id.clone());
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
                changed.insert(j.id.clone());
            }
        }
    }
    Ok(changed)
}

/// Validates output path safety and destination write permissions for a single job.
pub(super) fn validate_single_job_preflight(
    j: &JobRecord,
    seen_dirs: &mut HashMap<PathBuf, DestinationCapabilities>,
) -> Result<(), String> {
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
        c.clone()
    } else {
        match destination_capabilities(parent) {
            Ok(c) => {
                seen_dirs.insert(parent.to_path_buf(), c.clone());
                c
            }
            Err(e) => {
                return Err(format!(
                    "Destination '{}' is unavailable or cannot be inspected: {e}",
                    parent.display()
                ));
            }
        }
    };
    if caps.is_read_only || !caps.is_writable {
        return Err(format!(
            "Destination '{}' on {} ({}) is read-only or not writable.",
            parent.display(),
            caps.mount_point,
            caps.fs_type
        ));
    }
    Ok(())
}

/// Validates output path safety and destination write permissions before starting jobs.
pub fn validate_preflight_before_run(q: &QueueTab, jobs: &[&JobRecord]) -> Result<(), String> {
    apply_output_regex_to_stem("check", &q.output_config)?;
    let mut seen_dirs: HashMap<PathBuf, DestinationCapabilities> = HashMap::new();
    for j in jobs {
        validate_single_job_preflight(j, &mut seen_dirs)?;
    }
    Ok(())
}

pub(super) struct RequeueSourceResolution {
    pub path: PathBuf,
    pub used_output_fallback: bool,
    pub protect_only_good_copy: bool,
}

/// Resolves the existing file to use when re-queuing a job as a new variant.
/// Always prefers the current file at `source_path` (even if a prior row was marked
/// `Trashed` or `ReplaceOriginal`). Only auto-falls back to `destination_path` when
/// the original was intentionally trashed/replaced or `allow_output_fallback` is true.
pub(super) fn resolve_requeue_source_for_job(
    job: &JobRecord,
) -> Result<RequeueSourceResolution, String> {
    resolve_requeue_source_for_job_with_fallback(job, false)
}

pub(super) fn resolve_requeue_source_for_job_with_fallback(
    job: &JobRecord,
    allow_output_fallback: bool,
) -> Result<RequeueSourceResolution, String> {
    let src = Path::new(&job.source_path);
    if src.is_file() {
        let protect_only_good_copy = job.cleanup_outcome == CleanupOutcome::Trashed
            || (job.status == JobStatus::Completed
                && job.output_mode == OutputMode::ReplaceOriginal
                && job.destination_path == job.source_path);
        return Ok(RequeueSourceResolution {
            path: src.to_path_buf(),
            used_output_fallback: false,
            protect_only_good_copy,
        });
    }
    if job.status == JobStatus::Completed {
        let dest_trimmed = job.destination_path.trim();
        if !dest_trimmed.is_empty() {
            let dest = Path::new(dest_trimmed);
            if dest.is_file() {
                let intentional_replacement = job.cleanup_outcome == CleanupOutcome::Trashed
                    || (job.output_mode == OutputMode::ReplaceOriginal
                        && job.destination_path == job.source_path);
                if allow_output_fallback || intentional_replacement {
                    return Ok(RequeueSourceResolution {
                        path: dest.to_path_buf(),
                        used_output_fallback: true,
                        protect_only_good_copy: true,
                    });
                }
                return Err(format!(
                    "Original source '{}' is missing, while completed output '{}' still exists. Reconnect the original source drive or explicitly confirm re-encoding from the completed output.",
                    job.source_path, dest_trimmed
                ));
            }
        }
    }
    Err(format!(
        "Source file is missing ({}); cannot re-queue without an existing file.",
        job.source_path
    ))
}

/// Refreshes a cloned job row's source path, fingerprint, size, and stale probe/plan
/// against the resolved current file so duplicate checks and encoding always inspect
/// the real file on disk.
pub(super) fn refresh_cloned_source_metadata(
    updated: &mut JobRecord,
    resolved: &RequeueSourceResolution,
) {
    let prev_fp = updated.source_fingerprint.clone();
    updated.source_path = resolved.path.to_string_lossy().to_string();
    if resolved.used_output_fallback {
        if let Some(name) = resolved.path.file_name().and_then(|n| n.to_str()) {
            if !name.is_empty() {
                updated.source_rel_path = name.to_string();
            }
        }
    }
    let fresh_fp = crate::platform::capture_file_identity(&resolved.path).ok();
    let fp_changed = match (prev_fp.as_ref(), fresh_fp.as_ref()) {
        (Some(old), Some(new)) => !crate::scheduler::source_fingerprint_matches(old, new),
        _ => false,
    };
    let must_refresh = resolved.protect_only_good_copy || resolved.used_output_fallback || fp_changed;
    if let Some(mut fp) = fresh_fp {
        if !must_refresh {
            if let Some(old_b3) = prev_fp.and_then(|p| p.full_blake3) {
                fp.full_blake3 = Some(old_b3);
            }
        }
        updated.input_bytes = fp.size_bytes;
        updated.source_fingerprint = Some(fp);
    }
    if must_refresh {
        updated.probe = None;
        updated.plan = None;
    }
}

/// Returns a queue config copy forced to write to a distinct template output path
/// without auto-deleting the source file (used when re-queuing the only good copy).
pub(super) fn safe_queue_for_only_good_copy(q: &QueueTab) -> QueueTab {
    let mut safe_q = q.clone();
    safe_q.output_config.mode = OutputMode::TemplateFolder;
    safe_q.cleanup_policy = CleanupPolicy::KeepOriginals;
    safe_q
}

/// Moves checked Listed/Terminal items into the active Encode Queue with the tab's active recipe.
pub fn enqueue_jobs_in_db(
    db: &Database,
    ffprobe_opt: Option<&PathBuf>,
    queue_id: &str,
    job_ids: &[String],
    reviewed_batch: Option<&str>,
) -> Result<(StartQueueResponse, Vec<String>), String> {
    enqueue_jobs_in_db_with_start(db, ffprobe_opt, queue_id, job_ids, reviewed_batch, true)
}

pub(crate) fn enqueue_jobs_in_db_with_start(
    db: &Database,
    ffprobe_opt: Option<&PathBuf>,
    queue_id: &str,
    job_ids: &[String],
    reviewed_batch: Option<&str>,
    start_now: bool,
) -> Result<(StartQueueResponse, Vec<String>), String> {
    let q = db
        .get_queue(queue_id)?
        .ok_or_else(|| "Tab not found".to_string())?;
    if job_ids.is_empty() {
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

    let mut jobs = db.list_enqueue_context(queue_id)?;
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
    let mut skipped_input_ids = Vec::new();
    let mut processed = HashSet::with_capacity(job_ids.len());

    for jid in job_ids {
        if !processed.insert(jid.as_str()) {
            continue;
        }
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
            skipped_input_ids.push(jid.clone());
            blocked_reasons.push(format!("{}: not eligible to enqueue", existing.source_rel_path));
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
        let mut safe_queue_override: Option<QueueTab> = None;
        if should_clone {
            let resolved = match resolve_requeue_source_for_job(existing) {
                Ok(r) => r,
                Err(msg) => {
                    skipped_input_ids.push(jid.clone());
                    blocked_reasons.push(msg);
                    continue;
                }
            };
            updated.id = Uuid::new_v4().to_string();
            updated.status = JobStatus::Listed;
            updated.created_at = now;
            updated.completed_at = None;
            refresh_cloned_source_metadata(&mut updated, &resolved);
            if resolved.protect_only_good_copy {
                safe_queue_override = Some(safe_queue_for_only_good_copy(&q));
            }
        }
        let target_q = safe_queue_override.as_ref().unwrap_or(&q);
        apply_config_and_recipe_to_job(
            target_q,
            &q.recipe,
            &mut updated,
            &mut reserved,
            ffprobe_opt,
            true,
            should_clone,
        )?;
        if safe_queue_override.is_some() {
            updated.output_mode = OutputMode::TemplateFolder;
            updated.cleanup_policy = CleanupPolicy::KeepOriginals;
            updated.consent_id = None;
        }
        if updated.status == JobStatus::Ready
            && updated.plan.as_ref().map(|p| p.is_ready).unwrap_or(false)
        {
            staged_candidates.push((jid.clone(), updated));
        } else {
            let reason = updated.error_message.or_else(|| {
                updated.plan.as_ref()?.issues.first().map(|i| i.summary.clone())
            }).unwrap_or_else(|| "No ready stream plan. Check media and retry.".to_string());
            skipped_input_ids.push(jid.clone());
            blocked_reasons.push(format!("{}: {reason}", updated.source_rel_path));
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
    let mut changed_siblings = HashSet::new();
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
            changed_siblings.insert(updated.id.clone());
            if let Some(existing) = jobs.iter_mut().find(|job| job.id == updated.id) {
                *existing = updated;
            }
        }
    }

    let mut seen_dirs: HashMap<PathBuf, DestinationCapabilities> = HashMap::new();
    let mut valid_candidates: Vec<(String, JobRecord)> = Vec::with_capacity(staged_candidates.len());
    for (orig_id, candidate) in staged_candidates {
        match validate_single_job_preflight(&candidate, &mut seen_dirs) {
            Ok(()) => valid_candidates.push((orig_id, candidate)),
            Err(reason) => {
                skipped_input_ids.push(orig_id);
                blocked_reasons.push(reason);
            }
        }
    }
    let staged_candidates = valid_candidates;

    if staged_candidates.is_empty() {
        return Err(blocked_reasons.into_iter().next().unwrap_or_else(|| {
            "No checked ready videos could be added to the Queue.".to_string()
        }));
    }

    if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile || reviewed_batch.is_some() {
        // Staged jobs always get a fresh consent_id below. Do not count a
        // waiting row twice when it is replaced by that same staged job.
        let staged_ids: HashSet<&str> = staged_candidates.iter().map(|(_, j)| j.id.as_str()).collect();
        let mut unconsented: Vec<(&str, &JobRecord)> = staged_candidates.iter()
            .map(|(id, j)| (id.as_str(), j))
            .chain(jobs.iter().filter(|j| {
                matches!(j.status, JobStatus::Ready | JobStatus::Queued)
                    && j.consent_id.is_none() && !staged_ids.contains(j.id.as_str())
            }).map(|j| (j.id.as_str(), j)))
            .collect();
        if let Some(token) = super::cleanup_review_token(
            if start_now { "enqueue" } else { "enqueue-only" },
            &q, unconsented.iter().copied(), reviewed_batch,
        )? {
            let order: HashMap<&str, usize> = job_ids.iter().enumerate()
                .map(|(i, id)| (id.as_str(), i)).collect();
            unconsented.sort_by_key(|(orig_id, _)| {
                order.get(orig_id).copied().unwrap_or(usize::MAX)
            });
            let consent_jobs: Vec<JobRecord> = unconsented.into_iter().map(|(_, j)| j.clone()).collect();
            let total_bytes = consent_jobs.iter().map(|j| j.input_bytes).sum();
            return Ok((
                StartQueueResponse {
                    started: false,
                    requires_cleanup_consent: true,
                    consent_batch_id: Some(token),
                    consent_jobs,
                    consent_total_bytes: total_bytes,
                    destination_root: q.destination_root,
                    accepted_input_ids: Vec::new(),
                    skipped_input_ids,
                    skipped_errors: blocked_reasons,
                },
                Vec::new(),
            ));
        }
    }
    for sibling in jobs.iter().filter(|j| changed_siblings.contains(&j.id)) {
        db.upsert_job(sibling)?;
    }

    let start_pos = db.next_job_position(queue_id)?;
    let _ = repair_aliased_template_destinations(db, &q, &mut jobs)?;

    let mut updated_ids = Vec::with_capacity(staged_candidates.len());
    let mut accepted_input_ids = Vec::with_capacity(staged_candidates.len());
    let mut job_indexes: HashMap<String, usize> = jobs.iter().enumerate()
        .map(|(index, job)| (job.id.clone(), index)).collect();
    for (next_pos, (input_id, mut updated)) in (start_pos..).zip(staged_candidates) {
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
        accepted_input_ids.push(input_id);
        if let Some(&index) = job_indexes.get(&updated.id) {
            jobs[index] = updated;
        } else {
            job_indexes.insert(updated.id.clone(), jobs.len());
            jobs.push(updated);
        }
    }

    if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && reviewed_batch.is_some() {
        let unconsented: Vec<_> = jobs
            .iter()
            .filter(|j| {
                matches!(j.status, JobStatus::Ready | JobStatus::Queued) && j.consent_id.is_none()
            })
            .collect();
        if !unconsented.is_empty() {
            let batch_id = Uuid::new_v4().to_string();
            record_reviewed_cleanup_consent(db, queue_id, &batch_id, &unconsented)?;
        }
    }

    if start_now {
        db.mark_queue_started(&q.id)?;
    }

    Ok((
        StartQueueResponse {
            started: start_now,
            requires_cleanup_consent: false,
            consent_batch_id: None,
            consent_jobs: Vec::new(),
            consent_total_bytes: 0,
            destination_root: q.destination_root,
            accepted_input_ids,
            skipped_input_ids,
            skipped_errors: blocked_reasons,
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
    dequeue_jobs_with_progress_in_db(db, job_ids, delete_outputs, None)
}

pub(crate) fn dequeue_jobs_with_progress_in_db(
    db: &Database,
    job_ids: &[String],
    delete_outputs: Option<bool>,
    progress: Option<&RemovalTracker<'_>>,
) -> Result<usize, String> {
    let now = Utc::now().timestamp();
    let mut touched_queues = HashSet::new();
    let mut removed = 0usize;
    let mut active_skipped: Vec<String> = Vec::new();

    for (index, jid) in job_ids.iter().enumerate() {
        if let Some(p) = progress {
            p.begin_item(index + 1);
        }
        let Some(mut job) = db.get_job(jid)? else {
            continue;
        };
        if matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        ) {
            active_skipped.push(job.source_rel_path.clone());
            continue;
        }
        touched_queues.insert(job.queue_id.clone());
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
                super::file_ops::delete_single_job_output_with_progress(
                    db, jid, move_to_trash, None, progress,
                )?;
                if let Some(refreshed) = db.get_job(jid)? {
                    job = refreshed;
                }
            }
        }
        if let Some(p) = progress {
            p.stage("Updating the queue…");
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

    if let Some(p) = progress {
        p.finishing("Finishing queue updates…");
    }
    for qid in touched_queues {
        if let Ok(Some(mut q)) = db.get_queue(&qid) {
            if q.is_running && !db.queue_has_waiting_jobs(&qid)? {
                q.is_running = false;
                q.pause_after_current = false;
                q.waiting_reason = None;
                db.upsert_queue(&q)?;
            }
        }
    }

    if removed == 0 && !active_skipped.is_empty() {
        return Err(format!(
            "Cannot remove {} actively processing item(s) ({}). Cancel them first.",
            active_skipped.len(),
            active_skipped.join(", ")
        ));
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

    let pending = db.list_preflight_inputs(queue_id)?;
    let mut reserved: HashSet<String> = HashSet::new();
    let mut blocking_errors = Vec::new();
    let mut seen_errors = HashSet::new();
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
        // Match collect_jobs' fallback, but decode only the needed field
        // after releasing the database lock. Check ALL rows, not only the 25
        // rendered examples: later errors must still block an unsafe target.
        let recipe: EncodeRecipe = serde_json::from_str(&j.recipe_json)
            .unwrap_or_else(|_| EncodeRecipe::archive_balanced_default());
        let resolved_res = resolve_destination_path_with_config(
            src_path,
            Path::new(&j.source_rel_path),
            &root,
            &recipe,
            &cfg,
            &mut reserved,
        );
        let mut item_warnings = Vec::new();
        let mut item_error: Option<String> = None;

        let dest_path = match resolved_res {
            Ok(p) => p,
            Err(e) => {
                item_error = Some(e.clone());
                if seen_errors.insert(e.clone()) {
                    blocking_errors.push(e);
                }
                PathBuf::from(&j.destination_path)
            }
        };

        let collides_with_source = cfg.mode == OutputMode::TemplateFolder && dest_path == src_path;
        if collides_with_source {
            let msg = "Output path matches source path in Folder/Template mode.".to_string();
            item_error = Some(msg.clone());
            if seen_errors.insert(msg.clone()) {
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
                if seen_errors.insert(msg.clone()) {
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
                    if seen_errors.insert(msg.clone()) {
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

