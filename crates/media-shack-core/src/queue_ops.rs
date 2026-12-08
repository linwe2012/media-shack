use crate::cleanup::{
    execute_cleanup_for_job_with_options, find_blocking_job_reference, is_file_protected,
    record_batch_cleanup_consent,
};
use crate::db::Database;
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, build_track_plan, derive_destination_root_from_job, probe_file,
    resolve_destination_path_with_config,
};
use crate::platform::{
    capture_file_identity, capture_file_identity_with_blake3, destination_capabilities,
    disk_space_for_path, fault_tolerant_replace_file, move_to_recoverable_trash_verified,
    publish_staged_file, PublishOutcome,
};
use crate::scheduler::Scheduler;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct PendingJobPatch {
    pub recipe: Option<EncodeRecipe>,
    pub compat_overrides: Option<CompatOverrides>,
    pub destination_path: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StartQueueResponse {
    pub started: bool,
    pub requires_cleanup_consent: bool,
    pub consent_batch_id: Option<String>,
    pub consent_jobs: Vec<JobRecord>,
    pub consent_total_bytes: u64,
    pub destination_root: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BatchResolveItemResult {
    pub job_id: String,
    pub ok: bool,
    pub destination_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BatchResolveResult {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub results: Vec<BatchResolveItemResult>,
}

fn ffprobe_from_scheduler(sched: &Scheduler) -> Option<PathBuf> {
    sched
        .ensure_valid_tool_capabilities()
        .map(|c| PathBuf::from(&c.ffprobe_path))
}

fn ffmpeg_from_scheduler(sched: &Scheduler) -> Option<PathBuf> {
    sched
        .ensure_valid_tool_capabilities()
        .map(|c| PathBuf::from(&c.ffmpeg_path))
}

fn apply_queue_config_to_job(
    q: &QueueTab,
    job: &mut JobRecord,
    reserved: &mut HashSet<String>,
    ffprobe_opt: Option<&PathBuf>,
    force_ready_on_ok: bool,
    preserve_existing_dest_reservation: bool,
) -> Result<(), String> {
    apply_config_and_recipe_to_job(
        q,
        &q.recipe,
        job,
        reserved,
        ffprobe_opt,
        force_ready_on_ok,
        preserve_existing_dest_reservation,
    )
}

fn clear_stale_job_attempt_state(job: &mut JobRecord, clear_compat: bool) {
    if clear_compat {
        job.compat_overrides = CompatOverrides::default();
    }
    job.status_reason = None;
    job.error_stage = None;
    job.error_message = None;
    job.diagnostics = None;
    job.staged_path = None;
    job.staged_bytes = None;
    job.output_bytes = None;
    job.output_fingerprint = None;
    job.encode_elapsed_secs = None;
    job.cleanup_outcome = CleanupOutcome::None;
    job.cleanup_error = None;
    job.consent_id = None;
    job.full_decode_verified = false;
    job.current_attempt_id = None;
}

fn apply_config_and_recipe_to_job(
    q: &QueueTab,
    recipe: &EncodeRecipe,
    job: &mut JobRecord,
    reserved: &mut HashSet<String>,
    ffprobe_opt: Option<&PathBuf>,
    force_ready_on_ok: bool,
    preserve_existing_dest_reservation: bool,
) -> Result<(), String> {
    if !preserve_existing_dest_reservation {
        reserved.remove(&job.destination_path.to_ascii_lowercase());
    }
    job.recipe = recipe.clone();
    job.output_mode = q.output_config.mode;
    job.replace_behavior = q.output_config.replace_behavior;
    job.min_savings_enabled = q.min_savings_enabled;
    job.min_savings_pct = q.min_savings_pct;
    job.min_savings_mb = q.min_savings_mb;
    job.cleanup_policy = q.cleanup_policy;
    job.consent_id = None;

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
    let new_dest = resolve_destination_path_with_config(
        Path::new(&job.source_path),
        Path::new(&job.source_rel_path),
        &dest_root,
        &job.recipe,
        &q.output_config,
        reserved,
    )?;
    job.destination_path = new_dest.to_string_lossy().to_string();
    if let Some(dp) = Path::new(&job.destination_path).parent() {
        if let Ok(vs) = disk_space_for_path(dp) {
            job.dest_volume_id = Some(vs.volume_id);
        }
    }

    let probe_res = if let Some(cached) = job.probe.clone() {
        Ok(cached)
    } else if let Some(fp_bin) = ffprobe_opt {
        probe_file(fp_bin, Path::new(&job.source_path))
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
            if plan.is_ready {
                let was_queued = job.status == JobStatus::Queued;
                job.status = if force_ready_on_ok {
                    JobStatus::Ready
                } else if was_queued {
                    JobStatus::Queued
                } else {
                    JobStatus::Ready
                };
                job.status_reason = None;
                job.error_stage = None;
                job.error_message = None;
            } else {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("planning".to_string());
                job.error_message = plan.issues.first().map(|i| i.summary.clone());
            }
            job.probe = Some(probe);
            job.plan = Some(plan);
        }
        Err(e) => {
            if ffprobe_opt.is_some() {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(e);
            }
        }
    }
    Ok(())
}

/// When a source has multiple ready variants, save each result alongside the source
/// so one encode cannot replace the input before its siblings finish. The user can
/// then choose a completed variant from the Multiple Codec view.
fn keep_pending_variants_for_comparison(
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
fn repair_aliased_template_destinations(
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

pub fn start_queue_in_scheduler(
    sched: &Scheduler,
    queue_id: &str,
    consent_confirmed: Option<bool>,
    selected_job_ids: Option<Vec<String>>,
) -> Result<StartQueueResponse, String> {
    let _guard = sched.cleanup_lock.lock();
    let mut q = sched
        .db
        .get_queue(queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    let mut jobs = sched.db.list_jobs_for_queue(queue_id)?;

    let ffprobe_opt = ffprobe_from_scheduler(sched);
    let mut reserved = sched.db.list_all_destination_paths()?;
    if let Some(sel_ids) = selected_job_ids {
        let sel_set: HashSet<String> = sel_ids.into_iter().collect();
        let mut changed = false;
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
                let _ = apply_queue_config_to_job(
                    &q,
                    j,
                    &mut reserved,
                    ffprobe_opt.as_ref(),
                    true,
                    false,
                );
                if j.plan.as_ref().map(|p| p.is_ready).unwrap_or(false) {
                    j.status = JobStatus::Ready;
                    j.status_reason = None;
                    j.error_stage = None;
                    j.error_message = None;
                    j.position = next_pos;
                    next_pos += 1;
                    j.updated_at = Utc::now().timestamp();
                    sched.db.upsert_job(j)?;
                    changed = true;
                }
            }
        }
        if changed {
            sched.emit_snapshot_changed();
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

    if repair_aliased_template_destinations(&sched.db, &q, &mut jobs)? {
        sched.emit_snapshot_changed();
    }

    let variant_changes = keep_pending_variants_for_comparison(&q, &mut jobs, &mut reserved);
    for job in jobs.iter().filter(|job| variant_changes.contains(&job.id)) {
        sched.db.upsert_job(job)?;
    }

    let ready_jobs: Vec<JobRecord> = jobs
        .iter()
        .filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued))
        .cloned()
        .collect();
    let ready_refs: Vec<&JobRecord> = ready_jobs.iter().collect();
    validate_preflight_before_run(&q, &ready_refs)?;

    if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && !ready_jobs.is_empty() {
        let unconsented: Vec<JobRecord> = ready_jobs
            .iter()
            .filter(|j| j.consent_id.is_none())
            .cloned()
            .collect();
        if !unconsented.is_empty() && consent_confirmed != Some(true) {
            let total_bytes = unconsented.iter().map(|j| j.input_bytes).sum();
            return Ok(StartQueueResponse {
                started: false,
                requires_cleanup_consent: true,
                consent_batch_id: Some(Uuid::new_v4().to_string()),
                consent_jobs: unconsented,
                consent_total_bytes: total_bytes,
                destination_root: q.destination_root.clone(),
            });
        }
        if !unconsented.is_empty() && consent_confirmed == Some(true) {
            let batch_id = Uuid::new_v4().to_string();
            let ids: Vec<String> = unconsented.iter().map(|j| j.id.clone()).collect();
            let _ = record_batch_cleanup_consent(&sched.db, queue_id, &batch_id, &ids)?;
        }
    }

    q.is_running = true;
    q.is_paused = false;
    q.pause_after_current = false;
    q.waiting_reason = None;
    sched.db.upsert_queue(&q)?;
    sched.wake_scheduler();
    sched.emit_snapshot_changed();

    Ok(StartQueueResponse {
        started: true,
        requires_cleanup_consent: false,
        consent_batch_id: None,
        consent_jobs: Vec::new(),
        consent_total_bytes: 0,
        destination_root: q.destination_root,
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
            let _ = sched.db.upsert_queue(&q);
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
            let _ = sched.db.upsert_jobs_batch(&heal_batch);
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
                    let _ = sched.db.upsert_jobs_batch(&updated_jobs);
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
                    let _ = sched.retry_job_with_fresh_preflight(&j.id);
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
        });
    }

    for (mut q, q_ready) in candidate_queues {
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
        q.is_running = true;
        q.is_paused = false;
        q.pause_after_current = false;
        q.waiting_reason = None;
        sched.db.upsert_queue(&q)?;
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
    })
}

fn resume_queues_if_no_consent(sched: &Scheduler, touched_queues: &HashSet<String>) {
    for qid in touched_queues {
        if let Ok(Some(mut q)) = sched.db.get_queue(qid) {
            let needs_consent = q.cleanup_policy == CleanupPolicy::TrashAfterEachFile
                && sched
                    .db
                    .list_jobs_for_queue(qid)
                    .map(|js| {
                        js.iter().any(|j| {
                            matches!(j.status, JobStatus::Ready | JobStatus::Queued)
                                && j.consent_id.is_none()
                        })
                    })
                    .unwrap_or(false);
            if !needs_consent {
                q.is_running = true;
                q.is_paused = false;
                q.pause_after_current = false;
                q.waiting_reason = None;
                let _ = sched.db.upsert_queue(&q);
            }
        }
    }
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
    resume_queues_if_no_consent(sched, &touched_queues);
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
                    let _ = sched.db.upsert_job(&retried);
                    touched_queues.insert(retried.queue_id);
                }
                count += 1;
            }
            Err(e) => errors.push(e),
        }
    }
    resume_queues_if_no_consent(sched, &touched_queues);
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

/// Retries a job (including larger completed/below-savings or active jobs) using a saved
/// `NamedPreset` or workflow `Profile`. If the job is currently active (`Encoding`, etc.), stops the
/// active attempt cleanly and queues a fresh job row with the chosen preset so there is no worker race.
pub fn retry_job_with_preset_in_scheduler(
    sched: &Scheduler,
    job_id: &str,
    preset_id: &str,
    preset_kind: Option<&str>,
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
    let (preset_name, preset_recipe) =
        resolve_saved_preset_recipe(&sched.db, preset_id, preset_kind)?;

    if job.cleanup_outcome == CleanupOutcome::Trashed
        || (job.status == JobStatus::Completed
            && job.output_mode == OutputMode::ReplaceOriginal
            && job.destination_path == job.source_path)
    {
        return Err(
            "Original source was already replaced/trashed; cannot retry with another preset."
                .to_string(),
        );
    }

    let src_path = Path::new(&job.source_path);
    if !src_path.is_file() {
        return Err(format!(
            "Source file is missing ({}); cannot retry with another preset.",
            job.source_path
        ));
    }

    let is_active = matches!(
        job.status,
        JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
    );

    let ffprobe_opt = ffprobe_from_scheduler(sched);
    let mut reserved = sched.db.list_all_destination_paths()?;
    let now = Utc::now().timestamp();

    if is_active {
        sched.cancel_active_job(Some(&job.id));
    }

    // Always keep the existing job row and any old encoded output on disk intact,
    // and insert a fresh job directly underneath at `job.position + 1`.
    let mut updated = job.clone();
    clear_stale_job_attempt_state(&mut updated, true);
    updated.id = Uuid::new_v4().to_string();
    updated.status = JobStatus::Listed;
    updated.created_at = now;
    updated.updated_at = now;
    updated.completed_at = None;
    let normalized_position = sched
        .db
        .normalize_and_shift_positions_after_job(&job.queue_id, &job.id)?;
    updated.position = normalized_position + 1;

    apply_config_and_recipe_to_job(
        &q,
        &preset_recipe,
        &mut updated,
        &mut reserved,
        ffprobe_opt.as_ref(),
        true,
        true,
    )?;
    if let Ok(fp) = capture_file_identity(src_path) {
        updated.source_fingerprint = Some(fp);
    }
    if updated.status == JobStatus::Ready {
        updated.status_reason = Some(format!("Retrying with preset \"{preset_name}\""));
    }

    sched.db.upsert_job(&updated)?;

    // Keep multiple variants for the same source in comparison mode so retrying with
    // a preset in ReplaceOriginal mode cannot overwrite the source before siblings finish.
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
        resume_queues_if_no_consent(sched, &touched);
    }
    sched.wake_scheduler();
    sched.emit_snapshot_changed();
    Ok(updated)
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

    if let Some(fp_bin) = ffprobe_from_scheduler(sched) {
        match probe_file(&fp_bin, Path::new(&job.source_path)) {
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
                job.status = if plan.is_ready {
                    if was_listed {
                        JobStatus::Listed
                    } else {
                        JobStatus::Ready
                    }
                } else {
                    JobStatus::NeedsAttention
                };
                job.error_stage = None;
                job.error_message = plan.issues.first().map(|i| i.summary.clone());
                job.probe = Some(probe);
                job.plan = Some(plan);
            }
            Err(e) => {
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

/// Returns staging, destination capability, and publish-intent details for a job.
pub fn build_staged_output_info(db: &Database, job_id: &str) -> Result<StagedOutputInfo, String> {
    let job = db
        .get_job(job_id)?
        .ok_or_else(|| "Job not found".to_string())?;
    let intent = db.get_latest_publish_intent_for_job(job_id)?;

    let staged_path = job
        .staged_path
        .clone()
        .or_else(|| intent.as_ref().map(|i| i.staged_path.clone()));
    let staged_exists = staged_path
        .as_deref()
        .map(|p| Path::new(p).is_file())
        .unwrap_or(false);
    let staged_bytes = staged_path
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()))
        .or(job.staged_bytes)
        .or_else(|| intent.as_ref().map(|i| i.staged_size))
        .unwrap_or(0);

    let dest_p = Path::new(&job.destination_path);
    let caps = destination_capabilities(dest_p.parent().unwrap_or(dest_p)).ok();

    Ok(StagedOutputInfo {
        job_id: job.id,
        source_path: job.source_path.clone(),
        destination_path: job.destination_path.clone(),
        staged_path,
        staged_exists,
        staged_bytes,
        target_exists: dest_p.exists(),
        source_exists: Path::new(&job.source_path).exists(),
        error_stage: job.error_stage,
        error_message: job.error_message,
        capabilities: caps,
    })
}

fn cleanup_staging_dir(staged_p: &Path) {
    if let Some(sd) = staged_p
        .parent()
        .filter(|p| p.to_string_lossy().contains(".ffq-staging"))
    {
        let _ = std::fs::remove_dir_all(sd);
    }
}

/// Resolves a single staged or needs-attention job publication outcome.
pub fn execute_single_job_resolution(
    sched: &Scheduler,
    job_id: &str,
    action: &str,
    target_path: Option<&str>,
    keep_original_backup: bool,
) -> Result<JobRecord, String> {
    let mut job = sched
        .db
        .get_job(job_id)?
        .ok_or_else(|| "Job not found".to_string())?;
    let intent = sched.db.get_latest_publish_intent_for_job(job_id)?;

    let staged_str = job
        .staged_path
        .clone()
        .or_else(|| intent.as_ref().map(|i| i.staged_path.clone()));
    let ffprobe_opt = ffprobe_from_scheduler(sched);
    let ffmpeg_opt = ffmpeg_from_scheduler(sched);

    let final_dest = target_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&job.destination_path));
    let full_decode_verified = job.full_decode_verified;

    match action {
        "publish_no_replace" => {
            let staged_str =
                staged_str.ok_or_else(|| "No staged output file found to move.".to_string())?;
            let staged_p = Path::new(&staged_str);
            if !staged_p.is_file() {
                return Err(format!("Staged output file missing: {staged_str}"));
            }
            let out_bytes = std::fs::metadata(staged_p).map(|m| m.len()).unwrap_or(0);
            match publish_staged_file(staged_p, &final_dest, true) {
                PublishOutcome::Published => {
                    if let Some(ref it) = intent {
                        let _ = sched.db.update_publish_intent_state(
                            &it.intent_id,
                            "published",
                            Some(&final_dest.to_string_lossy()),
                        );
                    }
                    cleanup_staging_dir(staged_p);
                    sched.complete_published_job(
                        &mut job,
                        ffprobe_opt.as_deref(),
                        ffmpeg_opt.as_deref(),
                        &final_dest,
                        out_bytes,
                        full_decode_verified,
                        format!("Saved to {}", final_dest.display()),
                        "",
                        false,
                    );
                    Ok(job)
                }
                PublishOutcome::DestinationExists => Err(format!(
                    "Destination already exists at {}. Choose another filename or use Fault-Tolerant Replace.",
                    final_dest.display()
                )),
                PublishOutcome::Error(e) => Err(e),
            }
        }
        "fault_tolerant_replace" => {
            let staged_str = staged_str
                .ok_or_else(|| "No staged output file found to replace with.".to_string())?;
            let staged_p = Path::new(&staged_str);
            if !staged_p.is_file() {
                return Err(format!("Staged output file missing: {staged_str}"));
            }
            let out_bytes = std::fs::metadata(staged_p).map(|m| m.len()).unwrap_or(0);
            let prefer_trash =
                matches!(destination_capabilities(&final_dest), Ok(c) if c.supports_trash);
            let src_p = Path::new(&job.source_path);
            let src_fp_check = job
                .source_fingerprint
                .clone()
                .or_else(|| capture_file_identity(src_p).ok());
            if is_file_protected(&sched.db, Some(src_p), src_fp_check.as_ref())? {
                return Err("Original source file is protected and cannot be replaced.".to_string());
            }
            let bak_opt = fault_tolerant_replace_file(
                staged_p,
                src_p,
                &final_dest,
                out_bytes,
                src_fp_check.as_ref(),
                prefer_trash,
                keep_original_backup,
            )?;
            if let Some(ref it) = intent {
                let _ = sched.db.update_publish_intent_state(
                    &it.intent_id,
                    "published",
                    Some(&final_dest.to_string_lossy()),
                );
            }
            cleanup_staging_dir(staged_p);
            let summary = if let Some(ref bak) = bak_opt {
                format!("Replaced output; original kept at {}", bak.display())
            } else {
                "Verified fault-tolerant replacement".to_string()
            };
            sched.complete_published_job(
                &mut job,
                ffprobe_opt.as_deref(),
                ffmpeg_opt.as_deref(),
                &final_dest,
                out_bytes,
                full_decode_verified,
                summary,
                "",
                !keep_original_backup,
            );
            Ok(job)
        }
        "confirm_delete_original" => {
            if !final_dest.is_file() {
                return Err(format!(
                    "Published output not found at {}",
                    final_dest.display()
                ));
            }
            let out_bytes = std::fs::metadata(&final_dest).map(|m| m.len()).unwrap_or(0);
            let src_p = Path::new(&job.source_path);
            let src_fp_check = job
                .source_fingerprint
                .clone()
                .or_else(|| capture_file_identity(src_p).ok());
            if is_file_protected(&sched.db, Some(src_p), src_fp_check.as_ref())? {
                return Err("Original source file is protected and cannot be removed.".to_string());
            }
            let mut deleted = false;
            if src_p != final_dest && src_p.exists() {
                let prefer_trash =
                    matches!(destination_capabilities(src_p), Ok(c) if c.supports_trash);
                if prefer_trash {
                    if let Some(ref fp) = job.source_fingerprint {
                        if move_to_recoverable_trash_verified(src_p, fp).is_ok() {
                            deleted = true;
                        }
                    }
                }
                if !deleted && !keep_original_backup {
                    std::fs::remove_file(src_p)
                        .map_err(|e| format!("Failed removing original file: {e}"))?;
                    deleted = true;
                }
            }
            sched.complete_published_job(
                &mut job,
                ffprobe_opt.as_deref(),
                ffmpeg_opt.as_deref(),
                &final_dest,
                out_bytes,
                full_decode_verified,
                if deleted {
                    "Verified & original removed after comparison".to_string()
                } else {
                    "Verified & kept original".to_string()
                },
                "",
                deleted,
            );
            Ok(job)
        }
        "keep_both" => {
            if let Some(ref sp_str) = staged_str {
                let staged_p = Path::new(sp_str);
                if staged_p.is_file() {
                    let out_bytes = std::fs::metadata(staged_p).map(|m| m.len()).unwrap_or(0);
                    let mut chosen = final_dest.clone();
                    if chosen == Path::new(&job.source_path) || chosen.exists() {
                        let parent = chosen
                            .parent()
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf();
                        let stem = chosen
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "video".to_string());
                        let ext = chosen
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or(job.recipe.container.ext());
                        for n in 1u32..1000 {
                            let cand = if n == 1 {
                                parent.join(format!("{stem}.encoded.{ext}"))
                            } else {
                                parent.join(format!("{stem}.encoded ({n}).{ext}"))
                            };
                            if !cand.exists() && cand != Path::new(&job.source_path) {
                                chosen = cand;
                                break;
                            }
                        }
                    }
                    match publish_staged_file(staged_p, &chosen, true) {
                        PublishOutcome::Published => {
                            if let Some(ref it) = intent {
                                let _ = sched.db.update_publish_intent_state(
                                    &it.intent_id,
                                    "published",
                                    Some(&chosen.to_string_lossy()),
                                );
                            }
                            cleanup_staging_dir(staged_p);
                            sched.complete_published_job(
                                &mut job,
                                ffprobe_opt.as_deref(),
                                ffmpeg_opt.as_deref(),
                                &chosen,
                                out_bytes,
                                full_decode_verified,
                                "Saved encoded copy alongside original".to_string(),
                                "",
                                false,
                            );
                            return Ok(job);
                        }
                        PublishOutcome::DestinationExists => {
                            return Err("Could not find free filename; choose location manually."
                                .to_string())
                        }
                        PublishOutcome::Error(e) => return Err(e),
                    }
                }
            }
            if final_dest.is_file() {
                let out_bytes = std::fs::metadata(&final_dest).map(|m| m.len()).unwrap_or(0);
                sched.complete_published_job(
                    &mut job,
                    ffprobe_opt.as_deref(),
                    ffmpeg_opt.as_deref(),
                    &final_dest,
                    out_bytes,
                    full_decode_verified,
                    "Completed (kept both original & encoded)".to_string(),
                    "",
                    false,
                );
                return Ok(job);
            }
            Err("Neither staged nor published output file was found.".to_string())
        }
        "mark_completed_manual" => {
            if !final_dest.is_file() {
                return Err(format!(
                    "No output file found at {}. Pick its path or place it there first.",
                    final_dest.display()
                ));
            }
            let out_bytes = std::fs::metadata(&final_dest).map(|m| m.len()).unwrap_or(0);
            if let Some(ref it) = intent {
                let _ = sched.db.update_publish_intent_state(
                    &it.intent_id,
                    "published",
                    Some(&final_dest.to_string_lossy()),
                );
            }
            sched.complete_published_job(
                &mut job,
                ffprobe_opt.as_deref(),
                ffmpeg_opt.as_deref(),
                &final_dest,
                out_bytes,
                full_decode_verified,
                "Finalized manually by user".to_string(),
                "",
                false,
            );
            Ok(job)
        }
        "discard_staged" => {
            if let Some(ref sp_str) = staged_str {
                let p = Path::new(sp_str);
                if p.is_file() {
                    let _ = std::fs::remove_file(p);
                }
                cleanup_staging_dir(p);
            }
            if let Some(ref it) = intent {
                let _ = sched
                    .db
                    .update_publish_intent_state(&it.intent_id, "discarded", None);
            }
            job.status = JobStatus::Listed;
            job.staged_path = None;
            job.staged_bytes = None;
            job.output_bytes = None;
            job.error_stage = None;
            job.error_message = None;
            job.status_reason = Some("Staged output discarded; ready to re-encode".to_string());
            job.updated_at = Utc::now().timestamp();
            sched.db.upsert_job(&job)?;
            Ok(job)
        }
        other => Err(format!("Unknown resolution action: {other}")),
    }
}

/// Resolves staged outputs in batch for multiple jobs.
#[allow(clippy::too_many_arguments)]
pub fn batch_resolve_staged_publish_in_scheduler(
    sched: &Scheduler,
    job_ids: &[String],
    action: &str,
    target_dir: Option<&str>,
    path_template: Option<&str>,
    regex_find: Option<&str>,
    regex_replace: Option<&str>,
    keep_original_backup: bool,
) -> Result<BatchResolveResult, String> {
    let _guard = sched.cleanup_lock.lock();
    let custom_tmpl = path_template
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let custom_regex_find = regex_find
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let custom_cfg = OutputConfig {
        mode: if action == "fault_tolerant_replace" {
            OutputMode::ReplaceOriginal
        } else {
            OutputMode::TemplateFolder
        },
        replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
        path_template: custom_tmpl.clone(),
        regex_find: custom_regex_find.clone(),
        regex_replace: regex_replace.map(str::to_string),
        ..OutputConfig::default()
    };
    if custom_regex_find.is_some() {
        apply_output_regex_to_stem("check", &custom_cfg)?;
    }

    let mut reserved: HashSet<String> = sched
        .db
        .list_all_jobs()?
        .into_iter()
        .map(|j| j.destination_path.to_ascii_lowercase())
        .collect();

    let total = job_ids.len();
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut results = Vec::with_capacity(total);

    for jid in job_ids {
        let Some(job) = sched.db.get_job(jid)? else {
            failed += 1;
            results.push(BatchResolveItemResult {
                job_id: jid.clone(),
                ok: false,
                destination_path: None,
                error: Some("Job not found".to_string()),
            });
            continue;
        };

        reserved.remove(&job.destination_path.to_ascii_lowercase());
        let computed_target =
            if custom_tmpl.is_some() || custom_regex_find.is_some() || target_dir.is_some() {
                let src_p = Path::new(&job.source_path);
                let dest_root = target_dir
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        src_p
                            .parent()
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf()
                    });
                let rel_p = if target_dir.is_some() && custom_tmpl.is_none() {
                    src_p
                        .file_name()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from(&job.source_rel_path))
                } else {
                    PathBuf::from(&job.source_rel_path)
                };
                match resolve_destination_path_with_config(
                    src_p,
                    &rel_p,
                    &dest_root,
                    &job.recipe,
                    &custom_cfg,
                    &mut reserved,
                ) {
                    Ok(p) => Some(p.to_string_lossy().to_string()),
                    Err(e) => {
                        failed += 1;
                        results.push(BatchResolveItemResult {
                            job_id: jid.clone(),
                            ok: false,
                            destination_path: None,
                            error: Some(e),
                        });
                        continue;
                    }
                }
            } else {
                None
            };

        match execute_single_job_resolution(
            sched,
            jid,
            action,
            computed_target.as_deref(),
            keep_original_backup,
        ) {
            Ok(updated_job) => {
                succeeded += 1;
                results.push(BatchResolveItemResult {
                    job_id: jid.clone(),
                    ok: true,
                    destination_path: Some(updated_job.destination_path),
                    error: None,
                });
            }
            Err(e) => {
                failed += 1;
                results.push(BatchResolveItemResult {
                    job_id: jid.clone(),
                    ok: false,
                    destination_path: computed_target,
                    error: Some(e),
                });
            }
        }
    }

    sched.emit_snapshot_changed();
    Ok(BatchResolveResult {
        total,
        succeeded,
        failed,
        results,
    })
}

/// Replaces the original source file with the verified completed output file for one job.
pub fn replace_original_with_completed_output_in_db(
    db: &Database,
    job_id: &str,
) -> Result<JobRecord, String> {
    let mut job = db
        .get_job(job_id)?
        .ok_or_else(|| "Job not found.".to_string())?;
    if job.status != JobStatus::Completed {
        return Err("Only completed jobs can replace the original file.".to_string());
    }
    let src_p = PathBuf::from(&job.source_path);
    let cur_out_p = PathBuf::from(&job.destination_path);
    if src_p == cur_out_p {
        return Err("This output has already replaced the original file.".to_string());
    }
    if !src_p.is_file() {
        return Err(format!(
            "Original source file not found: {}",
            src_p.display()
        ));
    }
    if !cur_out_p.is_file() {
        return Err(format!(
            "Completed output file not found: {}",
            cur_out_p.display()
        ));
    }
    if is_file_protected(db, Some(&src_p), job.source_fingerprint.as_ref())? {
        return Err("Original source file is protected and cannot be replaced.".to_string());
    }
    let all_jobs = db.list_all_jobs()?;
    if let Some(reason) = find_blocking_job_reference(
        &all_jobs,
        Some(&job.id),
        None,
        &src_p,
        job.source_fingerprint.as_ref(),
        false,
        None,
    ) {
        return Err(reason);
    }

    let out_bytes = std::fs::metadata(&cur_out_p)
        .map(|m| m.len())
        .map_err(|e| format!("Failed inspecting completed output: {e}"))?;
    let src_dir = src_p
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let src_stem = src_p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "video".to_string());
    let replace_dest = src_dir.join(format!("{src_stem}.{}", job.recipe.container.ext()));
    if replace_dest != src_p && replace_dest.exists() {
        return Err(format!(
            "Target replacement path '{}' already exists on disk.",
            replace_dest.display()
        ));
    }

    let prefer_trash = matches!(destination_capabilities(&replace_dest), Ok(c) if c.supports_trash);
    let src_fp_fallback = job
        .source_fingerprint
        .clone()
        .or_else(|| capture_file_identity(&src_p).ok());
    fault_tolerant_replace_file(
        &cur_out_p,
        &src_p,
        &replace_dest,
        out_bytes,
        src_fp_fallback.as_ref(),
        prefer_trash,
        false,
    )?;

    let now = Utc::now().timestamp();
    let new_dest_str = replace_dest.to_string_lossy().to_string();
    let new_out_fp = capture_file_identity_with_blake3(&replace_dest).ok();
    let replaced_name = replace_dest
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string());

    // The selected output is now the current source too. Rebinding this row keeps
    // all variants grouped under the current on-disk file without requiring a rescan.
    job.source_path = new_dest_str.clone();
    job.source_rel_path = match Path::new(&job.source_rel_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        Some(parent) => parent
            .join(replaced_name.as_deref().unwrap_or("video"))
            .to_string_lossy()
            .replace('\\', "/"),
        None => replaced_name.clone().unwrap_or_else(|| "video".to_string()),
    };
    job.source_fingerprint = new_out_fp.clone();
    job.destination_path = new_dest_str.clone();
    job.output_mode = OutputMode::ReplaceOriginal;
    job.cleanup_outcome = CleanupOutcome::Trashed;
    job.cleanup_error = None;
    job.probe = None;
    job.plan = None;
    job.output_bytes = Some(out_bytes);
    job.output_fingerprint = new_out_fp.clone();
    job.status_reason = Some(format!(
        "Replaced {} with {}",
        src_p.display(),
        replace_dest.display()
    ));
    job.updated_at = now;
    db.upsert_job(&job)?;

    // Keep sibling rows in other tabs synced to the selected replacement file
    // (including completed variants and retryable terminal rows).
    let norm_src = crate::catalog::normalize_display_path(&src_p);
    for mut sibling in all_jobs {
        if sibling.id != job.id
            && !matches!(
                sibling.status,
                JobStatus::Queued
                    | JobStatus::Probing
                    | JobStatus::Ready
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            )
            && crate::cleanup::job_references_same_source(
                &sibling,
                &norm_src,
                src_fp_fallback.as_ref(),
            )
        {
            sibling.source_path = new_dest_str.clone();
            if let Some(ref new_name) = replaced_name {
                let rel_p = Path::new(&sibling.source_rel_path);
                sibling.source_rel_path = match rel_p.parent().filter(|p| !p.as_os_str().is_empty())
                {
                    Some(parent) => parent.join(new_name).to_string_lossy().replace('\\', "/"),
                    None => new_name.to_string(),
                };
            }
            if sibling.status != JobStatus::Completed {
                sibling.input_bytes = out_bytes;
            }
            sibling.source_fingerprint = new_out_fp.clone();
            sibling.probe = None;
            sibling.plan = None;
            sibling.updated_at = now;
            db.upsert_job(&sibling)?;
        }
    }

    if let Some(fp) = new_out_fp.as_ref() {
        if let Err(error) =
            crate::catalog::rebind_replaced_catalog_location(db, &src_p, &replace_dest, fp)
        {
            job.status_reason = Some(format!(
                "Replaced original at {}; library reference update failed: {error}",
                replace_dest.display()
            ));
            db.upsert_job(&job)?;
        }
    }

    // Preview and thumbnail entries are keyed to the old source path and file
    // identity. Drop that owner reference so the next view resolves the new file.
    crate::cache::purge_owner(db, "source", &src_p.to_string_lossy());

    Ok(job)
}

pub type BatchJobOutcomes = Vec<(String, Result<String, String>)>;

/// Moves original files to recoverable OS Trash for selected completed jobs after protection checks.
pub fn trash_selected_originals_in_scheduler(
    sched: &Scheduler,
    job_ids: &[String],
    allow_permanent_delete: bool,
) -> Result<BatchJobOutcomes, String> {
    let _guard = sched.cleanup_lock.lock();
    let ffmpeg_opt = ffmpeg_from_scheduler(sched);
    let mut results = Vec::with_capacity(job_ids.len());

    for jid in job_ids {
        let Some(job) = sched.db.get_job(jid)? else {
            results.push((jid.clone(), Err("Job record not found.".to_string())));
            continue;
        };
        let src_p = Path::new(&job.source_path);
        match is_file_protected(&sched.db, Some(src_p), job.source_fingerprint.as_ref()) {
            Ok(true) => {
                results.push((
                    jid.clone(),
                    Err(
                        "Protected source — original is locked against cleanup across tabs."
                            .to_string(),
                    ),
                ));
                continue;
            }
            Ok(false) => {}
            Err(e) => {
                results.push((
                    jid.clone(),
                    Err(format!(
                        "Cannot verify protection state ({e}); kept safely."
                    )),
                ));
                continue;
            }
        }
        let res = execute_cleanup_for_job_with_options(
            &sched.db,
            ffmpeg_opt.as_deref(),
            jid,
            false,
            allow_permanent_delete,
        )
        .map(|_| "Deleted original".to_string());
        results.push((jid.clone(), res));
    }

    sched.emit_snapshot_changed();
    Ok(results)
}

/// Verifies both retained original and published output fingerprints before removing the output file.
pub fn revert_single_job_in_db(db: &Database, job_id: &str) -> Result<String, String> {
    let mut job = db
        .get_job(job_id)?
        .ok_or_else(|| "Job record not found.".to_string())?;
    if job.cleanup_outcome == CleanupOutcome::Trashed {
        return Err("Original was already deleted/trashed; cannot switch back.".to_string());
    }
    let src_p = Path::new(&job.source_path);
    let dst_p = Path::new(&job.destination_path);
    if !src_p.is_file() {
        return Err(
            "Original source file is missing on disk; keeping encoded file safely.".to_string(),
        );
    }
    if src_p == dst_p {
        return Err(
            "Original and destination paths are identical; refusing to remove file.".to_string(),
        );
    }
    if let (Ok(sc), Ok(dc)) = (src_p.canonicalize(), dst_p.canonicalize()) {
        if sc == dc {
            return Err(
                "Original and destination resolve to the same file; keeping file safely."
                    .to_string(),
            );
        }
    }

    let recorded_src = job.source_fingerprint.as_ref().ok_or_else(|| {
        "Missing recorded source fingerprint; refusing to remove encoded output without proof."
            .to_string()
    })?;
    let current_src = if recorded_src.full_blake3.is_some() {
        capture_file_identity_with_blake3(src_p)
    } else {
        capture_file_identity(src_p)
    }
    .map_err(|e| {
        format!("Failed verifying original source identity ({e}); keeping encoded output safely.")
    })?;

    if current_src.file_id != recorded_src.file_id
        || current_src.volume_id != recorded_src.volume_id
        || current_src.size_bytes != recorded_src.size_bytes
        || current_src.mtime_ns != recorded_src.mtime_ns
        || current_src.head_hash != recorded_src.head_hash
        || (recorded_src.full_blake3.is_some()
            && current_src.full_blake3 != recorded_src.full_blake3)
    {
        return Err(
            "Original source file changed or was replaced since import; keeping encoded output safely."
                .to_string(),
        );
    }

    if dst_p.is_file() {
        let recorded_out = job.output_fingerprint.as_ref().ok_or_else(|| {
            "Missing recorded output fingerprint; refusing to remove destination file without proof."
                .to_string()
        })?;
        let current_out = if recorded_out.full_blake3.is_some() {
            capture_file_identity_with_blake3(dst_p)
        } else {
            capture_file_identity(dst_p)
        }
        .map_err(|e| {
            format!("Failed verifying encoded output identity ({e}); refusing to remove destination file.")
        })?;

        if current_src.file_id == current_out.file_id
            && current_src.volume_id == current_out.volume_id
        {
            return Err(
                "Original and encoded file share the same file identity (hardlink/alias); keeping file safely."
                    .to_string(),
            );
        }
        if job.output_bytes.is_some() && Some(current_out.size_bytes) != job.output_bytes {
            return Err(
                "Destination file size changed since publication; refusing to delete unrelated file."
                    .to_string(),
            );
        }
        if current_out.file_id != recorded_out.file_id
            || current_out.volume_id != recorded_out.volume_id
            || current_out.size_bytes != recorded_out.size_bytes
            || current_out.mtime_ns != recorded_out.mtime_ns
            || current_out.head_hash != recorded_out.head_hash
            || (recorded_out.full_blake3.is_some()
                && current_out.full_blake3 != recorded_out.full_blake3)
        {
            return Err(
                "Destination file identity or content changed since publication; refusing to delete unrelated file."
                    .to_string(),
            );
        }
        std::fs::remove_file(dst_p)
            .map_err(|e| format!("Failed removing encoded output {}: {e}", dst_p.display()))?;
    }

    job.status = JobStatus::BelowSavingsTarget;
    job.cleanup_outcome = CleanupOutcome::Declined;
    job.cleanup_error = None;
    job.status_reason = Some("Switched back to original · encoded output removed".to_string());
    job.updated_at = Utc::now().timestamp();
    db.upsert_job(&job)?;
    Ok("Kept original & removed encoded output".to_string())
}

/// Safely deletes a job's unused encoded output file (or canceled partial staging file),
/// either moving it to OS Trash (`move_to_trash = true`) or permanently deleting it
/// (`move_to_trash = false`), while preserving the original/replaced source file.
pub fn delete_single_job_output_in_db(
    db: &Database,
    job_id: &str,
    move_to_trash: bool,
) -> Result<String, String> {
    let mut job = db
        .get_job(job_id)?
        .ok_or_else(|| "Job record not found.".to_string())?;
    if matches!(
        job.status,
        JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
    ) {
        return Err("Cannot delete output while job is actively processing.".to_string());
    }

    // Case 1: Preserved partial file from a stopped/canceled encode.
    if let Some(staged_str) = job.staged_path.clone().filter(|s| !s.trim().is_empty()) {
        let staged_p = Path::new(&staged_str);
        if staged_p.is_file() {
            if move_to_trash {
                let fp = capture_file_identity(staged_p).map_err(|e| {
                    format!("Failed inspecting partial output {}: {e}", staged_p.display())
                })?;
                move_to_recoverable_trash_verified(staged_p, &fp)?;
            } else {
                std::fs::remove_file(staged_p).map_err(|e| {
                    format!("Failed deleting partial output {}: {e}", staged_p.display())
                })?;
            }
            if let Some(parent) = staged_p.parent() {
                if parent
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.contains("ffq-staging"))
                    .unwrap_or(false)
                {
                    let _ = std::fs::remove_dir(parent);
                }
            }
        }
        job.staged_path = None;
        job.staged_bytes = None;
        job.status_reason = Some(
            if move_to_trash {
                "Stopped · partial output moved to Trash"
            } else {
                "Stopped · partial output deleted"
            }
            .to_string(),
        );
        job.updated_at = Utc::now().timestamp();
        db.upsert_job(&job)?;
        return Ok(if move_to_trash {
            "Moved partial output to Trash".to_string()
        } else {
            "Deleted partial output permanently".to_string()
        });
    }

    // Case 2: Completed job with a separate encoded output file on disk.
    if job.status != JobStatus::Completed {
        return Err("No separate encoded output file to delete for this job.".to_string());
    }
    if job.cleanup_outcome == CleanupOutcome::Trashed {
        return Err("This output already replaced the original file.".to_string());
    }
    let src_p = Path::new(&job.source_path);
    let dst_p = Path::new(&job.destination_path);
    if !src_p.is_file() {
        return Err(
            "Original/current source file is missing on disk; keeping encoded file safely."
                .to_string(),
        );
    }
    if src_p == dst_p {
        return Err("Output path matches source path; refusing to delete.".to_string());
    }
    if let (Ok(sc), Ok(dc)) = (src_p.canonicalize(), dst_p.canonicalize()) {
        if sc == dc {
            return Err(
                "Output and source resolve to the same file; refusing to delete.".to_string(),
            );
        }
    }

    let recorded_src = job.source_fingerprint.as_ref().ok_or_else(|| {
        "Missing recorded source fingerprint; refusing to remove encoded output without proof."
            .to_string()
    })?;
    let current_src = if recorded_src.full_blake3.is_some() {
        capture_file_identity_with_blake3(src_p)
    } else {
        capture_file_identity(src_p)
    }
    .map_err(|e| {
        format!("Failed verifying source identity ({e}); keeping encoded output safely.")
    })?;
    if current_src.file_id != recorded_src.file_id
        || current_src.volume_id != recorded_src.volume_id
        || current_src.size_bytes != recorded_src.size_bytes
        || current_src.mtime_ns != recorded_src.mtime_ns
        || current_src.head_hash != recorded_src.head_hash
        || (recorded_src.full_blake3.is_some()
            && current_src.full_blake3 != recorded_src.full_blake3)
    {
        return Err(
            "Source file changed since import/replacement; keeping encoded output safely."
                .to_string(),
        );
    }

    if dst_p.is_file() {
        let recorded_out = job.output_fingerprint.as_ref().ok_or_else(|| {
            "Missing recorded output fingerprint; refusing to remove destination file without proof."
                .to_string()
        })?;
        let current_out = if recorded_out.full_blake3.is_some() {
            capture_file_identity_with_blake3(dst_p)
        } else {
            capture_file_identity(dst_p)
        }
        .map_err(|e| {
            format!("Failed verifying encoded output identity ({e}); refusing to remove destination file.")
        })?;
        if current_src.file_id == current_out.file_id
            && current_src.volume_id == current_out.volume_id
        {
            return Err(
                "Source and encoded file share the same file identity; keeping file safely."
                    .to_string(),
            );
        }
        if job.output_bytes.is_some() && Some(current_out.size_bytes) != job.output_bytes {
            return Err(
                "Destination file size changed since publication; refusing to delete unrelated file."
                    .to_string(),
            );
        }
        if current_out.file_id != recorded_out.file_id
            || current_out.volume_id != recorded_out.volume_id
            || current_out.size_bytes != recorded_out.size_bytes
            || current_out.mtime_ns != recorded_out.mtime_ns
            || current_out.head_hash != recorded_out.head_hash
            || (recorded_out.full_blake3.is_some()
                && current_out.full_blake3 != recorded_out.full_blake3)
        {
            return Err(
                "Destination file identity or content changed since publication; refusing to delete unrelated file."
                    .to_string(),
            );
        }
        if move_to_trash {
            move_to_recoverable_trash_verified(dst_p, &current_out)?;
        } else {
            std::fs::remove_file(dst_p)
                .map_err(|e| format!("Failed removing encoded output {}: {e}", dst_p.display()))?;
        }
    }

    job.status = JobStatus::BelowSavingsTarget;
    job.cleanup_outcome = CleanupOutcome::Declined;
    job.cleanup_error = None;
    job.output_bytes = None;
    job.output_fingerprint = None;
    job.status_reason = Some(
        if move_to_trash {
            "Encoded output moved to Trash"
        } else {
            "Encoded output permanently deleted"
        }
        .to_string(),
    );
    job.updated_at = Utc::now().timestamp();
    db.upsert_job(&job)?;
    Ok(if move_to_trash {
        "Moved encoded output to Trash".to_string()
    } else {
        "Permanently deleted encoded output".to_string()
    })
}

/// Deletes unused encoded outputs (or canceled partial outputs) for the given jobs.
pub fn delete_job_outputs_in_scheduler(
    sched: &Scheduler,
    job_ids: &[String],
    move_to_trash: bool,
) -> Result<BatchJobOutcomes, String> {
    let _guard = sched.cleanup_lock.lock();
    let mut results = Vec::with_capacity(job_ids.len());

    for jid in job_ids {
        let res = delete_single_job_output_in_db(&sched.db, jid, move_to_trash);
        results.push((jid.clone(), res));
    }
    sched.emit_snapshot_changed();
    Ok(results)
}

/// Reverts completed jobs back to their original source files by removing the encoded output safely.
pub fn revert_jobs_to_original_in_scheduler(
    sched: &Scheduler,
    job_ids: &[String],
) -> Result<BatchJobOutcomes, String> {
    let _guard = sched.cleanup_lock.lock();
    let mut results = Vec::with_capacity(job_ids.len());

    for jid in job_ids {
        let res = revert_single_job_in_db(&sched.db, jid);
        results.push((jid.clone(), res));
    }

    sched.emit_snapshot_changed();
    Ok(results)
}

/// Evaluates whether `haystack` matches `pattern` as either a case-insensitive regex or substring.
pub fn matches_search_pattern(haystack: &str, pattern: &str, is_regex: bool) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return true;
    }
    if is_regex {
        match regex::RegexBuilder::new(trimmed)
            .case_insensitive(true)
            .build()
        {
            Ok(re) => re.is_match(haystack),
            Err(_) => false,
        }
    } else {
        haystack
            .to_ascii_lowercase()
            .contains(&trimmed.to_ascii_lowercase())
    }
}

/// Pre-compiled case-insensitive substring or regex matcher for stacked Path & Text filter rules.
pub enum CompiledSearchPattern {
    Substring(String),
    Regex(regex::Regex),
}

impl CompiledSearchPattern {
    pub fn compile(pattern: &str, is_regex: bool) -> Result<Self, String> {
        let trimmed = pattern.trim();
        if is_regex {
            regex::RegexBuilder::new(trimmed)
                .case_insensitive(true)
                .build()
                .map(Self::Regex)
                .map_err(|e| e.to_string())
        } else {
            Ok(Self::Substring(trimmed.to_ascii_lowercase()))
        }
    }

    pub fn is_match(&self, haystack: &str) -> bool {
        match self {
            Self::Substring(needle) => {
                if needle.is_empty() {
                    true
                } else {
                    haystack.to_ascii_lowercase().contains(needle.as_str())
                }
            }
            Self::Regex(re) => re.is_match(haystack),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ms_qops_{tag}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_job(db: &Database, dir: &Path, qid: &str, name: &str, status: JobStatus) -> JobRecord {
        let src = dir.join(name);
        std::fs::write(&src, b"dummy video bytes for queue ops test").unwrap();
        let dst = dir.join(format!("{name}.hevc.mkv"));
        let now = Utc::now().timestamp();
        let job = JobRecord {
            id: Uuid::new_v4().to_string(),
            queue_id: qid.to_string(),
            batch_id: Uuid::new_v4().to_string(),
            position: 0,
            source_path: src.to_string_lossy().to_string(),
            source_rel_path: name.to_string(),
            source_root: Some(dir.to_string_lossy().to_string()),
            source_fingerprint: None,
            destination_path: dst.to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status,
            status_reason: None,
            probe: Some(ProbeResult {
                format: FormatInfo {
                    format_name: "mov,mp4,m4a".to_string(),
                    format_long_name: None,
                    duration_secs: Some(10.0),
                    size_bytes: Some(34),
                    bit_rate: Some(1_000_000),
                    tags: HashMap::new(),
                },
                streams: vec![StreamInfo {
                    index: 0,
                    codec_type: "video".to_string(),
                    codec_name: "h264".to_string(),
                    codec_long_name: None,
                    profile: None,
                    width: Some(1920),
                    height: Some(1080),
                    sample_aspect_ratio: None,
                    display_aspect_ratio: None,
                    pix_fmt: Some("yuv420p".to_string()),
                    bit_depth: Some(8),
                    color_range: None,
                    color_space: None,
                    color_transfer: None,
                    color_primaries: None,
                    field_order: None,
                    r_frame_rate: Some("30/1".to_string()),
                    avg_frame_rate: Some("30/1".to_string()),
                    is_vfr: false,
                    time_base: None,
                    duration_secs: Some(10.0),
                    bit_rate: Some(1_000_000),
                    channels: None,
                    channel_layout: None,
                    sample_rate: None,
                    nb_frames: None,
                    language: None,
                    title: None,
                    rotation: None,
                    side_data_types: Vec::new(),
                    disposition: DispositionInfo::default(),
                    tags: HashMap::new(),
                }],
                chapters: Vec::new(),
            }),
            plan: None,
            input_bytes: 34,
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
            min_savings_pct: 5.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        };
        db.upsert_job(&job).unwrap();
        job
    }

    fn seed_queue(db: &Database, dir: &Path) -> QueueTab {
        let q = QueueTab {
            id: Uuid::new_v4().to_string(),
            name: "Test".to_string(),
            tab_order: 0,
            tab_type: TabType::Encode,
            profile_id: None,
            profile_name: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            priority: ProcessPriority::Background,
            recursive_import: true,
            destination_root: Some(dir.to_string_lossy().to_string()),
            output_config: OutputConfig::default(),
            keep_awake: true,
            error_policy: ErrorPolicy::Continue,
            min_savings_enabled: false,
            min_savings_pct: 15.0,
            min_savings_mb: 0.0,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            full_decode_verify: false,
            is_running: false,
            is_paused: false,
            pause_after_current: false,
            waiting_reason: None,
        };
        db.upsert_queue(&q).unwrap();
        q
    }

    #[test]
    fn enqueue_and_dequeue_round_trip() {
        let dir = temp_test_dir("enq");
        let db = Database::open(&dir).unwrap();
        let q = seed_queue(&db, &dir);

        let job = seed_job(&db, &dir, &q.id, "clip.mp4", JobStatus::Listed);
        let (resp, updated) =
            enqueue_jobs_in_db(&db, None, &q.id, std::slice::from_ref(&job.id), None).unwrap();
        assert!(resp.started);
        assert_eq!(updated.len(), 1);
        assert_eq!(
            db.get_job(&job.id).unwrap().unwrap().status,
            JobStatus::Ready
        );

        let removed = dequeue_jobs_in_db(&db, std::slice::from_ref(&job.id)).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(
            db.get_job(&job.id).unwrap().unwrap().status,
            JobStatus::Listed
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_preflight_catches_invalid_regex() {
        let dir = temp_test_dir("preflight");
        let db = Database::open(&dir).unwrap();
        let q = seed_queue(&db, &dir);

        let mut cfg = OutputConfig::default();
        cfg.regex_find = Some("([unclosed".to_string());
        let report = check_queue_preflight_in_db(&db, &q.id, Some(cfg), None).unwrap();
        assert!(!report.ok);
        assert!(report.regex_error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enqueue_skips_unprobed_job_without_plan() {
        let dir = temp_test_dir("no_plan");
        let db = Database::open(&dir).unwrap();
        let q = seed_queue(&db, &dir);

        let mut job = seed_job(&db, &dir, &q.id, "unprobed.mp4", JobStatus::Listed);
        job.probe = None;
        job.plan = None;
        db.upsert_job(&job).unwrap();

        let res = enqueue_jobs_in_db(&db, None, &q.id, std::slice::from_ref(&job.id), None);
        assert!(res.is_err());
        assert_eq!(
            db.get_job(&job.id).unwrap().unwrap().status,
            JobStatus::Listed
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn revert_verifies_source_and_output_identities_before_deleting() {
        let dir = temp_test_dir("revert_safety");
        let db = Database::open(&dir).unwrap();
        let q = seed_queue(&db, &dir);

        // 1. Valid revert removes verified output and preserves original
        let mut valid = seed_job(&db, &dir, &q.id, "valid_src.mp4", JobStatus::Completed);
        let dst1 = PathBuf::from(&valid.destination_path);
        std::fs::write(&dst1, b"verified encoded output bytes 1").unwrap();
        valid.source_fingerprint =
            Some(capture_file_identity_with_blake3(Path::new(&valid.source_path)).unwrap());
        valid.output_fingerprint = Some(capture_file_identity_with_blake3(&dst1).unwrap());
        valid.output_bytes = Some(31);
        db.upsert_job(&valid).unwrap();

        assert!(revert_single_job_in_db(&db, &valid.id).is_ok());
        assert!(Path::new(&valid.source_path).is_file());
        assert!(!dst1.exists());
        assert_eq!(
            db.get_job(&valid.id).unwrap().unwrap().status,
            JobStatus::BelowSavingsTarget
        );

        // 2. Same-size unrelated file at output path must NOT be deleted
        let mut swapped_out = seed_job(&db, &dir, &q.id, "swap_out_src.mp4", JobStatus::Completed);
        let dst2 = PathBuf::from(&swapped_out.destination_path);
        std::fs::write(&dst2, b"original encoded bytes 12345678").unwrap();
        swapped_out.source_fingerprint =
            Some(capture_file_identity_with_blake3(Path::new(&swapped_out.source_path)).unwrap());
        swapped_out.output_fingerprint = Some(capture_file_identity_with_blake3(&dst2).unwrap());
        swapped_out.output_bytes = Some(31);
        db.upsert_job(&swapped_out).unwrap();
        std::fs::write(&dst2, b"UNRELATED USER FILE!!! 12345678").unwrap();

        assert!(revert_single_job_in_db(&db, &swapped_out.id).is_err());
        assert_eq!(
            std::fs::read(&dst2).unwrap(),
            b"UNRELATED USER FILE!!! 12345678"
        );

        // 3. Same-size unrelated file at source path must NOT delete genuine output
        let mut swapped_src = seed_job(&db, &dir, &q.id, "swap_src_src.mp4", JobStatus::Completed);
        let dst3 = PathBuf::from(&swapped_src.destination_path);
        std::fs::write(&dst3, b"genuine encoded output bytes 33").unwrap();
        swapped_src.source_fingerprint =
            Some(capture_file_identity_with_blake3(Path::new(&swapped_src.source_path)).unwrap());
        swapped_src.output_fingerprint = Some(capture_file_identity_with_blake3(&dst3).unwrap());
        swapped_src.output_bytes = Some(31);
        db.upsert_job(&swapped_src).unwrap();
        std::fs::write(
            Path::new(&swapped_src.source_path),
            b"REPLACED SOURCE BYTES FOR TEST!!!!",
        )
        .unwrap();

        assert!(revert_single_job_in_db(&db, &swapped_src.id).is_err());
        assert_eq!(
            std::fs::read(&dst3).unwrap(),
            b"genuine encoded output bytes 33"
        );

        // 4. Legacy job missing output_fingerprint must be rejected safely
        let mut legacy = seed_job(&db, &dir, &q.id, "legacy_src.mp4", JobStatus::Completed);
        let dst4 = PathBuf::from(&legacy.destination_path);
        std::fs::write(&dst4, b"legacy output bytes preserved").unwrap();
        legacy.source_fingerprint =
            Some(capture_file_identity(Path::new(&legacy.source_path)).unwrap());
        legacy.output_fingerprint = None;
        db.upsert_job(&legacy).unwrap();

        assert!(revert_single_job_in_db(&db, &legacy.id).is_err());
        assert_eq!(
            std::fs::read(&dst4).unwrap(),
            b"legacy output bytes preserved"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enqueue_selected_job_not_blocked_by_unselected_aliased_ready_job() {
        let db = Database::in_memory().unwrap();
        let q = db.list_queues().unwrap().remove(0);
        let dir = std::env::temp_dir().join(format!("ms_preflight_sel_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Both jobs start as Ready with placeholder destination_path == source_path (matching GPUI import)
        let mut unselected = seed_job(&db, &dir, &q.id, "unselected.wmv", JobStatus::Ready);
        unselected.destination_path = unselected.source_path.clone();
        unselected.output_mode = OutputMode::TemplateFolder;
        db.upsert_job(&unselected).unwrap();

        let mut selected = seed_job(&db, &dir, &q.id, "selected.mp4", JobStatus::Ready);
        selected.destination_path = selected.source_path.clone();
        selected.output_mode = OutputMode::TemplateFolder;
        db.upsert_job(&selected).unwrap();

        let (resp, updated_ids) = enqueue_jobs_in_db(
            &db,
            None,
            &q.id,
            std::slice::from_ref(&selected.id),
            Some(true),
        )
        .expect("enqueue of selected job must not be blocked by unselected aliased job");
        assert!(resp.started);
        assert!(updated_ids.contains(&selected.id));

        // Selected job got a real non-aliasing output path
        let sel_after = db.get_job(&selected.id).unwrap().unwrap();
        assert_ne!(sel_after.destination_path, sel_after.source_path);
        assert!(sel_after.destination_path.ends_with(".hevc.mkv"));

        // Unselected Ready job was also healed so scheduler will not trip on it
        let unsel_after = db.get_job(&unselected.id).unwrap().unwrap();
        assert_ne!(unsel_after.destination_path, unsel_after.source_path);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repair_aliased_destinations_handles_template_and_replace_modes() {
        let db = Database::in_memory().unwrap();
        let mut q = db.list_queues().unwrap().remove(0);
        let dir = std::env::temp_dir().join(format!("ms_preflight_rep_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. TemplateFolder mode repairs placeholder destination_path == source_path
        let mut j1 = seed_job(&db, &dir, &q.id, "clip_a.mp4", JobStatus::Ready);
        j1.destination_path = j1.source_path.clone();
        j1.output_mode = OutputMode::TemplateFolder;
        db.upsert_job(&j1).unwrap();

        let mut jobs = vec![j1.clone()];
        assert!(repair_aliased_template_destinations(&db, &q, &mut jobs).unwrap());
        assert_ne!(jobs[0].destination_path, jobs[0].source_path);
        assert!(validate_preflight_before_run(&q, &[&jobs[0]]).is_ok());

        // 2. ReplaceOriginal mode syncs stale TemplateFolder output_mode instead of failing preflight
        q.output_config.mode = OutputMode::ReplaceOriginal;
        db.upsert_queue(&q).unwrap();
        let mut j2 = seed_job(&db, &dir, &q.id, "clip_b.mp4", JobStatus::Ready);
        j2.destination_path = j2.source_path.clone();
        j2.output_mode = OutputMode::TemplateFolder;
        db.upsert_job(&j2).unwrap();

        let mut jobs2 = vec![j2.clone()];
        assert!(repair_aliased_template_destinations(&db, &q, &mut jobs2).unwrap());
        assert_eq!(jobs2[0].output_mode, OutputMode::ReplaceOriginal);
        assert!(validate_preflight_before_run(&q, &[&jobs2[0]]).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enqueue_clones_running_and_reconfigured_queued_jobs_without_disturbing_originals() {
        let dir = temp_test_dir("requeue_running");
        let db = Database::open(&dir).unwrap();
        let mut q = seed_queue(&db, &dir);

        let running = seed_job(&db, &dir, &q.id, "active.mp4", JobStatus::Encoding);
        let queued = seed_job(&db, &dir, &q.id, "waiting.mp4", JobStatus::Queued);

        // Switch queue setup to AV1 before re-adding the running and queued items.
        q.recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Av1,
            ContainerFormat::Mkv,
        );
        db.upsert_queue(&q).unwrap();

        let (resp, new_ids) = enqueue_jobs_in_db(
            &db,
            None,
            &q.id,
            &[running.id.clone(), queued.id.clone()],
            Some(true),
        )
        .expect("running and reconfigured queued jobs must be clone-enqueued");
        assert!(resp.started);
        assert_eq!(new_ids.len(), 2);
        assert!(!new_ids.contains(&running.id));
        assert!(!new_ids.contains(&queued.id));

        // Originals remain intact with their running/queued states and original HEVC recipe.
        let running_after = db.get_job(&running.id).unwrap().unwrap();
        assert_eq!(running_after.status, JobStatus::Encoding);
        assert_eq!(running_after.recipe.codec, VideoCodec::Hevc);

        let queued_after = db.get_job(&queued.id).unwrap().unwrap();
        assert_eq!(queued_after.status, JobStatus::Queued);
        assert_eq!(queued_after.recipe.codec, VideoCodec::Hevc);

        // Cloned jobs are Ready with the new AV1 recipe and distinct non-colliding destinations.
        for new_id in &new_ids {
            let cloned = db.get_job(new_id).unwrap().unwrap();
            assert_eq!(cloned.status, JobStatus::Ready);
            assert_eq!(cloned.recipe.codec, VideoCodec::Av1);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enqueue_allows_readding_interrupted_job_with_stale_artifacts_and_different_recipe() {
        let dir = temp_test_dir("requeue_interrupted");
        let db = Database::open(&dir).unwrap();
        let mut q = seed_queue(&db, &dir);

        let mut interrupted = seed_job(&db, &dir, &q.id, "interrupted.mp4", JobStatus::Interrupted);
        interrupted.status_reason = Some("Interrupted by previous exit".to_string());
        interrupted.error_stage = Some("encoding".to_string());
        interrupted.error_message = Some("Interrupted earlier".to_string());
        interrupted.staged_path = Some("/tmp/stale_part.ffq-part".to_string());
        interrupted.staged_bytes = Some(1234);
        interrupted.current_attempt_id = Some("old-attempt".to_string());
        interrupted.compat_overrides.allow_deinterlace = true;
        db.upsert_job(&interrupted).unwrap();

        q.recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Av1,
            ContainerFormat::Mkv,
        );
        db.upsert_queue(&q).unwrap();

        let (resp, updated_ids) = enqueue_jobs_in_db(
            &db,
            None,
            &q.id,
            std::slice::from_ref(&interrupted.id),
            Some(true),
        )
        .expect("interrupted video must always be re-addable to Queue");
        assert!(resp.started);
        assert_eq!(updated_ids, vec![interrupted.id.clone()]);

        let after = db.get_job(&interrupted.id).unwrap().unwrap();
        assert_eq!(after.status, JobStatus::Ready);
        assert_eq!(after.recipe.codec, VideoCodec::Av1);
        assert!(after.error_message.is_none());
        assert!(after.staged_path.is_none());
        assert!(after.current_attempt_id.is_none());
        assert!(!after.compat_overrides.allow_deinterlace);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_replace_variants_get_distinct_comparison_outputs() {
        let dir = temp_test_dir("auto_replace_variant_outputs");
        let db = Database::open(&dir).unwrap();
        let mut q = seed_queue(&db, &dir);
        q.output_config.mode = OutputMode::ReplaceOriginal;
        q.output_config.replace_behavior = ReplaceBehavior::AutoDeleteOriginal;
        q.destination_root = Some(dir.to_string_lossy().to_string());

        let mut first = seed_job(&db, &dir, &q.id, "sample.mp4", JobStatus::Ready);
        first.output_mode = OutputMode::ReplaceOriginal;
        first.replace_behavior = ReplaceBehavior::AutoDeleteOriginal;
        first.destination_path = first.source_path.clone();
        first.recipe.preset_name = Some("Compact HEVC".to_string());

        let mut second = first.clone();
        second.id = Uuid::new_v4().to_string();
        second.position += 1;
        second.recipe.effort = "slow".to_string();
        second.recipe.preset_name = Some("Archive HEVC".to_string());

        let mut variants = [first, second];
        let mut reserved = HashSet::from([variants[0].source_path.to_ascii_lowercase()]);
        let changed = keep_pending_variants_for_comparison(&q, &mut variants, &mut reserved);
        assert_eq!(changed.len(), 2);
        // Verify the helper generates separate names from each recipe identity.
        assert_ne!(variants[0].destination_path, variants[1].destination_path);
        assert!(variants.iter().all(|job| job.output_mode == OutputMode::TemplateFolder));
        assert!(variants.iter().any(|job| job.destination_path.contains("compact-hevc")));
        assert!(variants.iter().any(|job| job.destination_path.contains("archive-hevc")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_original_succeeds_with_listed_sibling_and_syncs_it() {
        let dir = temp_test_dir("replace_with_listed_sibling");
        let db = Database::open(&dir).unwrap();
        let q1 = seed_queue(&db, &dir);
        let q2 = seed_queue(&db, &dir);

        let src = dir.join("sample.mp4");
        let out = dir.join("encoded").join("sample.compressed.mkv");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        std::fs::write(&src, b"original-mp4-bytes").unwrap();
        std::fs::write(&out, b"compressed-mkv-bytes-longer").unwrap();
        let src_fp = crate::platform::capture_file_identity(&src).unwrap();
        let out_fp = crate::platform::capture_file_identity_with_blake3(&out).unwrap();

        let mut completed = seed_job(&db, &dir, &q1.id, "sample.mp4", JobStatus::Completed);
        completed.source_fingerprint = Some(src_fp.clone());
        completed.destination_path = out.to_string_lossy().to_string();
        completed.output_bytes = Some(27);
        completed.output_fingerprint = Some(out_fp);
        db.upsert_job(&completed).unwrap();

        let mut listed_sibling = seed_job(&db, &dir, &q2.id, "sample.mp4", JobStatus::Listed);
        listed_sibling.source_rel_path = "sub/sample.mp4".to_string();
        listed_sibling.source_fingerprint = Some(src_fp.clone());
        db.upsert_job(&listed_sibling).unwrap();

        let mut completed_sibling = seed_job(&db, &dir, &q1.id, "sample.mp4", JobStatus::Completed);
        completed_sibling.source_fingerprint = Some(src_fp);
        completed_sibling.destination_path = dir
            .join("encoded/sample.av1.mp4")
            .to_string_lossy()
            .to_string();
        db.upsert_job(&completed_sibling).unwrap();

        let updated = replace_original_with_completed_output_in_db(&db, &completed.id)
            .expect("passive and completed sibling variants must not block replace");
        let expected_dest = dir.join("sample.mkv");
        assert_eq!(
            updated.destination_path,
            expected_dest.to_string_lossy().as_ref()
        );
        assert!(
            expected_dest.is_file(),
            "replaced file should exist at sample.mkv"
        );
        assert!(
            !src.exists(),
            "old sample.mp4 source should be removed/trashed"
        );

        let synced = db.get_job(&listed_sibling.id).unwrap().unwrap();
        assert_eq!(synced.source_path, expected_dest.to_string_lossy().as_ref());
        assert_eq!(synced.source_rel_path, "sub/sample.mkv");
        assert_eq!(synced.input_bytes, 27);

        let synced_variant = db.get_job(&completed_sibling.id).unwrap().unwrap();
        assert_eq!(synced_variant.status, JobStatus::Completed);
        assert_eq!(
            synced_variant.source_path,
            expected_dest.to_string_lossy().as_ref()
        );
        assert_eq!(
            synced_variant.input_bytes, 34,
            "historical input size stays tied to this encode"
        );
        let replaced_job = db.get_job(&completed.id).unwrap().unwrap();
        assert_eq!(
            replaced_job.source_path,
            expected_dest.to_string_lossy().as_ref()
        );
        assert_eq!(
            replaced_job.input_bytes, 34,
            "replacement must preserve savings metrics"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_job_with_preset_switches_recipe_from_saved_preset_and_profile() {
        let dir = temp_test_dir("retry_with_preset");
        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let q = seed_queue(&db, &dir);

        let mut alt_recipe = EncodeRecipe::archive_balanced_default();
        alt_recipe.codec = VideoCodec::Hevc;
        alt_recipe.crf = 28;
        alt_recipe.container = ContainerFormat::Mp4;
        let saved_preset = db.save_named_preset("Compact HEVC", &alt_recipe).unwrap();

        let mut alt_profile_recipe = EncodeRecipe::archive_balanced_default();
        alt_profile_recipe.codec = VideoCodec::Av1;
        alt_profile_recipe.crf = 34;
        alt_profile_recipe.container = ContainerFormat::Mkv;
        let saved_profile = Profile {
            id: "prof-compact-av1".to_string(),
            name: "Ultra AV1".to_string(),
            recipe: alt_profile_recipe,
            priority: q.priority,
            recursive_import: true,
            destination_root: q.destination_root.clone(),
            output_config: q.output_config.clone(),
            keep_awake: q.keep_awake,
            error_policy: q.error_policy,
            min_savings_enabled: false,
            min_savings_pct: 10.0,
            min_savings_mb: 0.0,
            cleanup_policy: q.cleanup_policy,
            full_decode_verify: false,
            created_at: 0,
            updated_at: 0,
        };
        db.save_profile(&saved_profile).unwrap();

        // 1) BelowSavingsTarget keeps existing row + inserts a new job directly underneath (position + 1)
        let mut larger_job = seed_job(&db, &dir, &q.id, "clip1.mp4", JobStatus::BelowSavingsTarget);
        larger_job.output_bytes = Some(99_999);
        db.upsert_job(&larger_job).unwrap();
        let mut trailing_job = seed_job(&db, &dir, &q.id, "clip2.mp4", JobStatus::Encoding);
        trailing_job.position = larger_job.position + 1;
        trailing_job.created_at = larger_job.created_at + 1;
        db.upsert_job(&trailing_job).unwrap();
        let orig_pos1 = larger_job.position;

        let retried1 = retry_job_with_preset_in_scheduler(
            &sched,
            &larger_job.id,
            &saved_preset.id,
            Some("preset"),
        )
        .expect("retry below-savings with named preset");
        assert_ne!(retried1.id, larger_job.id);
        assert_eq!(retried1.position, orig_pos1 + 1);
        assert_eq!(retried1.status, JobStatus::Ready);
        assert_eq!(retried1.recipe.codec, VideoCodec::Hevc);
        assert_eq!(retried1.recipe.crf, 28);
        assert_eq!(retried1.recipe.container, ContainerFormat::Mp4);
        assert!(retried1.destination_path.ends_with(".mp4"));
        assert!(retried1.output_bytes.is_none());
        // Original job remains intact, trailing job shifted down by 1
        let orig_after = db.get_job(&larger_job.id).unwrap().unwrap();
        assert_eq!(orig_after.output_bytes, Some(99_999));
        let trailing_after = db.get_job(&trailing_job.id).unwrap().unwrap();
        assert_eq!(trailing_after.position, retried1.position + 1);

        // 2) Active Encoding job cancels safely & inserts a fresh attempt directly underneath
        let retried2 = retry_job_with_preset_in_scheduler(
            &sched,
            &trailing_job.id,
            &saved_profile.id,
            Some("profile"),
        )
        .expect("retry active job with workflow profile");
        assert_ne!(retried2.id, trailing_job.id);
        assert_eq!(retried2.position, trailing_after.position + 1);
        assert_eq!(retried2.status, JobStatus::Ready);
        assert_eq!(retried2.recipe.codec, VideoCodec::Av1);
        assert_eq!(retried2.recipe.crf, 34);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
