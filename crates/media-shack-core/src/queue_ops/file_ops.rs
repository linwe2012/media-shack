#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use super::{
    ffmpeg_from_scheduler, BatchResolveItemResult, BatchResolveResult,
    RemovalTracker,
};
use crate::cleanup::{
    execute_cleanup_for_job_with_options, find_blocking_job_reference, is_file_protected,
};
use crate::db::Database;
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, derive_destination_root_from_job,
    resolve_destination_path_with_config,
};
use crate::platform::common::{followed_file_id, FileStatIdentity};
use crate::platform::{
    capture_file_identity, capture_file_stat_identity,
    capture_file_identity_with_sampled_blake3, destination_capabilities,
    move_to_recoverable_trash_verified, publish_staged_file,
    PublishOutcome,
};
use crate::scheduler::Scheduler;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

fn recorded_staged_path(
    job: &JobRecord,
    intent: Option<&crate::db::PublishIntentRecord>,
) -> Option<String> {
    intent.filter(|it| it.unresolved() && it.matches_job_attempt(job))
        .map(|it| it.staged_path.clone())
        .or_else(|| job.staged_path.clone())
}

/// Returns staging, destination capability, and publish-intent details for a job.
pub fn build_staged_output_info(db: &Database, job_id: &str) -> Result<StagedOutputInfo, String> {
    staged_output_info(db, job_id, true)
}

/// Comparison and Reveal do not publish files, require writable volumes,
/// or use OS Trash. Do not run destination capability probes for them.
pub(crate) fn staged_output_info(
    db: &Database,
    job_id: &str,
    for_resolution: bool,
) -> Result<StagedOutputInfo, String> {
    let job = db.get_job(job_id)?.ok_or("Job not found")?;
    let intent = db.get_latest_publish_intent_for_job(job_id)?;
    let staged_path = recorded_staged_path(&job, intent.as_ref());
    let staged_meta = staged_path
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok())
        .filter(|meta| meta.is_file());
    let staged_exists = staged_meta.is_some();
    let staged_bytes = staged_meta.as_ref().map(std::fs::Metadata::len)
        .or(job.staged_bytes)
        .or_else(|| intent.as_ref().map(|i| i.staged_size))
        .unwrap_or(0);

    let dest_p = Path::new(&job.destination_path);
    let caps = for_resolution
        .then(|| destination_capabilities(dest_p.parent().unwrap_or(dest_p)).ok())
        .flatten();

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

/// Reveal needs only the recorded path; leave disk access to the caller's
/// file-manager path check, not to comparison/publication preflight.
pub(crate) fn staged_path_for_reveal(db: &Database, job_id: &str) -> Result<Option<String>, String> {
    let job = db.get_job(job_id)?.ok_or("Job not found")?;
    let intent = db.get_latest_publish_intent_for_job(job_id)?;
    Ok(recorded_staged_path(&job, intent.as_ref()))
}

fn cleanup_staging_dir(staged_p: &Path) {
    // An attempt directory may contain unrelated files. Never recurse, even
    // when a parent name happens to contain the app's staging prefix.
    if let Some(dir) = staged_p.parent().filter(|dir| {
        dir.file_name().is_some_and(|name| name == ".ffq-staging")
            || dir.parent().and_then(Path::file_name).is_some_and(|name| name == ".ffq-staging")
    }) {
        match std::fs::remove_dir(dir) {
            Ok(()) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                ) => {}
            Err(e) => {
                eprintln!(
                    "[media-shack] cleanup_staging_dir failed for {}: {e}",
                    dir.display()
                );
            }
        }
    }
}

fn verified_staged_file(
    job: &JobRecord,
    intent: Option<&crate::db::PublishIntentRecord>,
    path: &Path,
    check_copy: bool,
) -> Result<SourceFingerprint, String> {
    const RECOVERY: &str = "Reveal the staged output and restore the recorded file, or re-encode to a new path.";
    let receipt = intent.filter(|it| {
        it.unresolved() && it.matches_job_attempt(job) && Path::new(&it.staged_path) == path
    }).ok_or_else(|| format!("No matching staged file record for this attempt. {RECOVERY}"))?;
    let inspected = inspect_removal_target(job, path)?
        .ok_or_else(|| format!("Staged file missing at '{}'. {RECOVERY}", path.display()))?;
    let fp = if check_copy {
        // Carry a sample across the private staging move. The replacement
        // helper checks it again before changing the reviewed original.
        capture_file_identity_with_sampled_blake3(path, None, None)?
    } else {
        capture_file_identity(path)?
    };
    if !receipt.matches_staged_file(&fp) || !stat_matches_fingerprint(&inspected, &fp) {
        return Err(format!("Staged file at '{}' changed. {RECOVERY}", path.display()));
    }
    require_unchanged_removal_target(job, path, &inspected)?;
    Ok(fp)
}

// A separate save must not repurpose a missing original's name. Compare
// canonical parents as well as live file IDs, including a path containing "..".
fn reserved_original_path(candidate: &Path, source: &Path) -> bool {
    if crate::platform::paths_refer_to_same_file(candidate, source) {
        return true;
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let (Some(candidate_name), Some(source_name), Some(a), Some(b)) =
        (candidate.file_name(), source.file_name(), candidate.parent(), source.parent())
    {
        return candidate_name.eq_ignore_ascii_case(source_name)
            && crate::platform::paths_refer_to_same_file(a, b);
    }
    false
}

fn separate_output_path(
    proposed: &Path, source: &Path, encoded_extension: &str,
) -> Result<PathBuf, String> {
    let original_name = reserved_original_path(proposed, source);
    if !original_name && !crate::platform::path_exists_no_follow(proposed)? {
        return Ok(proposed.to_owned());
    }
    let stem = proposed.file_stem().ok_or("Choose a destination filename.")?.to_string_lossy();
    let ext = if original_name {
        encoded_extension
    } else {
        proposed.extension().and_then(|s| s.to_str()).unwrap_or(encoded_extension)
    };
    // Prefer readable names, then avoid thousands of round trips to a busy
    // network share. A collision is never a reason to reuse the original.
    for n in 1..=16 {
        let name = if n == 1 {
            format!("{stem}.encoded.{ext}")
        } else {
            format!("{stem}.encoded ({n}).{ext}")
        };
        let path = proposed.with_file_name(name);
        if !crate::platform::path_exists_no_follow(&path)? && !reserved_original_path(&path, source) {
            return Ok(path);
        }
    }
    let path = proposed.with_file_name(format!("{stem}.encoded-{}.{ext}", Uuid::new_v4()));
    if reserved_original_path(&path, source) {
        return Err("Choose a separate filename. The staged output was kept.".into());
    }
    // The final no-replace publication is authoritative, also for late arrivals.
    Ok(path)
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

    if action != "discard_staged"
        && (intent.as_ref().is_some_and(|it| it.state == "stopped_partial")
            || (job.status == JobStatus::Canceled && job.staged_path.is_some()))
    {
        return Err("Stopped output is incomplete. Retry encoding or delete the partial output.".into());
    }
    let exact_path_review = intent.as_ref().filter(|saved| saved.state == "awaiting_exact_path_review");
    if exact_path_review.is_some() && matches!(action, "confirm_delete_original" | "mark_completed_manual" | "fault_tolerant_replace") {
        return Err("Choose dispositions in Review Matching Copies. No original was changed.".to_string());
    }

    let staged_str = recorded_staged_path(&job, intent.as_ref());
    if exact_path_review.is_some() && action != "discard_staged" && job.status != JobStatus::NeedsAttention {
        return Err("Reused output is no longer available for review.".into());
    }
    if matches!(
        job.status,
        JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
    ) {
        return Err("Cannot resolve output while the job is processing. Stop it first.".into());
    }
    if exact_path_review.is_some() {
        job.cleanup_policy = CleanupPolicy::KeepOriginals;
        job.consent_id = None;
    }
    if action == "discard_staged" {
        let path = staged_str.as_deref().map(Path::new)
            .ok_or("No active staged file to discard. Refresh this tab.")?;
        remove_partial_output(&sched.db, &job, path, false, None)?;
        job.status = JobStatus::Listed;
        job.staged_path = None;
        job.staged_bytes = None;
        job.output_bytes = None;
        job.output_fingerprint = None;
        job.full_decode_verified = false;
        job.error_stage = None;
        job.error_message = None;
        job.status_reason = Some("Staged output discarded; ready to re-encode".to_string());
        job.updated_at = Utc::now().timestamp();
        sched.db.upsert_job(&job)?;
        return Ok(job);
    }
    // Keep Both means keep the original, even for queues with automatic
    // cleanup. Saving a reused copy elsewhere grants no deletion authority.
    if action == "keep_both" || (exact_path_review.is_some() && action == "publish_no_replace") {
        job.cleanup_policy = CleanupPolicy::KeepOriginals;
        job.consent_id = None;
    }
    let tool_caps = sched.ensure_valid_tool_capabilities();
    let ffprobe_opt = tool_caps.as_ref().map(|c| PathBuf::from(&c.ffprobe_path));
    let ffmpeg_opt = tool_caps.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path));
    let final_dest = target_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&job.destination_path));
    let full_decode_verified = job.full_decode_verified;
    let video_review = job.error_stage.as_deref() == Some("video_gap_review");
    let mut review_summary = None;
    if video_review {
        if action != "keep_both" || job.status != JobStatus::NeedsAttention {
            return Err("This video recovery requires review. Choose Keep Both or Discard; the original cannot be replaced or removed.".into());
        }
        let stage = staged_str.as_deref().map(Path::new).ok_or("Missing video review stage")?;
        let expected = intent.as_ref().ok_or("Missing video review record")?;
        let fp = capture_file_identity(stage)?;
        if expected.state != "needs_attention" || stage != Path::new(&expected.staged_path)
            || expected.staged_file_id != fp.file_id || expected.staged_volume_id != fp.volume_id
            || expected.staged_size != fp.size_bytes || expected.staged_head_hash.as_ref() != Some(&fp.head_hash)
            || job.current_attempt_id.as_ref() != Some(&expected.attempt_id)
        {
            return Err("Staged recovery changed since review. Nothing was published.".into());
        }
        let probe = ffprobe_opt.as_deref().ok_or("ffprobe is required for video review")?;
        let ffmpeg = ffmpeg_opt.as_deref().ok_or("FFmpeg is required for video review")?;
        let mut gap = None;
        let report = crate::verify::verify_with_cancel(probe, ffmpeg, Path::new(&job.source_path),
            job.probe.as_ref().ok_or("Missing source probe")?, stage, &job.recipe,
            job.plan.as_ref().ok_or("Missing track plan")?, true, None, &mut gap);
        review_summary = Some(if let Some(g) = gap.filter(|g| g.review_only) {
            crate::verify::run_full_decode_check(ffmpeg, stage)?;
            format!("Saved reviewed copy · {} Original kept.", g.message)
        } else if report.passed {
            "Saved reviewed recovery · original kept".into()
        } else {
            return Err(format!("Video recovery could not be reverified: {}", report.details));
        });
        job.cleanup_policy = CleanupPolicy::KeepOriginals;
        job.consent_id = None;
    } else if crate::verify::needs_coverage(&job)
        && job.error_stage.as_deref() != Some("verification_override")
    {
        let output = match action {
            "confirm_delete_original" | "mark_completed_manual" => &final_dest,
            _ => staged_str.as_deref().map(Path::new).filter(|p| p.is_file()).unwrap_or(&final_dest),
        };
        crate::verify::require_existing_coverage(&job, ffprobe_opt.as_deref(), output)?;
    }

    match action {
        "publish_no_replace" => {
            if reserved_original_path(&final_dest, Path::new(&job.source_path)) {
                return Err("Choose a different filename or Keep Both to save a separate copy. The staged output was kept.".into());
            }
            let staged_str =
                staged_str.ok_or_else(|| "No staged output file found to move.".to_string())?;
            let staged_p = Path::new(&staged_str);
            let out_bytes = verified_staged_file(&job, intent.as_ref(), staged_p, false)?.size_bytes;
            match publish_staged_file(staged_p, &final_dest, true) {
                PublishOutcome::Published => {
                    if let Some(ref it) = intent {
                        if let Err(e) = sched.db.update_publish_intent_state(
                            &it.intent_id,
                            "published",
                            Some(&final_dest.to_string_lossy()),
                        ) {
                            eprintln!(
                                "[media-shack] update_publish_intent_state(published) failed for {}: {e}",
                                it.intent_id
                            );
                        }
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
            if exact_path_review.is_some_and(|saved| final_dest != Path::new(&saved.final_path)) {
                return Err("Replacement destination differs from the recorded review. Use Keep Both to save elsewhere.".into());
            }
            let src_p = Path::new(&job.source_path);
            let prefer_trash = if keep_original_backup {
                false
            } else {
                match destination_capabilities(src_p) {
                    Ok(c) if c.supports_trash => true,
                    Ok(_) => {
                        return Err(format!(
                            "OS Trash is not supported on the volume for '{}'; refusing to permanently delete the original during staged replace.",
                            src_p.display()
                        ));
                    }
                    Err(e) => {
                        return Err(format!(
                            "Cannot verify OS Trash support for '{}' ({e}); original and staged output preserved.",
                            src_p.display()
                        ));
                    }
                }
            };
            let src_fp_check = verified_source_for_change(&job, src_p)?;
            if is_file_protected(&sched.db, Some(src_p), Some(&src_fp_check))? {
                return Err("Original source file is protected and cannot be replaced.".to_string());
            }
            let stage_fp = verified_staged_file(&job, intent.as_ref(), staged_p, true)?;
            let out_bytes = stage_fp.size_bytes;
            require_unchanged_source(src_p, &src_fp_check)?;
            let bak_opt = crate::platform::fault_tolerant_replace_impl(
                staged_p,
                src_p,
                &final_dest,
                out_bytes,
                Some(&src_fp_check),
                prefer_trash,
                keep_original_backup,
                Some(&stage_fp),
                None,
                exact_path_review.is_some(),
            )?;
            if let Some(ref it) = intent {
                if let Err(e) = sched.db.update_publish_intent_state(
                    &it.intent_id,
                    "published",
                    Some(&final_dest.to_string_lossy()),
                ) {
                    eprintln!(
                        "[media-shack] update_publish_intent_state(published) failed for {}: {e}",
                        it.intent_id
                    );
                }
            }
            cleanup_staging_dir(staged_p);
            let summary = if let Some(ref bak) = bak_opt {
                format!("Replaced output; original kept at {}", bak.display())
            } else {
                "Verified fault-tolerant replacement".to_string()
            };
            let saved_cleanup_policy = job.cleanup_policy;
            if keep_original_backup {
                job.cleanup_policy = CleanupPolicy::KeepOriginals;
            }
            sched.complete_published_job(
                &mut job,
                ffprobe_opt.as_deref(),
                ffmpeg_opt.as_deref(),
                &final_dest,
                out_bytes,
                full_decode_verified,
                summary.clone(),
                "",
                !keep_original_backup,
            );
            if keep_original_backup {
                job.cleanup_policy = saved_cleanup_policy;
                job.cleanup_outcome = CleanupOutcome::Kept;
                job.status_reason = Some(summary);
                sched.db.upsert_job(&job)?;
            }
            Ok(job)
        }
        "confirm_delete_original" => {
            let out_meta = std::fs::metadata(&final_dest).map_err(|e| {
                format!(
                    "Cannot access published output '{}': {e}",
                    final_dest.display()
                )
            })?;
            if !out_meta.is_file() {
                return Err(format!(
                    "Published output path '{}' is not a regular file.",
                    final_dest.display()
                ));
            }
            let out_bytes = out_meta.len();
            let mut deleted = false;
            if !keep_original_backup {
                let src_p = Path::new(&job.source_path);
                let live_src = match job.source_fingerprint.as_ref() {
                    Some(expected_src) => capture_replace_identity(src_p, expected_src),
                    None => capture_file_identity(src_p),
                }
                .map_err(|e| {
                    format!(
                        "Cannot verify original source '{}' before cleanup: {e}",
                        src_p.display()
                    )
                })?;
                if is_file_protected(&sched.db, Some(src_p), Some(&live_src))? {
                    return Err(
                        "Original source file is protected and cannot be removed.".to_string(),
                    );
                }
                if let Some(expected_src) = job.source_fingerprint.as_ref() {
                    if !manual_content_matches(expected_src, &live_src) {
                        return Err(format!(
                            "Original source changed since verification ({}); no cleanup was performed.",
                            describe_fingerprint_diff(expected_src, &live_src)
                        ));
                    }
                } else {
                    let probe_size = job
                        .probe
                        .as_ref()
                        .and_then(|p| p.format.size_bytes)
                        .filter(|&s| s > 0);
                    let recorded_size = (job.input_bytes > 0).then_some(job.input_bytes);
                    if recorded_size.is_none() && probe_size.is_none() {
                        return Err(
                            "Original source identity is missing (no recorded size or fingerprint); no cleanup was performed."
                                .to_string(),
                        );
                    }
                    if let Some(expected_bytes) = recorded_size {
                        if expected_bytes != live_src.size_bytes {
                            return Err(format!(
                                "Original source size changed since recording (expected {expected_bytes} bytes, found {} bytes); no cleanup was performed.",
                                live_src.size_bytes
                            ));
                        }
                    }
                    if let Some(expected_bytes) = probe_size {
                        if expected_bytes != live_src.size_bytes {
                            return Err(format!(
                                "Original source size changed since probing (expected {expected_bytes} bytes, found {} bytes); no cleanup was performed.",
                                live_src.size_bytes
                            ));
                        }
                    }
                }
                let live_out = match job.output_fingerprint.as_ref() {
                    Some(expected_out) => capture_replace_identity(&final_dest, expected_out),
                    None => capture_file_identity(&final_dest),
                }
                .map_err(|e| {
                    format!(
                        "Cannot verify published output '{}' before cleanup: {e}",
                        final_dest.display()
                    )
                })?;
                if let Some(expected_out) = job.output_fingerprint.as_ref() {
                    if !manual_content_matches(expected_out, &live_out) {
                        return Err(format!(
                            "Published output changed since verification ({}); no cleanup was performed.",
                            describe_fingerprint_diff(expected_out, &live_out)
                        ));
                    }
                    if let Some(expected_bytes) = job.output_bytes {
                        if live_out.size_bytes != expected_bytes {
                            return Err(format!(
                                "Published output size changed since verification (expected {expected_bytes} bytes, found {} bytes); no cleanup was performed.",
                                live_out.size_bytes
                            ));
                        }
                    }
                } else {
                    match job.output_bytes.filter(|&s| s > 0) {
                        Some(expected_bytes) if expected_bytes != live_out.size_bytes => {
                            return Err(format!(
                                "Published output size changed since recording (expected {expected_bytes} bytes, found {} bytes); no cleanup was performed.",
                                live_out.size_bytes
                            ));
                        }
                        Some(_) => {}
                        None => {
                            return Err(
                                "Published output identity is missing (no recorded size or fingerprint); no cleanup was performed."
                                    .to_string(),
                            );
                        }
                    }
                }
                if same_physical_file_identity(&live_src, &live_out) {
                    return Err(
                        "Original source and published output refer to the same file; no cleanup was performed."
                            .into(),
                    );
                }
                if src_p != final_dest {
                    let prefer_trash =
                        matches!(destination_capabilities(src_p), Ok(c) if c.supports_trash);
                    if prefer_trash {
                        move_to_recoverable_trash_verified(src_p, &live_src).map_err(|e| {
                            format!("Could not safely move the verified original to Trash; it was kept: {e}")
                        })?;
                        deleted = true;
                    } else {
                        let latest = capture_file_identity(src_p).map_err(|e| {
                            format!(
                                "Cannot recheck original '{}' before permanent deletion: {e}",
                                src_p.display()
                            )
                        })?;
                        // Live-to-live race guard immediately before permanent delete.
                        if !replace_identity_metadata_matches(&live_src, &latest) {
                            return Err(format!(
                                "Original source changed before deletion ({}); it was kept safely.",
                                describe_fingerprint_diff(&live_src, &latest)
                            ));
                        }
                        std::fs::remove_file(src_p).map_err(|e| {
                            format!("Failed removing original file '{}': {e}", src_p.display())
                        })?;
                        deleted = true;
                    }
                }
            }
            let saved_cleanup_policy = job.cleanup_policy;
            if keep_original_backup {
                job.cleanup_policy = CleanupPolicy::KeepOriginals;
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
            if keep_original_backup {
                job.cleanup_policy = saved_cleanup_policy;
                job.cleanup_outcome = CleanupOutcome::Kept;
                job.status_reason = Some("Verified & kept original as requested".to_string());
                sched.db.upsert_job(&job)?;
            }
            Ok(job)
        }
        "keep_both" => {
            if let Some(ref sp_str) = staged_str {
                let staged_p = Path::new(sp_str);
                let proposed = if video_review {
                    final_dest.with_extension(job.recipe.container.ext())
                } else {
                    final_dest.clone()
                };
                let chosen = separate_output_path(
                    &proposed, Path::new(&job.source_path), job.recipe.container.ext(),
                )?;
                let out_bytes = verified_staged_file(&job, intent.as_ref(), staged_p, false)?.size_bytes;
                match publish_staged_file(staged_p, &chosen, true) {
                    PublishOutcome::Published => {
                        if let Some(ref it) = intent {
                            if let Err(e) = sched.db.update_publish_intent_state(
                                &it.intent_id,
                                "published",
                                Some(&chosen.to_string_lossy()),
                            ) {
                                eprintln!(
                                    "[media-shack] update_publish_intent_state(published) failed for {}: {e}",
                                    it.intent_id
                                );
                            }
                        }
                        cleanup_staging_dir(staged_p);
                        sched.complete_published_job(
                            &mut job,
                            ffprobe_opt.as_deref(),
                            ffmpeg_opt.as_deref(),
                            &chosen,
                            out_bytes,
                            full_decode_verified,
                            review_summary.unwrap_or_else(|| "Saved encoded copy alongside original".to_string()),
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
            if video_review {
                return Err("Staged video recovery is missing. Nothing was published.".into());
            }
            if final_dest.is_file() {
                // Keep Both also handles an already-published comparison.
                // A missing stage alone never authorizes an arbitrary final.
                let saved = job.output_fingerprint.as_ref().ok_or(
                    "No verified encoded copy was recorded. Restore the staged file or re-encode.",
                )?;
                let live = capture_replace_identity(&final_dest, saved)?;
                if !same_physical_file_identity(saved, &live) || !manual_content_matches(saved, &live) {
                    return Err("Encoded copy changed. Restore it or re-encode to another path.".into());
                }
                let out_bytes = live.size_bytes;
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
            // A manually moved output retains the verified attempt only if
            // the selected file is that output, not an unrelated occupant.
            let live = capture_file_identity(&final_dest)?;
            if let Some(ref it) = intent {
                if !it.matches_job_attempt(&job) || !it.matches_staged_file(&live) {
                    return Err("Selected file doesn't match the verified attempt. Choose the moved file or re-encode to a new path.".into());
                }
                if let Err(e) = sched.db.update_publish_intent_state(
                    &it.intent_id,
                    "published",
                    Some(&final_dest.to_string_lossy()),
                ) {
                    eprintln!(
                        "[media-shack] update_publish_intent_state(published) failed for {}: {e}",
                        it.intent_id
                    );
                }
            }
            sched.complete_published_job(
                &mut job,
                ffprobe_opt.as_deref(),
                ffmpeg_opt.as_deref(),
                &final_dest,
                live.size_bytes,
                full_decode_verified && intent.is_some(),
                "Finalized manually by user".to_string(),
                "",
                false,
            );
            Ok(job)
        }
        other => Err(format!("Unknown resolution action: {other}")),
    }
}

/// Only publishing into a custom destination needs the batch name planner.
pub(crate) struct BatchPublishDestination<'a> {
    target_dir: Option<&'a str>,
    config: OutputConfig,
    reserved: HashSet<String>,
}

impl<'a> BatchPublishDestination<'a> {
    pub(crate) fn new(
        db: &Database,
        action: &str,
        target_dir: Option<&'a str>,
        path_template: Option<&str>,
        regex_find: Option<&str>,
        regex_replace: Option<&str>,
    ) -> Result<Option<Self>, String> {
        if action == "discard_staged" {
            return Ok(None);
        }
        let path_template = path_template.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let regex_find = regex_find.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        if target_dir.is_none() && path_template.is_none() && regex_find.is_none() {
            return Ok(None);
        }
        let config = OutputConfig {
            mode: if action == "fault_tolerant_replace" {
                OutputMode::ReplaceOriginal
            } else {
                OutputMode::TemplateFolder
            },
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            path_template,
            regex_find,
            regex_replace: regex_replace.map(str::to_owned),
            ..OutputConfig::default()
        };
        if config.regex_find.is_some() {
            apply_output_regex_to_stem("check", &config)?;
        }
        Ok(Some(Self {
            target_dir,
            config,
            reserved: db.list_all_destination_paths()?,
        }))
    }

    pub(crate) fn resolve(&mut self, job: &JobRecord) -> Result<String, String> {
        self.reserved.remove(&job.destination_path.to_ascii_lowercase());
        let src = Path::new(&job.source_path);
        let root = self.target_dir.map(str::trim).filter(|s| !s.is_empty()).map(Path::new)
            .unwrap_or_else(|| src.parent().unwrap_or_else(|| Path::new(".")));
        let rel = if self.target_dir.is_some() && self.config.path_template.is_none() {
            src.file_name().map(Path::new).unwrap_or_else(|| Path::new(&job.source_rel_path))
        } else {
            Path::new(&job.source_rel_path)
        };
        resolve_destination_path_with_config(src, rel, root, &job.recipe, &self.config, &mut self.reserved)
            .map(|path| path.to_string_lossy().into_owned())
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
    let mut planner = BatchPublishDestination::new(
        &sched.db, action, target_dir, path_template, regex_find, regex_replace,
    )?;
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

        if job.error_stage.as_deref() == Some("video_gap_review") {
            failed += 1;
            results.push(BatchResolveItemResult {
                job_id: jid.clone(),
                ok: false,
                destination_path: None,
                error: Some("Review this recovered video individually. No changes made.".into()),
            });
            continue;
        }
        let computed_target = match planner.as_mut().map(|p| p.resolve(&job)).transpose() {
            Ok(target) => target,
            Err(error) => {
                failed += 1;
                results.push(BatchResolveItemResult {
                    job_id: jid.clone(),
                    ok: false,
                    destination_path: None,
                    error: Some(error),
                });
                continue;
            }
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
    replace_original_with_completed_output_in_db_with_probe(db, job_id, None)
}

/// Replaces the original source file with the verified completed output file for one job,
/// optionally re-probing the replaced file immediately with `ffprobe` so the Video List
/// reflects the new codec, resolution, duration, bitrate, and Replaced state without delay.
pub fn replace_original_with_completed_output_in_db_with_probe(
    db: &Database,
    job_id: &str,
    ffprobe_path: Option<&Path>,
) -> Result<JobRecord, String> {
    replace_original_with_completed_output_in_db_with_options(db, job_id, ffprobe_path, true)
}

/// Replaces the original source file with the verified completed output file for one job,
/// controlling whether the original is permanently deleted (`permanent_delete = true`) or
/// moved to OS Trash when supported by the original's volume (`permanent_delete = false`).
pub fn replace_original_with_completed_output_in_db_with_options(
    db: &Database,
    job_id: &str,
    ffprobe_path: Option<&Path>,
    permanent_delete: bool,
) -> Result<JobRecord, String> {
    replace_original_with_completed_output_in_db_with_backup_options(
        db,
        job_id,
        ffprobe_path,
        permanent_delete,
        false,
    )
}

/// Replace the original while optionally retaining it as a sibling `.orig` backup.
pub fn replace_original_with_completed_output_in_db_with_backup_options(
    db: &Database,
    job_id: &str,
    ffprobe_path: Option<&Path>,
    permanent_delete: bool,
    keep_backup: bool,
) -> Result<JobRecord, String> {
    replace_original_with_completed_output_in_db_with_review(
        db,
        job_id,
        ffprobe_path,
        permanent_delete,
        keep_backup,
        None,
    )
}

/// Replaces the original source file with the completed output file for one job,
/// allowing reviewable warnings (identity mismatch, legacy missing fingerprints,
/// or protected source) to proceed only when retried with the exact matching
/// `REPLACE_REVIEW:<token>:<reason>` token.
pub fn replace_original_with_completed_output_in_db_with_review(
    db: &Database,
    job_id: &str,
    ffprobe_path: Option<&Path>,
    permanent_delete: bool,
    keep_backup: bool,
    review_token: Option<&str>,
) -> Result<JobRecord, String> {
    replace_original_with_progress(
        db, job_id, ffprobe_path, permanent_delete, keep_backup, review_token, None, None,
    )
}

pub(crate) fn replace_original_with_progress(
    db: &Database,
    job_id: &str,
    ffprobe_path: Option<&Path>,
    permanent_delete: bool,
    keep_backup: bool,
    review_token: Option<&str>,
    progress: Option<&RemovalTracker<'_>>,
    backup_scope: Option<&crate::models::ReplaceBackupRequest>,
) -> Result<JobRecord, String> {
    replace_selected_output_with_progress(db, job_id, ffprobe_path, permanent_delete, keep_backup,
        review_token, progress, backup_scope, false)
}

pub(crate) fn replace_selected_output_with_progress(
    db: &Database,
    job_id: &str,
    ffprobe_path: Option<&Path>,
    permanent_delete: bool,
    keep_backup: bool,
    review_token: Option<&str>,
    progress: Option<&RemovalTracker<'_>>,
    backup_scope: Option<&crate::models::ReplaceBackupRequest>,
    direct: bool,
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
    // Replace is an explicit choice of the current file. Coverage belongs
    // to encoding and automatic cleanup, never this interactive operation.
    let old_src_fp = job.source_fingerprint.clone();
    let missing = direct && matches!(std::fs::symlink_metadata(&src_p),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        && src_p.parent().is_some_and(Path::is_dir);
    let original_quick_only = direct || (keep_backup && job.source_fingerprint.as_ref().is_some_and(|saved|
        saved.sampled_blake3.is_none() && saved.full_blake3.is_none()));
    let live_src_fp = if missing {
        old_src_fp.clone().ok_or_else(|| "Original folder is available but the target was never recorded.".to_string())
    } else if original_quick_only {
        // The saved record contains only a head/tail quick hash. For an
        // explicitly recoverable replacement, an unmatched additional
        // sample of this original cannot add historical evidence.
        if let Some(p) = progress { p.stage("Quick-checking original…"); }
        capture_file_identity(&src_p)
    } else {
        quick_check_replace_file(&src_p, "Quick-checking original…", progress)
    }.map_err(|e| format!("Failed inspecting original source '{}': {e}", src_p.display()))?;
    // Manual Replace means the current file at this output path. It is not an
    // automatic publish of a particular encode attempt. Never gate that choice
    // on the encode-time hash, size, clock, or file ID; stat only to exclude
    // aliases, non-files and a different occupant arriving during this action.
    let inspect_output = || -> Result<FileStatIdentity, String> {
        let current = capture_file_stat_identity(&cur_out_p)
            .map_err(|e| format!("Cannot use output '{}': {e}", cur_out_p.display()))?;
        if current.size_bytes == 0 {
            return Err("The selected output is empty. Choose a finished output or encode it again.".into());
        }
        if !live_src_fp.volume_id.is_empty() && !live_src_fp.file_id.is_empty()
            && live_src_fp.volume_id == current.volume_id && live_src_fp.file_id == current.file_id
        {
            return Err("Original source and completed output refer to the same file; no files were replaced.".into());
        }
        Ok(current)
    };
    if let Some(p) = progress { p.stage("Locating encoded output…"); }
    let current_output = inspect_output()?;
    if let Some(p) = progress {
        p.stage("Checking other jobs and destination…");
    }

    let all_jobs = db.list_all_jobs()?;
    if let Some(reason) = find_blocking_job_reference(
        &all_jobs,
        Some(&job.id),
        None,
        &src_p,
        Some(&live_src_fp),
        false,
        None,
    ) {
        return Err(reason);
    }

    let out_bytes = current_output.size_bytes;
    let src_dir = src_p
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let src_stem = src_p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "video".to_string());
    let target_ext = job.recipe.container.ext();
    let same_ext_ignore_case = src_p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(target_ext));
    let replace_dest = if same_ext_ignore_case {
        src_p.clone()
    } else {
        src_dir.join(format!("{src_stem}.{target_ext}"))
    };
    let replace_dest_is_cur_out = replace_dest == cur_out_p;
    if replace_dest != src_p && !replace_dest_is_cur_out && replace_dest.exists() {
        return Err(format!(
            "Target replacement path '{}' already exists on disk.",
            replace_dest.display()
        ));
    }

    // Explicit file protection remains in force; historical hashes do not
    // select or override the user's manual disposition.
    let protected = !missing && is_file_protected(db, Some(&src_p), Some(&live_src_fp))?;
    let keep_backup = keep_backup || (direct && protected);
    let mut review_reasons = Vec::new();
    if !direct && protected {
        review_reasons.push("Original source file is protected".to_string());
    }
    if !direct {
    if let Some(reason) = replace_quick_review(
        "Original source", job.source_fingerprint.as_ref(), Some(job.input_bytes), &live_src_fp,
    ) {
        review_reasons.push(reason);
    }
    if permanent_delete && !keep_backup {
        let known_storage = |path: &Path| destination_capabilities(path)
            .is_ok_and(|caps| replace_storage_can_use_existing_confirmation(&caps));
        let has_quick_evidence = |saved: Option<&SourceFingerprint>, live: &SourceFingerprint| {
            saved.is_some_and(|fp| fp.link_count == 1 && live.link_count == 1 && (
                fp.sampled_blake3.as_ref().is_some_and(|sample| Some(sample) == live.sampled_blake3.as_ref())
                || (fp.sampled_blake3.is_none() && fp.full_blake3.is_none()
                    && !fp.head_hash.is_empty() && fp.head_hash == live.head_hash)
            ))
        };
        // The explicit disposition already disclosed the sampled check.
        // Only genuinely weaker evidence needs an additional review.
        let ordinary_confirmation_is_enough = review_reasons.is_empty()
            && known_storage(&src_p) && known_storage(&cur_out_p)
            && has_quick_evidence(job.source_fingerprint.as_ref(), &live_src_fp);
        if !ordinary_confirmation_is_enough {
            review_reasons.push(
                "Only samples of the original were checked. Keep a backup to avoid permanently losing it.".into(),
            );
        }
    }

    }
    // A review is scoped to this target, this disposition, and the selected
    // output at the moment of that choice. Never follow an earlier approval
    // to a different path occupant. No output bytes are read to build a token.
    let token_for = |output: &FileStatIdentity, current_choice: bool| {
        let operation = format!(
            "replace_current:perm={permanent_delete}:backup={keep_backup}:choice={current_choice}:{:?}",
            (&live_src_fp.volume_id, &live_src_fp.file_id, replace_observed_change(&src_p),
             output, replace_observed_change(&cur_out_p)),
        );
        compute_review_token(
            &job.id, &operation, &src_p, &cur_out_p, &live_src_fp, None, &review_reasons,
        )
    };
    let review_current = || {
        if direct { return "The move was interrupted. The original was kept.".to_string(); }
        let current = match inspect_output() {
            Ok(current) => current,
            Err(error) => return error,
        };
        let origin_warning = if review_reasons.is_empty() {
            String::new()
        } else {
            format!(" {}", review_reasons.join("; "))
        };
        format!(
            "REPLACE_REVIEW:{}:Use the current output at '{}' ({} bytes)?{}",
            token_for(&current, true), cur_out_p.display(), current.size_bytes, origin_warning,
        )
    };
    let approval = review_token.map(str::trim).filter(|token| !token.is_empty());
    let use_current = !direct && approval.is_some_and(|token| token == token_for(&current_output, true));
    if !direct && !use_current {
        if !review_reasons.is_empty() {
            let expected_token = token_for(&current_output, false);
            if approval != Some(expected_token.as_str()) {
                return Err(format!(
                    "REPLACE_REVIEW:{expected_token}:{}", review_reasons.join("; ")
                ));
            }
        } else if approval.is_some() {
            return Err(review_current());
        }
    }

    if let Some(scope) = backup_scope.filter(|_| !missing && !(direct && keep_backup)) {
        let live_scope = destination_capabilities(&src_p).ok().and_then(|caps| caps.replace_backup);
        let is_larger = out_bytes > live_src_fp.size_bytes;
        let same_scope = live_scope.is_some_and(|live| live.key == scope.key);
        let confirmed_action = if scope.permanent_confirmation.is_some() {
            // The app service checks session/durable preferences under the same cleanup lock.
            permanent_delete && !keep_backup
        } else {
            let remembered = scope.remember || db.get_workspace_json::<bool>(
                &crate::platform::common::replace_backup_preference_key(&scope.key, scope.larger),
            ).unwrap_or(false);
            !permanent_delete && keep_backup && remembered
        };
        let needs_review = match scope.permanent_confirmation {
            Some(
                crate::models::ReplacePermanentConfirmation::Permanently
                | crate::models::ReplacePermanentConfirmation::Session,
            ) => !confirmed_action,
            Some(
                crate::models::ReplacePermanentConfirmation::Share
                | crate::models::ReplacePermanentConfirmation::Once,
            ) => !same_scope || !confirmed_action,
            None => !same_scope || scope.larger != is_larger || !confirmed_action,
        };
        if needs_review {
            let message = if scope.permanent_confirmation.is_some() {
                "The share changed. Confirm before replacing."
            } else {
                "The share, file size, or saved backup choice changed. Confirm before replacing."
            };
            return Err(format!("REPLACE_SHARE_REVIEW:{message}"));
        }
    }

    let prefer_trash = !permanent_delete && !keep_backup;
    if let Some(p) = progress { p.stage("Staging encoded output…"); }
    let staged = || {
        if let Some(p) = progress { p.stage("Publishing encoded output…"); }
    };
    let selected = crate::platform::SelectedOutput {
        live: &current_output,
        direct,
        reviewed: use_current,
        review_current: &review_current,
        staged: &staged,
    };
    let preserved_source_backup = if missing {
        // A previous interrupted move may have left an unnamed backup.
        // Never guess which backup it was, or overwrite a new occupant.
        if !crate::platform::paths_refer_to_same_file(&cur_out_p, &replace_dest) {
            match publish_staged_file(&cur_out_p, &replace_dest, true) {
                PublishOutcome::Published => {}
                PublishOutcome::DestinationExists => return Err("Destination already exists.".into()),
                PublishOutcome::Error(e) => return Err(e),
            }
        }
        None
    } else {
        crate::platform::fault_tolerant_replace_file_with_staged_check(
            &cur_out_p, &src_p, &replace_dest, out_bytes, Some(&live_src_fp),
            prefer_trash, keep_backup, None, Some(&selected),
        )?
    };

    let now = Utc::now().timestamp();
    if let Some(p) = progress {
        p.stage("Refreshing media information…");
    }
    let new_dest_str = replace_dest.to_string_lossy().to_string();
    // Catalog the published file, not the historical encode. Never carry
    // forward the old hash or claim a sample that was not computed.
    let new_out_fp = capture_file_identity(&replace_dest).ok();
    let new_probe = ffprobe_path.and_then(|fp| crate::planner::probe_file(fp, &replace_dest).ok());
    let replaced_name = replace_dest
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string());

    let merge_probe = |prev: Option<ProbeResult>| -> Option<ProbeResult> {
        match (new_probe.clone(), prev) {
            (Some(mut np), Some(old)) => {
                if np.format.duration_secs.is_none() {
                    np.format.duration_secs = old.format.duration_secs;
                }
                Some(np)
            }
            (Some(np), None) => Some(np),
            (None, old) => old,
        }
    };

    // Archive original metadata before promoting the replaced file to primary.
    if !keep_backup {
        if job.original_source_path.is_none() {
            job.original_source_path = Some(src_p.to_string_lossy().to_string());
        }
        if job.original_probe.is_none() {
            job.original_probe = job.probe.clone();
        }
    }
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
    job.cleanup_outcome = if keep_backup {
        CleanupOutcome::Kept
    } else {
        CleanupOutcome::Trashed
    };
    job.cleanup_error = None;
    job.probe = merge_probe(job.probe.take());
    // Keep job.plan intact so the historical FFmpeg command remains visible.
    job.output_bytes = Some(out_bytes);
    job.output_fingerprint = new_out_fp.clone();
    job.status_reason = Some(if missing {
        format!("Saved output at {}", replace_dest.display())
    } else if keep_backup {
        format!(
            "Replaced {} with {}; original kept at {}",
            src_p.display(),
            replace_dest.display(),
            preserved_source_backup
                .as_deref()
                .unwrap_or(&src_p)
                .display()
        )
    } else {
        format!(
            "Replaced {} with {} (original {})",
            src_p.display(),
            replace_dest.display(),
            if prefer_trash {
                "moved to Trash"
            } else {
                "permanently deleted"
            }
        )
    });
    job.updated_at = now;
    db.upsert_job(&job)?;

    // Keep sibling rows in other tabs synced to the selected replacement file
    // (including completed variants and retryable terminal rows).
    let norm_src = crate::catalog::normalize_display_path(&src_p);
    // Reload after the physical replacement. The preflight snapshot may contain stale
    // references if another task updated sibling jobs while the filesystem operation ran.
    let mut sibling_updates = Vec::new();
    for mut sibling in db.list_all_jobs()? {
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
                old_src_fp.as_ref().or(Some(&live_src_fp)),
            )
        {
            let old_src_str = src_p.to_string_lossy();
            let old_dest_matched_src = sibling.destination_path == old_src_str.as_ref()
                || crate::catalog::normalize_display_path(Path::new(&sibling.destination_path))
                    == norm_src;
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
                sibling.output_bytes = Some(out_bytes);
                sibling.output_mode = OutputMode::ReplaceOriginal;
                sibling.cleanup_outcome = job.cleanup_outcome;
                sibling.status_reason = job.status_reason.clone();
                if old_dest_matched_src {
                    sibling.destination_path = new_dest_str.clone();
                }
            }
            sibling.source_fingerprint = new_out_fp.clone();
            sibling.probe = merge_probe(sibling.probe.take());
            sibling.plan = None;
            sibling.updated_at = now;
            sibling_updates.push(sibling);
        }
    }
    if !sibling_updates.is_empty() {
        db.upsert_jobs_batch(&sibling_updates)?;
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

fn replace_storage_can_use_existing_confirmation(caps: &crate::models::DestinationCapabilities) -> bool {
    caps.is_local || caps.replace_backup.is_some()
}

#[cfg(test)]
#[test]
fn replace_confirm_on_known_smb_but_not_an_unverified_remote_mount() {
    let mut caps = crate::models::DestinationCapabilities {
        fs_type: "smbfs".into(),
        mount_point: "/Volumes/Fixture".into(),
        is_local: false,
        is_read_only: false,
        is_writable: true,
        supports_atomic_no_replace: false,
        supports_trash: false,
        trash_note: None,
        replace_backup: None,
    };
    assert!(!replace_storage_can_use_existing_confirmation(&caps));
    caps.replace_backup = Some(crate::models::ReplaceBackupScope {
        key: "verified-opaque-smb-key".into(),
        smaller_or_equal: true,
        larger: true,
        permanent_confirmation: None,
    });
    assert!(replace_storage_can_use_existing_confirmation(&caps));
}

/// A file compared with its own saved record is not a duplicate-index collision.
fn replace_quick_review(
    label: &str,
    saved: Option<&SourceFingerprint>,
    recorded_bytes: Option<u64>,
    live: &SourceFingerprint,
) -> Option<String> {
    if recorded_bytes.filter(|&n| n > 0).is_some_and(|n| n != live.size_bytes) {
        return Some(format!("{label} changed size since the job was recorded"));
    }
    let Some(saved) = saved else {
        return Some(format!("{label} identity is missing; review before replacing"));
    };
    if saved.volume_id.is_empty() || saved.file_id.is_empty()
        || live.volume_id != saved.volume_id || live.file_id != saved.file_id
        || live.link_count != saved.link_count
        || !replace_identity_metadata_matches(saved, live)
    {
        return Some(format!("{label} changed (file identity, modification time, size, or quick hash differs)"));
    }
    match (&saved.sampled_blake3, &live.sampled_blake3) {
        (Some(expected), Some(now)) if expected == now => None,
        (Some(_), _) => Some(format!("{label} changed (sampled BLAKE3 differs)")),
        // Ordinary imports record only the head/tail quick hash. This
        // metadata match can proceed with a recoverable original; the
        // permanent path requires a separate review regardless.
        (None, _) if saved.full_blake3.is_none() => None,
        (None, _) => Some(format!("{label} has only a saved full hash and no comparable sample; review before replacing")),
    }
}

fn replace_observed_change(path: &Path) -> Option<(i64, i64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| (m.ctime(), m.ctime_nsec()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn describe_fingerprint_diff(expected: &SourceFingerprint, actual: &SourceFingerprint) -> String {
    let mut diffs = Vec::new();
    if expected.size_bytes != actual.size_bytes {
        diffs.push(format!(
            "size {} -> {} bytes",
            expected.size_bytes, actual.size_bytes
        ));
    }
    if expected.head_hash.is_empty() || expected.head_hash != actual.head_hash {
        diffs.push("head/tail hash differs".to_string());
    }
    if let Some(ref h) = expected.full_blake3 {
        if actual.full_blake3.as_ref() != Some(h) {
            diffs.push("full BLAKE3 hash differs".to_string());
        }
    } else if let Some(ref h) = expected.sampled_blake3 {
        if actual.sampled_blake3.as_ref() != Some(h) {
            diffs.push("sampled BLAKE3 hash differs".to_string());
        }
    }
    if diffs.is_empty() {
        "file identity differs".to_string()
    } else {
        diffs.join(", ")
    }
}

fn compute_review_token(
    job_id: &str,
    operation: &str,
    src_path: &Path,
    dst_path: &Path,
    live_src: &SourceFingerprint,
    live_out: Option<&SourceFingerprint>,
    review_reasons: &[String],
) -> String {
    let payload = (
        "review_v1",
        job_id,
        operation,
        src_path.to_string_lossy(),
        dst_path.to_string_lossy(),
        crate::cleanup::review_content_key(live_src),
        live_out.map(crate::cleanup::review_content_key),
        review_reasons,
    );
    let encoded = serde_json::to_vec(&payload)
        .expect("review token payload is a simple serializable tuple");
    blake3::hash(&encoded).to_hex().to_string()
}

fn manual_content_matches(expected: &SourceFingerprint, actual: &SourceFingerprint) -> bool {
    if expected.size_bytes != actual.size_bytes {
        return false;
    }
    if expected.head_hash.is_empty() || expected.head_hash != actual.head_hash {
        return false;
    }
    if let Some(hash) = expected.full_blake3.as_ref() {
        return actual.full_blake3.as_ref() == Some(hash);
    }
    if let Some(hash) = expected.sampled_blake3.as_ref() {
        return actual.sampled_blake3.as_ref() == Some(hash);
    }
    // Saved path is the key for manual actions; ignore device, inode, and mtime drift alone.
    true
}

fn quick_content_matches(expected: &SourceFingerprint, actual: &SourceFingerprint) -> bool {
    if expected.size_bytes != actual.size_bytes {
        return false;
    }
    if expected.head_hash.is_empty() || expected.head_hash != actual.head_hash {
        return false;
    }
    if let Some(hash) = expected.sampled_blake3.as_ref() {
        return actual.sampled_blake3.as_ref() == Some(hash);
    }
    true
}

fn describe_quick_fingerprint_diff(expected: &SourceFingerprint, actual: &SourceFingerprint) -> String {
    let mut diffs = Vec::new();
    if expected.size_bytes != actual.size_bytes {
        diffs.push(format!(
            "size {} -> {} bytes",
            expected.size_bytes, actual.size_bytes
        ));
    }
    if expected.head_hash.is_empty() || expected.head_hash != actual.head_hash {
        diffs.push("head/tail hash differs".to_string());
    }
    if let Some(ref h) = expected.sampled_blake3 {
        if actual.sampled_blake3.as_ref() != Some(h) {
            diffs.push("sampled BLAKE3 hash differs".to_string());
        }
    }
    if diffs.is_empty() {
        "file identity differs".to_string()
    } else {
        diffs.join(", ")
    }
}

fn replace_identity_metadata_matches(expected: &SourceFingerprint, actual: &SourceFingerprint) -> bool {
    expected.size_bytes == actual.size_bytes
        && expected.mtime_ns == actual.mtime_ns
        && expected.head_hash == actual.head_hash
        && (expected.volume_id.is_empty()
            || actual.volume_id.is_empty()
            || expected.volume_id == actual.volume_id)
        && (expected.file_id.is_empty()
            || actual.file_id.is_empty()
            || expected.file_id == actual.file_id)
}

fn quick_check_replace_file(
    path: &Path,
    status: &'static str,
    progress: Option<&RemovalTracker<'_>>,
) -> Result<SourceFingerprint, String> {
    if let Some(p) = progress { p.stage(status); }
    let report = |read, total| {
        if let Some(p) = progress { p.read(read, total); }
    };
    capture_file_identity_with_sampled_blake3(
        path, None, progress.map(|_| &report as &(dyn Fn(u64, u64) + Sync)),
    )
}

fn capture_quick_review_identity(
    path: &Path,
    expected: Option<&SourceFingerprint>,
    status: &'static str,
    progress: Option<&RemovalTracker<'_>>,
) -> Result<SourceFingerprint, String> {
    if let Some(p) = progress {
        p.stage(status);
    }
    let report = |read, total| {
        if let Some(p) = progress {
            p.read(read, total);
        }
    };
    let on_read = progress.map(|_| &report as &(dyn Fn(u64, u64) + Sync));
    if expected.is_some_and(|fp| fp.sampled_blake3.is_some()) {
        capture_file_identity_with_sampled_blake3(path, None, on_read)
    } else {
        capture_file_identity(path)
    }
}

fn capture_review_identity(
    path: &Path,
    expected: Option<&SourceFingerprint>,
    status: &'static str,
    progress: Option<&RemovalTracker<'_>>,
) -> Result<SourceFingerprint, String> {
    if let Some(p) = progress {
        p.stage(status);
    }
    let report = |read, total| {
        if let Some(p) = progress {
            p.read(read, total);
        }
    };
    let on_read = progress.map(|_| &report as &(dyn Fn(u64, u64) + Sync));
    match expected {
        Some(fp) => capture_replace_identity_with_progress(path, fp, on_read),
        None => capture_file_identity(path),
    }
}

fn capture_replace_identity(
    path: &Path,
    expected: &SourceFingerprint,
) -> Result<SourceFingerprint, String> {
    capture_replace_identity_with_progress(path, expected, None)
}

fn capture_replace_identity_with_progress(
    path: &Path,
    expected: &SourceFingerprint,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<SourceFingerprint, String> {
    if expected.full_blake3.is_some() {
        crate::platform::capture_file_identity_with_blake3_progress(path, progress)
    } else if expected.sampled_blake3.is_some() {
        capture_file_identity_with_sampled_blake3(path, None, progress)
    } else {
        capture_file_identity(path)
    }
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

fn same_physical_file_identity(a: &SourceFingerprint, b: &SourceFingerprint) -> bool {
    !a.volume_id.is_empty()
        && !a.file_id.is_empty()
        && a.volume_id == b.volume_id
        && a.file_id == b.file_id
}

fn verify_revert_source_and_output(
    job: &JobRecord,
    review_token: Option<&str>,
    progress: Option<&RemovalTracker<'_>>,
) -> Result<Option<SourceFingerprint>, String> {
    let src_p = Path::new(&job.source_path);
    let dst_p = Path::new(&job.destination_path);
    if src_p == dst_p {
        return Err("Original and destination paths are identical; refusing to remove file.".into());
    }
    if let (Ok(sc), Ok(dc)) = (src_p.canonicalize(), dst_p.canonicalize()) {
        if sc == dc {
            return Err("Original and destination resolve to the same file; keeping file safely.".into());
        }
    }

    let current_src = capture_review_identity(
        src_p, job.source_fingerprint.as_ref(), "Verifying original…", progress,
    )
    .map_err(|e| {
        format!(
            "Failed verifying original source identity for '{}' ({e}); keeping encoded output safely.",
            src_p.display()
        )
    })?;

    let mut review_reasons = Vec::new();
    match job.source_fingerprint.as_ref() {
        Some(recorded_src) => {
            if !manual_content_matches(recorded_src, &current_src) {
                review_reasons.push(format!(
                    "Original source file changed or was replaced since import ({})",
                    describe_fingerprint_diff(recorded_src, &current_src)
                ));
            }
        }
        None => {
            review_reasons.push(
                "Missing recorded source fingerprint; refusing to remove encoded output without proof."
                    .to_string(),
            );
        }
    }

    let mut current_out_opt = None;
    if let Some(p) = progress {
        p.stage("Checking encoded output…");
    }
    match std::fs::symlink_metadata(dst_p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "Failed inspecting encoded output '{}' ({e}); refusing to remove destination file.",
                dst_p.display()
            ));
        }
        Ok(_) => {
            let current_out = capture_review_identity(
                dst_p, job.output_fingerprint.as_ref(), "Verifying encoded output…", progress,
            )
            .map_err(|e| {
                format!(
                    "Failed verifying encoded output identity for '{}' ({e}); refusing to remove destination file.",
                    dst_p.display()
                )
            })?;

            // Live-to-live alias guard (hardlink/symlink/same physical file on disk).
            if same_physical_file_identity(&current_src, &current_out) {
                return Err("Original and encoded file share the same file identity (hardlink/alias); keeping file safely.".into());
            }
            output_review_reasons(job, &current_out, &mut review_reasons);
            current_out_opt = Some(current_out);
        }
    }

    if !review_reasons.is_empty() {
        let expected_token = compute_review_token(
            &job.id,
            "revert",
            src_p,
            dst_p,
            &current_src,
            current_out_opt.as_ref(),
            &review_reasons,
        );
        let authorized = review_token
            .map(str::trim)
            .is_some_and(|tok| !tok.is_empty() && tok == expected_token);
        if !authorized {
            return Err(format!(
                "REPLACE_REVIEW:{expected_token}:{}",
                review_reasons.join("; ")
            ));
        }
    }

    Ok(current_out_opt)
}

/// Verifies both retained original and published output fingerprints before removing the output file.
pub fn revert_single_job_in_db(db: &Database, job_id: &str) -> Result<String, String> {
    revert_single_job_in_db_with_review(db, job_id, None)
}

/// Verifies both retained original and published output fingerprints before removing the output file,
/// allowing a real identity mismatch or missing stored fingerprint to proceed only when retried with
/// the exact matching `REPLACE_REVIEW:<token>:<reason>` token.
pub fn revert_single_job_in_db_with_review(
    db: &Database,
    job_id: &str,
    review_token: Option<&str>,
) -> Result<String, String> {
    revert_single_job_with_progress(
        db, job_id, review_token, None,
    )
}

pub(crate) fn revert_single_job_with_progress(
    db: &Database,
    job_id: &str,
    review_token: Option<&str>,
    progress: Option<&RemovalTracker<'_>>,
) -> Result<String, String> {
    let mut job = db
        .get_job(job_id)?
        .ok_or_else(|| "Job record not found.".to_string())?;
    if job.cleanup_outcome == CleanupOutcome::Trashed {
        return Err("Original was already deleted/trashed; cannot switch back.".to_string());
    }

    let current_out_opt = verify_revert_source_and_output(&job, review_token, progress)?;

    if current_out_opt.is_some() {
        if let Some(p) = progress {
            p.stage("Removing encoded output…");
        }
        let dst_p = Path::new(&job.destination_path);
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

fn output_review_reasons(
    job: &JobRecord,
    live: &SourceFingerprint,
    reasons: &mut Vec<String>,
) {
    if let Some(expected_bytes) = job.output_bytes {
        if live.size_bytes != expected_bytes {
            reasons.push(format!(
                "Destination file size changed since publication (expected {expected_bytes} bytes, found {} bytes)",
                live.size_bytes
            ));
        }
    }
    match job.output_fingerprint.as_ref() {
        Some(recorded_out) if !manual_content_matches(recorded_out, live) => {
            reasons.push(format!(
                "Destination file identity or content changed since publication ({})",
                describe_fingerprint_diff(recorded_out, live)
            ));
        }
        Some(_) => {}
        None => reasons.push(
            "Missing recorded output fingerprint; refusing to remove destination file without proof."
                .to_string(),
        ),
    }
}

fn output_quick_review_reasons(
    job: &JobRecord,
    live: &SourceFingerprint,
    reasons: &mut Vec<String>,
) {
    if let Some(expected_bytes) = job.output_bytes {
        if live.size_bytes != expected_bytes {
            reasons.push(format!(
                "Destination file size changed since publication (expected {expected_bytes} bytes, found {} bytes)",
                live.size_bytes
            ));
        }
    }
    match job.output_fingerprint.as_ref() {
        Some(recorded_out) if !quick_content_matches(recorded_out, live) => {
            reasons.push(format!(
                "Destination file identity or content changed since publication ({})",
                describe_quick_fingerprint_diff(recorded_out, live)
            ));
        }
        Some(_) => {}
        None => reasons.push(
            "Missing recorded output fingerprint; refusing to remove destination file without proof."
                .to_string(),
        ),
    }
}

fn stat_matches_fingerprint(stat: &FileStatIdentity, fp: &SourceFingerprint) -> bool {
    stat.volume_id == fp.volume_id
        && stat.file_id == fp.file_id
        && stat.size_bytes == fp.size_bytes
        && stat.mtime_ns == fp.mtime_ns
        && stat.link_count == fp.link_count
}

fn ensure_output_not_original(job: &JobRecord, output: &FileStatIdentity) -> Result<(), String> {
    const ALIAS: &str = "Output and original are the same file; nothing was deleted.";
    if job.source_fingerprint.as_ref().is_some_and(|source| {
        !source.file_id.is_empty()
            && source.volume_id == output.volume_id
            && source.file_id == output.file_id
    }) {
        return Err(ALIAS.to_string());
    }
    match followed_file_id(Path::new(&job.source_path)) {
        Ok((volume, id)) if output.volume_id == volume && output.file_id == id => {
            Err(ALIAS.to_string())
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some((mount_root, _)) = crate::platform::extract_external_mount_root(&job.source_path) {
                if !crate::platform::is_mount_root_online(&mount_root) {
                    return Err(
                        "Original volume is offline and cannot be verified; nothing was deleted."
                            .to_string(),
                    );
                }
            }
            Ok(())
        }
        Err(e) => Err(format!(
            "Cannot tell whether the output points to the original ({e}); nothing was deleted."
        )),
    }
}

fn inspect_removal_target(job: &JobRecord, path: &Path) -> Result<Option<FileStatIdentity>, String> {
    if path == Path::new(&job.source_path) {
        return Err("Output path matches the original; nothing was deleted.".to_string());
    }
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot inspect output '{}': {e}", path.display())),
        Ok(_) => {
            let stat = capture_file_stat_identity(path)
                .map_err(|e| format!("Cannot inspect output '{}': {e}", path.display()))?;
            ensure_output_not_original(job, &stat)?;
            Ok(Some(stat))
        }
    }
}

fn require_unchanged_removal_target(
    job: &JobRecord,
    path: &Path,
    inspected: &FileStatIdentity,
) -> Result<(), String> {
    // Guard the target again after potentially lengthy verification and
    // progress callbacks. Do not substitute or re-confirm a different file.
    let stat = capture_file_stat_identity(path)
        .map_err(|e| format!("Cannot check output '{}': {e}", path.display()))?;
    if &stat != inspected {
        return Err("Output changed before deletion; nothing was deleted.".to_string());
    }
    ensure_output_not_original(job, &stat)
}

fn remove_partial_output(
    db: &Database,
    job: &JobRecord,
    path: &Path,
    move_to_trash: bool,
    progress: Option<&RemovalTracker<'_>>,
) -> Result<(), String> {
    if let Some(p) = progress {
        p.stage(if move_to_trash { "Moving partial output to Trash…" } else { "Deleting partial output…" });
    }
    let intent = db.get_latest_publish_intent_for_job(&job.id)?
        .ok_or("No staged identity was saved. Inspect the file manually or re-encode to a new path.")?;
    let fp = verified_staged_file(job, Some(&intent), path, false)?;
    if move_to_trash {
        move_to_recoverable_trash_verified(path, &fp)?;
    } else {
        std::fs::remove_file(path)
            .map_err(|e| format!("Failed deleting partial output {}: {e}", path.display()))?;
    }
    cleanup_staging_dir(path);
    db.update_publish_intent_state(&intent.intent_id, "discarded", None)
        .map_err(|e| format!("Staged file removed, but its record could not be updated: {e}"))
}

fn verify_output_for_deletion(
    job: &JobRecord,
    path: &Path,
    operation: &str,
    review_token: Option<&str>,
    progress: Option<&RemovalTracker<'_>>,
) -> Result<Option<(FileStatIdentity, SourceFingerprint)>, String> {
    if let Some(p) = progress {
        p.stage("Checking encoded output…");
    }
    let Some(inspected) = inspect_removal_target(job, path)? else {
        return Ok(None);
    };
    let live = capture_quick_review_identity(
        path,
        job.output_fingerprint.as_ref(),
        "Quick-checking encoded output…",
        progress,
    )
    .map_err(|e| format!("Failed verifying encoded output '{}': {e}", path.display()))?;
    if !stat_matches_fingerprint(&inspected, &live) {
        return Err("Output changed during verification; nothing was deleted.".to_string());
    }
    let mut reasons = Vec::new();
    output_quick_review_reasons(job, &live, &mut reasons);
    if !reasons.is_empty() {
        // Review authorizes only this job, operation and live output. A new
        // file at the same path needs new approval, even with identical bytes.
        let payload = (
            "output_deletion_v1",
            &job.id,
            operation,
            path.to_string_lossy(),
            &live.volume_id,
            &live.file_id,
            crate::cleanup::review_content_key(&live),
            &reasons,
        );
        let encoded = serde_json::to_vec(&payload)
            .expect("output deletion review payload is a simple serializable tuple");
        let expected = blake3::hash(&encoded).to_hex().to_string();
        if review_token.map(str::trim) != Some(expected.as_str()) {
            return Err(format!("REPLACE_REVIEW:{expected}:{}", reasons.join("; ")));
        }
    }
    Ok(Some((inspected, live)))
}

/// Safely deletes a job's unused encoded output file (or canceled partial staging file),
/// either moving it to OS Trash (`move_to_trash = true`) or permanently deleting it
/// (`move_to_trash = false`), while preserving the original/replaced source file.
pub fn delete_single_job_output_in_db(
    db: &Database,
    job_id: &str,
    move_to_trash: bool,
) -> Result<String, String> {
    delete_single_job_output_in_db_with_review(db, job_id, move_to_trash, None)
}

/// Safely deletes a job's unused encoded output file (or canceled partial staging file),
/// allowing a real identity mismatch or missing stored fingerprint to proceed only when
/// retried with the exact matching `REPLACE_REVIEW:<token>:<reason>` token.
pub fn delete_single_job_output_in_db_with_review(
    db: &Database,
    job_id: &str,
    move_to_trash: bool,
    review_token: Option<&str>,
) -> Result<String, String> {
    delete_single_job_output_with_progress(db, job_id, move_to_trash, review_token, None)
}

pub(crate) fn delete_single_job_output_with_progress(
    db: &Database,
    job_id: &str,
    move_to_trash: bool,
    review_token: Option<&str>,
    progress: Option<&RemovalTracker<'_>>,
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
        remove_partial_output(db, &job, staged_p, move_to_trash, progress)?;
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
    let operation = if move_to_trash {
        "delete_output_trash"
    } else {
        "delete_output_permanent"
    };
    let dst_p = Path::new(&job.destination_path);
    if let Some((inspected, current_out)) =
        verify_output_for_deletion(&job, dst_p, operation, review_token, progress)?
    {
        if let Some(p) = progress {
            p.stage(if move_to_trash { "Moving encoded output to Trash…" } else { "Deleting encoded output…" });
        }
        require_unchanged_removal_target(&job, dst_p, &inspected)?;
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

/// Validates and normalizes a single-file rename target name (no path separators).
/// If `new_name` omits an extension and `src_path` has one, preserves the original extension.
fn normalize_rename_filename(src_path: &Path, new_name: &str) -> Result<String, String> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("New filename cannot be empty.".to_string());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("Invalid filename.".to_string());
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err("Filename cannot contain path separators.".to_string());
    }
    let has_ext = Path::new(trimmed)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| !e.trim().is_empty());
    if !has_ext {
        if let Some(orig_ext) = src_path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.trim().is_empty())
        {
            return Ok(format!("{trimmed}.{orig_ext}"));
        }
    }
    Ok(trimmed.to_string())
}

fn replace_rel_path_filename(rel_path: &str, new_name: &str) -> String {
    let rel_p = Path::new(rel_path);
    match rel_p.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => parent.join(new_name).to_string_lossy().replace('\\', "/"),
        None => new_name.to_string(),
    }
}

// A queue row authorizes changing the source it recorded, not a later
// occupant of the same path. Never enroll the current file on first use.
fn verified_source_for_change(job: &JobRecord, path: &Path) -> Result<SourceFingerprint, String> {
    const RECOVERY: &str = "Rescan this tab or remove the row and add the intended file again.";
    let saved = job.source_fingerprint.as_ref().ok_or_else(|| {
        format!("No source identity was saved for '{}'. {RECOVERY}", path.display())
    })?;
    let stat = capture_file_stat_identity(path).map_err(|e| format!("{e} {RECOVERY}"))?;
    if saved.file_id.is_empty()
        || saved.volume_id.is_empty()
        || saved.file_id != stat.file_id
        || saved.volume_id != stat.volume_id
        || saved.size_bytes != stat.size_bytes
    {
        return Err(format!("The original file at '{}' changed. {RECOVERY}", path.display()));
    }
    let live = capture_replace_identity(path, saved).map_err(|e| format!("{e} {RECOVERY}"))?;
    if !same_physical_file_identity(saved, &live) || !manual_content_matches(saved, &live) {
        return Err(format!("The original file at '{}' changed. {RECOVERY}", path.display()));
    }
    Ok(live)
}

fn verified_source_for_delete(job: &JobRecord, path: &Path) -> Result<SourceFingerprint, String> {
    const RECOVERY: &str = "Rescan this tab or remove the row and add the intended file again.";
    let saved = job.source_fingerprint.as_ref().ok_or_else(|| {
        format!("No source identity was saved for '{}'. {RECOVERY}", path.display())
    })?;
    let stat = capture_file_stat_identity(path).map_err(|e| format!("{e} {RECOVERY}"))?;
    if saved.file_id.is_empty()
        || saved.volume_id.is_empty()
        || saved.file_id != stat.file_id
        || saved.volume_id != stat.volume_id
        || saved.size_bytes != stat.size_bytes
    {
        return Err(format!("The original file at '{}' changed. {RECOVERY}", path.display()));
    }
    let live = capture_quick_review_identity(path, Some(saved), "", None)
        .map_err(|e| format!("{e} {RECOVERY}"))?;
    if !same_physical_file_identity(saved, &live) || !quick_content_matches(saved, &live) {
        return Err(format!("The original file at '{}' changed. {RECOVERY}", path.display()));
    }
    Ok(live)
}

fn same_recorded_source(row: &JobRecord, normalized: &str, live: &SourceFingerprint) -> bool {
    crate::cleanup::job_references_same_source(row, normalized, Some(live))
        && row.source_fingerprint.as_ref().is_some_and(|saved| {
            same_physical_file_identity(saved, live) && manual_content_matches(saved, live)
        })
}

fn same_recorded_source_quick(row: &JobRecord, normalized: &str, live: &SourceFingerprint) -> bool {
    crate::cleanup::job_references_same_source(row, normalized, Some(live))
        && row.source_fingerprint.as_ref().is_some_and(|saved| {
            same_physical_file_identity(saved, live) && quick_content_matches(saved, live)
        })
}

fn require_unchanged_source(path: &Path, live: &SourceFingerprint) -> Result<(), String> {
    if !stat_matches_fingerprint(&capture_file_stat_identity(path)?, live) {
        return Err(format!("Source changed at '{}'. Rescan this tab before retrying.", path.display()));
    }
    Ok(())
}

fn move_source_exclusive(from: &Path, to: &Path, live: &SourceFingerprint) -> Result<(), String> {
    require_unchanged_source(from, live)?;
    match crate::platform::atomic_publish_no_replace(from, to) {
        PublishOutcome::Published => require_unchanged_source(to, live),
        PublishOutcome::DestinationExists => Err(format!("'{}' already exists.", to.display())),
        PublishOutcome::Error(e) => Err(e),
    }
}

fn rename_source_exclusive(
    from: &Path,
    to: &Path,
    case_only: bool,
    live: &SourceFingerprint,
) -> Result<(), String> {
    if !case_only {
        return move_source_exclusive(from, to, live);
    }
    let temp = from.with_file_name(format!(".ms-rename-{}", Uuid::new_v4()));
    move_source_exclusive(from, &temp, live)?;
    if let Err(e) = move_source_exclusive(&temp, to, live) {
        move_source_exclusive(&temp, from, live).map_err(|rollback| {
            format!("{e} Could not restore the name ({rollback}). Check '{}'.", temp.display())
        })?;
        return Err(e);
    }
    Ok(())
}

/// Renames a job's source video file on disk and updates the job, any sibling rows referencing
/// the same source across tabs, pending destination paths, and catalog/cache entries.
pub fn rename_job_source_in_scheduler(
    sched: &Scheduler,
    job_id: &str,
    new_name: &str,
) -> Result<JobRecord, String> {
    let _guard = sched.cleanup_lock.lock();
    let db = &sched.db;
    let mut job = db
        .get_job(job_id)?
        .ok_or_else(|| "Video item not found.".to_string())?;
    if job.source_path.starts_with("mock://") {
        return Err("Synthetic mock videos cannot be renamed on disk.".to_string());
    }
    if matches!(
        job.status,
        JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
    ) {
        return Err("Cannot rename a video while it is actively processing. Stop it first.".to_string());
    }

    let src_p = PathBuf::from(&job.source_path);
    let final_name = normalize_rename_filename(&src_p, new_name)?;
    let src_dir = src_p
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let new_path = src_dir.join(&final_name);

    let old_file_name = src_p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if old_file_name == final_name {
        return Ok(job);
    }

    let all_jobs = db.list_all_jobs()?;
    let norm_src = crate::catalog::normalize_display_path(&src_p);
    let src_fp = verified_source_for_change(&job, &src_p)?;

    for sibling in &all_jobs {
        if matches!(
            sibling.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        ) && crate::cleanup::job_references_same_source(sibling, &norm_src, Some(&src_fp))
        {
            return Err("Cannot rename while another tab is actively encoding this video.".to_string());
        }
    }

    let is_case_only_rename = old_file_name.to_lowercase() == final_name.to_lowercase()
        && crate::platform::paths_refer_to_same_file(&src_p, &new_path);
    if !is_case_only_rename && new_path.try_exists().map_err(|e| e.to_string())? {
        return Err(format!("A file named '{final_name}' already exists in this folder."));
    }

    let now = Utc::now().timestamp();
    let new_path_str = new_path.to_string_lossy().to_string();
    let old_src_str = job.source_path.clone();
    let mut reserved = db.list_all_destination_paths()?;
    let mut queue_cache: HashMap<String, Option<QueueTab>> = HashMap::new();

    let update_row = |row: &mut JobRecord,
                      reserved: &mut HashSet<String>,
                      queue_cache: &mut HashMap<String, Option<QueueTab>>| {
        let was_same_dest = row.destination_path == row.source_path;
        row.source_path = new_path_str.clone();
        row.source_rel_path = replace_rel_path_filename(&row.source_rel_path, &final_name);
        row.source_fingerprint = Some(src_fp.clone());
        if !matches!(row.status, JobStatus::Completed | JobStatus::BelowSavingsTarget) {
            if was_same_dest || row.output_mode == OutputMode::ReplaceOriginal {
                reserved.remove(&row.destination_path.to_ascii_lowercase());
                row.destination_path = new_path_str.clone();
                reserved.insert(new_path_str.to_ascii_lowercase());
            } else {
                let q_opt = queue_cache
                    .entry(row.queue_id.clone())
                    .or_insert_with(|| db.get_queue(&row.queue_id).ok().flatten());
                if let Some(q) = q_opt {
                    reserved.remove(&row.destination_path.to_ascii_lowercase());
                    let dest_root = q
                        .destination_root
                        .as_deref()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| {
                            derive_destination_root_from_job(
                                Path::new(&row.destination_path),
                                Path::new(&row.source_rel_path),
                            )
                        });
                    if let Ok(resolved) = resolve_destination_path_with_config(
                        &new_path,
                        Path::new(&row.source_rel_path),
                        &dest_root,
                        &row.recipe,
                        &q.output_config,
                        reserved,
                    ) {
                        row.destination_path = resolved.to_string_lossy().to_string();
                    }
                }
            }
        }
        row.updated_at = now;
    };

    update_row(&mut job, &mut reserved, &mut queue_cache);
    let mut updates = vec![job.clone()];
    for mut sibling in all_jobs {
        if sibling.id != job.id && same_recorded_source(&sibling, &norm_src, &src_fp) {
            update_row(&mut sibling, &mut reserved, &mut queue_cache);
            updates.push(sibling);
        }
    }

    rename_source_exclusive(&src_p, &new_path, is_case_only_rename, &src_fp)?;
    if let Err(e) = db.upsert_jobs_batch(&updates) {
        rename_source_exclusive(&new_path, &src_p, is_case_only_rename, &src_fp)
            .map_err(|rollback| format!("Could not save the rename ({e}) or restore the original name ({rollback}). Check '{}'.", new_path.display()))?;
        return Err(format!("Could not save the rename ({e}). The original name was restored."));
    }

    if let Err(e) = crate::catalog::rebind_replaced_catalog_location(db, &src_p, &new_path, &src_fp) {
        eprintln!("[media-shack] rebind_replaced_catalog_location failed for {}: {e}", new_path.display());
    }
    crate::cache::purge_owner(db, "source", &old_src_str);
    sched.previews.mark_sample_stale_if_matching(&job.id);
    sched.emit_snapshot_changed();
    Ok(job)
}

/// Deletes source video files on disk (either moving to OS Trash or permanently deleting)
/// and removes the corresponding job rows from the tab/database.
pub fn delete_job_sources_in_scheduler(
    sched: &Scheduler,
    job_ids: &[String],
    move_to_trash: bool,
) -> Result<BatchJobOutcomes, String> {
    let _guard = sched.cleanup_lock.lock();
    let db = &sched.db;
    let all_jobs = db.list_all_jobs()?;
    let mut results = Vec::with_capacity(job_ids.len());
    let mut removed_rows = HashMap::<String, String>::new();
    let mut touched_queues: HashSet<String> = HashSet::new();

    for jid in job_ids {
        if let Some(msg) = removed_rows.get(jid) {
            results.push((jid.clone(), Ok(msg.clone())));
            continue;
        }
        let Some(job) = db.get_job(jid)? else {
            results.push((jid.clone(), Err("Video item not found.".to_string())));
            continue;
        };
        if job.source_path.starts_with("mock://") {
            results.push((jid.clone(), db.delete_job(jid).map(|_| "Removed mock item".to_string())));
            continue;
        }
        if matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        ) {
            results.push((
                jid.clone(),
                Err("Cannot delete while actively processing. Stop it first.".to_string()),
            ));
            continue;
        }

        let src_p = PathBuf::from(&job.source_path);
        let norm_src = crate::catalog::normalize_display_path(&src_p);
        let src_fp = match verified_source_for_delete(&job, &src_p) {
            Ok(fp) => fp,
            Err(e) => {
                results.push((jid.clone(), Err(e)));
                continue;
            }
        };
        let active_sibling = all_jobs.iter().any(|s| {
            s.id != job.id
                && matches!(
                    s.status,
                    JobStatus::Probing
                        | JobStatus::Encoding
                        | JobStatus::Verifying
                        | JobStatus::Publishing
                )
                && crate::cleanup::job_references_same_source(s, &norm_src, Some(&src_fp))
        });
        if active_sibling {
            results.push((
                jid.clone(),
                Err("Cannot delete while another tab is actively encoding this video.".to_string()),
            ));
            continue;
        }

        match is_file_protected(db, Some(&src_p), Some(&src_fp)) {
            Ok(true) => {
                results.push((
                    jid.clone(),
                    Err("Protected file — unlock it before deleting.".to_string()),
                ));
                continue;
            }
            Ok(false) => {}
            Err(e) => {
                results.push((
                    jid.clone(),
                    Err(format!("Cannot verify protection state ({e}); kept safely.")),
                ));
                continue;
            }
        }

        let delete_res = require_unchanged_source(&src_p, &src_fp).and_then(|_| {
            if move_to_trash {
                move_to_recoverable_trash_verified(&src_p, &src_fp)
                    .map(|_| "Moved to Trash".to_string())
            } else {
                std::fs::remove_file(&src_p)
                    .map(|_| "Permanently deleted".to_string())
                    .map_err(|e| format!("Failed deleting '{}': {e}", src_p.display()))
            }
        });

        match delete_res {
            Ok(msg) => {
                touched_queues.insert(job.queue_id.clone());
                let mut ids = vec![jid.clone()];
                for sibling in &all_jobs {
                    if sibling.id != job.id
                        && sibling.status != JobStatus::Completed
                        && same_recorded_source_quick(sibling, &norm_src, &src_fp)
                    {
                        touched_queues.insert(sibling.queue_id.clone());
                        ids.push(sibling.id.clone());
                    }
                }
                crate::cache::purge_owner(db, "source", &job.source_path);
                match db.delete_jobs_batch(&ids) {
                    Ok(()) => {
                        for id in ids {
                            removed_rows.insert(id, msg.clone());
                        }
                        results.push((jid.clone(), Ok(msg)));
                    }
                    Err(e) => results.push((jid.clone(), Err(format!(
                        "{msg}, but the queue rows could not be removed ({e}). Rescan this tab."
                    )))),
                }
            }
            Err(e) => results.push((jid.clone(), Err(e))),
        }
    }

    for qid in touched_queues {
        if let Ok(Some(mut q)) = db.get_queue(&qid) {
            if q.is_running && !db.queue_has_waiting_jobs(&qid)? {
                q.is_running = false;
                q.pause_after_current = false;
                q.waiting_reason = None;
                if let Err(e) = db.upsert_queue(&q) {
                    eprintln!("[media-shack] upsert_queue failed for {}: {e}", q.id);
                }
            }
        }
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

