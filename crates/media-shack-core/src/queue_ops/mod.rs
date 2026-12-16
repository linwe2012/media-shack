pub mod copy_review;
mod enqueue;
mod file_ops;
mod mutations;
mod removal_progress;
pub use removal_progress::OutputRemovalProgress;
pub(crate) use file_ops::{staged_output_info, staged_path_for_reveal, BatchPublishDestination};
pub(crate) use enqueue::{dequeue_jobs_with_progress_in_db, enqueue_jobs_in_db_with_start};
pub(crate) use removal_progress::RemovalTracker;
pub(crate) use file_ops::{
    delete_single_job_output_with_progress, replace_original_with_progress, replace_selected_output_with_progress,
    revert_single_job_with_progress,
};
#[cfg(test)]
mod tests;

pub use enqueue::{
    check_queue_preflight_in_db, dequeue_jobs_in_db, dequeue_jobs_with_cleanup_in_db,
    enqueue_jobs_in_db, validate_preflight_before_run,
};
pub use file_ops::{
    batch_resolve_staged_publish_in_scheduler, build_staged_output_info,
    delete_job_outputs_in_scheduler, delete_job_sources_in_scheduler,
    delete_single_job_output_in_db, delete_single_job_output_in_db_with_review,
    execute_single_job_resolution, rename_job_source_in_scheduler,
    replace_original_with_completed_output_in_db,
    replace_original_with_completed_output_in_db_with_options,
    replace_original_with_completed_output_in_db_with_backup_options,
    replace_original_with_completed_output_in_db_with_probe,
    replace_original_with_completed_output_in_db_with_review,
    revert_jobs_to_original_in_scheduler, revert_single_job_in_db,
    revert_single_job_in_db_with_review, trash_selected_originals_in_scheduler, BatchJobOutcomes,
};
pub use mutations::{
    check_close_status_in_scheduler, requeue_job_with_recipe_in_scheduler, resume_job_in_scheduler,
    resume_pending_probes_in_scheduler, retry_job_with_preset_in_scheduler,
    retry_jobs_in_scheduler, retry_jobs_tolerant_in_scheduler, start_all_ready_queues_in_scheduler,
    start_queue_in_scheduler, stop_all_queue_jobs_in_scheduler, stop_all_queues_for_quit,
    stop_job_in_scheduler, suspend_job_in_scheduler, suspended_job_count_in_scheduler,
    update_pending_job_in_scheduler,
};

use crate::models::*;
use crate::planner::{
    build_track_plan, derive_destination_root_from_job, probe_file,
    resolve_destination_path_with_config,
};
use crate::platform::disk_space_for_path;
use crate::scheduler::Scheduler;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct PendingJobPatch {
    pub recipe: Option<EncodeRecipe>,
    pub compat_overrides: Option<CompatOverrides>,
    pub destination_path: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StartQueueResponse {
    /// This action explicitly started the queue. Enqueue-only can accept jobs
    /// without starting a stopped queue or changing a running queue's state.
    pub started: bool,
    pub requires_cleanup_consent: bool,
    pub consent_batch_id: Option<String>,
    pub consent_jobs: Vec<JobRecord>,
    pub consent_total_bytes: u64,
    pub destination_root: Option<String>,
    /// IDs from the request, not the newly-created IDs of cloned variants.
    /// Empty until the user has confirmed any required cleanup consent.
    #[serde(default)]
    pub accepted_input_ids: Vec<String>,
    /// Aligned one-to-one with skipped_errors, including preflight failures.
    #[serde(default)]
    pub skipped_input_ids: Vec<String>,
    #[serde(default)]
    pub skipped_errors: Vec<String>,
}

/// Bind a cleanup prompt to exactly the proposed inputs, not to whatever
/// happens to be waiting after the user clicks Confirm. A cloned variant gets
/// a different UUID on every planning pass, so bind its original selection ID
/// and source identity instead. The database still creates a fresh consent UUID.
fn cleanup_review_token<'a>(
    action: &str,
    queue: &QueueTab,
    inputs: impl Iterator<Item = (&'a str, &'a JobRecord)>,
    reviewed: Option<&str>,
) -> Result<Option<String>, String> {
    let mut entries = Vec::new();
    for (input_id, job) in inputs {
        if reviewed.is_some() && job.source_fingerprint.is_none() {
            return Err("Missing source identity. Re-scan or keep the originals.".to_string());
        }
        let bytes = serde_json::to_vec(&(
            input_id, input_id != job.id, &job.queue_id, &job.source_path,
            &job.source_fingerprint, job.input_bytes, &job.recipe, &job.compat_overrides,
            job.output_mode, job.replace_behavior,
        )).map_err(|e| e.to_string())?;
        entries.push(*blake3::hash(&bytes).as_bytes());
    }
    if entries.is_empty() && reviewed.is_none() {
        return Ok(None);
    }
    entries.sort_unstable();
    let scope = serde_json::to_vec(&(
        "queue-cleanup-v1", action, &queue.id, &queue.destination_root,
        &queue.output_config, queue.cleanup_policy, queue.full_decode_verify,
    )).map_err(|e| e.to_string())?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(&scope);
    for entry in &entries {
        hasher.update(entry);
    }
    let token = hasher.finalize().to_hex().to_string();
    match reviewed {
        None => Ok(Some(token)),
        Some(prior) if !entries.is_empty() && token == prior => Ok(None),
        Some(_) => Err("Queue or source files changed. Review automatic cleanup again.".to_string()),
    }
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

pub(super) fn ffprobe_from_scheduler(sched: &Scheduler) -> Option<PathBuf> {
    sched
        .ensure_valid_tool_capabilities()
        .map(|c| PathBuf::from(&c.ffprobe_path))
}

pub(super) fn ffmpeg_from_scheduler(sched: &Scheduler) -> Option<PathBuf> {
    sched
        .ensure_valid_tool_capabilities()
        .map(|c| PathBuf::from(&c.ffmpeg_path))
}

pub(super) fn clear_stale_job_attempt_state(job: &mut JobRecord, clear_compat: bool) {
    if clear_compat {
        // Preserve source-video compatibility approvals (deinterlace, pixel-format convert,
        // HDR handling, selected video stream) because the underlying source media is unchanged;
        // only reset container-specific MP4 fallback overrides when re-queuing with a new recipe.
        job.compat_overrides.allow_mp4_audio_aac_fallback = false;
        job.compat_overrides.allow_mp4_sub_mov_text_fallback = false;
        job.compat_overrides.omit_incompatible_tracks = false;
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

pub(super) fn apply_config_and_recipe_to_job(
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

