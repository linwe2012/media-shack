#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use crate::db::{CleanupIntentRecord, Database};
use crate::models::*;
use crate::platform::{
    capture_file_identity, capture_file_identity_with_blake3, check_trash_support,
    move_to_recoverable_trash_verified,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

fn persist_job_logged(db: &Database, job: &JobRecord, context: &str) {
    if let Err(err) = db.upsert_job(job) {
        eprintln!(
            "[media-shack] cleanup: failed to persist job {} ({context}): {err}",
            job.id
        );
    }
}

fn delete_job_logged(db: &Database, job_id: &str, context: &str) {
    if let Err(err) = db.delete_job(job_id) {
        eprintln!("[media-shack] cleanup: failed to delete job {job_id} ({context}): {err}");
    }
}

fn update_cleanup_intent_logged(
    db: &Database,
    action_id: &str,
    status: &str,
    error: Option<&str>,
) {
    if let Err(err) = db.update_cleanup_intent(action_id, status, error) {
        eprintln!(
            "[media-shack] cleanup: failed to update cleanup intent {action_id} to '{status}': {err}"
        );
    }
}
use uuid::Uuid;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ConsentSourceItem {
    pub job_id: String,
    pub source_path: String,
    pub file_id: String,
    pub size_bytes: u64,
    pub recipe_json: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReviewedTrashPlanPayload {
    pub queue_id: Option<String>,
    pub queue_name: Option<String>,
    pub removal_reason: RemovalReason,
    pub items: Vec<TrashPreviewItem>,
    // Older plans cannot tell a reviewed non-exact choice from an exact
    // group that disappeared. Never infer permission from a missing binding.
    #[serde(default)]
    library_targets: HashMap<String, ReviewedLibraryTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum ReviewedLibraryTarget {
    NonExact,
    Exact { group_id: String, full_blake3: String },
}

fn reviewed_library_target(
    group: Option<&crate::duplicates::DuplicateGroup>,
    full_blake3: Option<&str>,
) -> Option<ReviewedLibraryTarget> {
    let Some(group) = group else {
        return Some(ReviewedLibraryTarget::NonExact);
    };
    let hash = full_blake3.filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))?;
    // A display ID alone cannot prove that membership is unchanged. Bind
    // the entire exact component independently of its presentation order.
    let mut edges: Vec<_> = group
        .edges
        .iter()
        .map(|edge| (&edge.id, &edge.file_key_a, &edge.file_key_b))
        .collect();
    if edges.is_empty() {
        return None;
    }
    edges.sort_unstable();
    let group_id = blake3::hash(&serde_json::to_vec(&edges).ok()?)
        .to_hex()
        .to_string();
    Some(ReviewedLibraryTarget::Exact {
        group_id,
        full_blake3: hash.to_owned(),
    })
}

fn matches_library_review(
    reviewed: Option<&ReviewedLibraryTarget>,
    group: Option<&crate::duplicates::DuplicateGroup>,
    catalog_hash: Option<&str>,
) -> bool {
    reviewed.is_some() && reviewed_library_target(group, catalog_hash).as_ref() == reviewed
}

/// Fail-closed check of Protected status across path, `(volume_id, file_id)`, and `ws_job_decisions`.
/// Any database/JSON read error returns `Err` so callers never treat an unreadable protection table as unprotected.
pub fn is_file_protected(
    db: &Database,
    path: Option<&Path>,
    fp: Option<&SourceFingerprint>,
) -> Result<bool, String> {
    let entries: Vec<ProtectedSourceRecord> =
        db.get_workspace_json_strict("ws_protected_entries")?;
    let legacy_paths: Vec<String> = db.get_workspace_json_strict("ws_protected_sources")?;
    let dec_map: HashMap<String, String> = db.get_workspace_json_strict("ws_job_decisions")?;

    let path_str = path.map(crate::catalog::normalize_display_path);
    let raw_path_str = path.map(|p| p.to_string_lossy().to_string());

    if path_str.is_none() {
        if let Some(f) = fp {
            if entries
                .iter()
                .any(|e| !e.file_id.is_empty() && e.file_id == f.file_id && e.volume_id == f.volume_id)
            {
                return Ok(true);
            }
        }
    }
    if let Some(ref norm) = path_str {
        if entries.iter().any(|e| &e.path == norm) || legacy_paths.iter().any(|p| p == norm) {
            return Ok(true);
        }
    }
    if let Some(ref raw) = raw_path_str {
        if entries.iter().any(|e| &e.path == raw) || legacy_paths.iter().any(|p| p == raw) {
            return Ok(true);
        }
    }

    // Check job-level `protected` decisions across all queues too (fail closed on DB read error)
    if !dec_map.values().any(|s| s == "protected") {
        return Ok(false);
    }
    let all_jobs = db.list_all_jobs()?;
    for j in all_jobs {
        if dec_map.get(&j.id).map(|s| s.as_str()) != Some("protected") {
            continue;
        }
        if let Some(ref norm) = path_str {
            if crate::catalog::normalize_display_path(Path::new(&j.source_path)) == *norm {
                return Ok(true);
            }
        } else if let (Some(f), Some(ref jfp)) = (fp, &j.source_fingerprint) {
            if jfp.file_id == f.file_id && jfp.volume_id == f.volume_id {
                return Ok(true);
            }
        }
    }

    Ok(false)
}

pub fn update_protected_entries_after_move(
    db: &Database,
    old_path: &str,
    new_path: &str,
    new_fp: Option<&SourceFingerprint>,
) -> Result<(), String> {
    let mut entries: Vec<ProtectedSourceRecord> =
        db.get_workspace_json_strict("ws_protected_entries")?;
    let mut legacy_paths: Vec<String> = db.get_workspace_json_strict("ws_protected_sources")?;
    let mut changed = false;

    for e in &mut entries {
        let matched = e.path == old_path
            || new_fp
                .map(|f| e.file_id == f.file_id && e.volume_id == f.volume_id)
                .unwrap_or(false);
        if matched {
            e.path = new_path.to_string();
            if let Some(f) = new_fp {
                e.volume_id = f.volume_id.clone();
                e.file_id = f.file_id.clone();
            }
            changed = true;
        }
    }
    for p in &mut legacy_paths {
        if p == old_path {
            *p = new_path.to_string();
            changed = true;
        }
    }
    if changed {
        db.set_workspace_json("ws_protected_entries", &entries)?;
        db.set_workspace_json("ws_protected_sources", &legacy_paths)?;
    }
    Ok(())
}

pub fn sync_protection_entry(
    db: &Database,
    path: &Path,
    protect: bool,
    exclude_job_id: Option<&str>,
) -> Result<(), String> {
    let mut entries: Vec<ProtectedSourceRecord> =
        db.get_workspace_json_strict("ws_protected_entries")?;
    let mut legacy_paths: Vec<String> = db.get_workspace_json_strict("ws_protected_sources")?;
    let dec_map: HashMap<String, String> = db.get_workspace_json_strict("ws_job_decisions")?;
    let path_str = path.to_string_lossy().to_string();
    let norm_path = crate::catalog::normalize_display_path(path);
    let fp = capture_file_identity(path).ok();

    if protect {
        if !legacy_paths.contains(&path_str) {
            legacy_paths.push(path_str.clone());
        }
        if let Some(ref f) = fp {
            if !entries
                .iter()
                .any(|e| e.file_id == f.file_id && e.volume_id == f.volume_id)
            {
                entries.push(ProtectedSourceRecord {
                    volume_id: f.volume_id.clone(),
                    file_id: f.file_id.clone(),
                    path: norm_path,
                });
            }
        } else if !entries
            .iter()
            .any(|e| e.path == norm_path || e.path == path_str)
        {
            entries.push(ProtectedSourceRecord {
                volume_id: String::new(),
                file_id: String::new(),
                path: norm_path,
            });
        }
    } else {
        let all_jobs = db.list_all_jobs()?;
        let still_protected = all_jobs.iter().any(|j| {
            if exclude_job_id == Some(j.id.as_str()) {
                return false;
            }
            if dec_map.get(&j.id).map(|s| s.as_str()) != Some("protected") {
                return false;
            }
            j.source_path == path_str
                || crate::catalog::normalize_display_path(Path::new(&j.source_path)) == norm_path
        });
        if !still_protected {
            legacy_paths.retain(|p| p != &path_str && p != &norm_path);
            entries.retain(|e| {
                if e.path == path_str || e.path == norm_path {
                    return false;
                }
                if let Some(ref f) = fp {
                    if !e.file_id.is_empty() && e.file_id == f.file_id && e.volume_id == f.volume_id
                    {
                        return false;
                    }
                }
                true
            });
        }
    }

    db.set_workspace_json("ws_protected_entries", &entries)?;
    db.set_workspace_json("ws_protected_sources", &legacy_paths)?;
    Ok(())
}

fn fingerprint_content_matches_or_refresh(
    stored: &SourceFingerprint,
    live: &SourceFingerprint,
) -> Option<SourceFingerprint> {
    // A remount can change the volume and all file IDs. On the same volume,
    // however, a new ID means a different file, even if it is a byte-for-byte
    // copy with the original timestamps. Never refresh that replacement silently.
    if stored.volume_id == live.volume_id && stored.file_id != live.file_id {
        return None;
    }
    let content_ok = live.size_bytes == stored.size_bytes
        && live.mtime_ns == stored.mtime_ns
        && live.head_hash == stored.head_hash
        && (stored.full_blake3.is_none() || live.full_blake3 == stored.full_blake3)
        && (stored.sampled_blake3.is_none()
            || live.sampled_blake3.is_none()
            || live.sampled_blake3 == stored.sampled_blake3);
    if content_ok {
        let mut fresh = live.clone();
        if fresh.full_blake3.is_none() {
            fresh.full_blake3 = stored.full_blake3.clone();
        }
        if fresh.sampled_blake3.is_none() {
            fresh.sampled_blake3 = stored.sampled_blake3.clone();
        }
        return Some(fresh);
    }
    None
}

pub(crate) fn job_references_same_source(
    other: &JobRecord,
    norm_path: &str,
    _fp: Option<&SourceFingerprint>,
) -> bool {
    crate::catalog::normalize_display_path(Path::new(&other.source_path)) == norm_path
}

pub fn find_blocking_job_reference(
    all_jobs: &[JobRecord],
    exclude_job_id: Option<&str>,
    exclude_job_ids: Option<&HashSet<String>>,
    path: &Path,
    fp: Option<&SourceFingerprint>,
    is_unattended: bool,
    owner_job_cleanup_policy: Option<CleanupPolicy>,
) -> Option<String> {
    let norm = crate::catalog::normalize_display_path(path);
    for other in all_jobs {
        if exclude_job_id == Some(other.id.as_str()) {
            continue;
        }
        if exclude_job_ids
            .map(|s| s.contains(&other.id))
            .unwrap_or(false)
        {
            continue;
        }
        if !job_references_same_source(other, &norm, fp) {
            continue;
        }
        // Hold the source while a sibling is currently scheduled or running.
        // During unattended cleanup, also hold the source while any retryable
        // sibling still needs it; manual replacement can rebind terminal and
        // passive rows to the replacement after the atomic swap.
        let other_needs_source = matches!(
            other.status,
            JobStatus::Queued
                | JobStatus::Probing
                | JobStatus::Ready
                | JobStatus::Encoding
                | JobStatus::Verifying
                | JobStatus::Publishing
        ) || (is_unattended
            && matches!(
                other.status,
                JobStatus::NeedsAttention
                    | JobStatus::Failed
                    | JobStatus::Canceled
                    | JobStatus::Interrupted
            ));
        if other_needs_source {
            return Some(format!(
                "Source is still referenced by job '{}' ({:?}).",
                other.source_rel_path, other.status
            ));
        }
        if is_unattended {
            if let Some(pol) = owner_job_cleanup_policy {
                if other.cleanup_policy != pol {
                    return Some("Multiple jobs share this source with conflicting cleanup policies; manual review required.".to_string());
                }
            }
        }
    }
    None
}

pub fn evaluate_cleanup_eligibility(
    job: &JobRecord,
    all_jobs: &[JobRecord],
    is_unattended: bool,
) -> (bool, Option<String>) {
    if job.status != JobStatus::Completed {
        return (
            false,
            Some(format!(
                "Only Completed jobs are eligible for cleanup (current status: {:?}).",
                job.status
            )),
        );
    }
    if is_unattended && !job.full_decode_verified {
        return (
            false,
            Some(
                "Full A/V decode verification of the output is required before source cleanup."
                    .to_string(),
            ),
        );
    }
    if job.output_bytes.unwrap_or(0) == 0 {
        return (
            false,
            Some("Verified output size is missing or zero.".to_string()),
        );
    }
    if job.output_fingerprint.is_none() {
        return (
            false,
            Some("Verified output identity fingerprint is missing (older or incomplete record); keeping original.".to_string()),
        );
    }
    let Some(ref src_fp) = job.source_fingerprint else {
        return (
            false,
            Some("Source file identity fingerprint was not recorded.".to_string()),
        );
    };
    if src_fp.link_count > 1 {
        return (
            false,
            Some("File has multiple hard links (ambiguous identity).".to_string()),
        );
    }

    if is_unattended {
        if job.cleanup_policy != CleanupPolicy::TrashAfterEachFile {
            return (
                false,
                Some("Job policy does not authorize unattended cleanup.".to_string()),
            );
        }
        if let Some(ref plan) = job.plan {
            if plan.has_omitted_tracks || plan.has_approved_conversions {
                return (
                    false,
                    Some("Jobs with omitted tracks or lossy track conversions are excluded from automatic cleanup.".to_string()),
                );
            }
        }
        if job.consent_id.is_none() {
            return (
                false,
                Some("Missing explicit batch cleanup consent for this job.".to_string()),
            );
        }
    }

    if let Some(reason) = find_blocking_job_reference(
        all_jobs,
        Some(&job.id),
        None,
        Path::new(&job.source_path),
        Some(src_fp),
        is_unattended,
        Some(job.cleanup_policy),
    ) {
        return (false, Some(reason));
    }

    (true, None)
}

pub fn verify_batch_consent(db: &Database, job: &JobRecord) -> Result<(), String> {
    let cid = job
        .consent_id
        .as_deref()
        .ok_or_else(|| "No cleanup consent bound to this job.".to_string())?;
    let (c_qid, c_bid, manifest_json) = db
        .get_cleanup_consent(cid)?
        .ok_or_else(|| "Cleanup consent record not found.".to_string())?;
    if c_qid != job.queue_id || c_bid != job.batch_id {
        return Err("Consent does not match this queue and batch.".to_string());
    }
    let items: Vec<ConsentSourceItem> = serde_json::from_str(&manifest_json)
        .map_err(|e| format!("Invalid consent manifest: {e}"))?;
    let recipe_json = serde_json::to_string(&job.recipe).unwrap_or_default();
    let norm_src = crate::catalog::normalize_display_path(Path::new(&job.source_path));

    let matched = items.iter().any(|it| {
        it.job_id == job.id
            && crate::catalog::normalize_display_path(Path::new(&it.source_path)) == norm_src
            && it.size_bytes == job.input_bytes
            && it.recipe_json == recipe_json
    });
    if !matched {
        return Err("Source file or recipe was added/modified after batch consent.".to_string());
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct CleanupDiscoveryMetrics {
    pub decoded_job_records: usize,
    pub trash_probes: usize,
}

pub fn build_cleanup_candidates(
    db: &Database,
    queue_id: &str,
) -> Result<Vec<CleanupCandidate>, String> {
    build_cleanup_candidates_for_jobs(db, queue_id, None)
}

pub fn build_cleanup_candidates_for_jobs(
    db: &Database,
    queue_id: &str,
    selected_job_ids: Option<&[String]>,
) -> Result<Vec<CleanupCandidate>, String> {
    let (candidates, _) =
        build_cleanup_candidates_for_jobs_with_metrics(db, queue_id, selected_job_ids)?;
    Ok(candidates)
}

/// Bounded cleanup candidate discovery: when `selected_job_ids` is provided, decodes only the
/// selected jobs plus targeted cross-queue references to those same sources, and probes Trash
/// availability once per distinct source volume/parent directory.
pub fn build_cleanup_candidates_for_jobs_with_metrics(
    db: &Database,
    queue_id: &str,
    selected_job_ids: Option<&[String]>,
) -> Result<(Vec<CleanupCandidate>, CleanupDiscoveryMetrics), String> {
    let mut metrics = CleanupDiscoveryMetrics::default();
    let target_jobs: Vec<JobRecord> = match selected_job_ids {
        Some(ids) => {
            let fetched = db.list_jobs_by_ids(ids)?;
            metrics.decoded_job_records += fetched.len();
            fetched
                .into_iter()
                .filter(|j| j.queue_id == queue_id && j.status == JobStatus::Completed)
                .collect()
        }
        None => {
            let fetched = db.list_completed_jobs_for_queue(queue_id)?;
            metrics.decoded_job_records += fetched.len();
            fetched
        }
    };

    if target_jobs.is_empty() {
        return Ok((Vec::new(), metrics));
    }

    let mut source_paths_set: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut file_ids_set: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut target_id_set: std::collections::HashSet<String> = std::collections::HashSet::new();
    for j in &target_jobs {
        target_id_set.insert(j.id.clone());
        if !j.source_path.is_empty() {
            source_paths_set.insert(j.source_path.clone());
        }
        if let Some(ref fp) = j.source_fingerprint {
            if !fp.file_id.is_empty() {
                file_ids_set.insert(fp.file_id.clone());
            }
        }
    }

    let source_paths: Vec<String> = source_paths_set.into_iter().collect();
    let file_ids: Vec<String> = file_ids_set.into_iter().collect();
    let ref_jobs = db.list_jobs_referencing_sources(&source_paths, &file_ids)?;
    let extra_refs = ref_jobs
        .iter()
        .filter(|j| !target_id_set.contains(&j.id))
        .count();
    metrics.decoded_job_records += extra_refs;

    let mut trash_cache: std::collections::HashMap<String, (bool, Option<String>)> =
        std::collections::HashMap::new();
    let mut out = Vec::with_capacity(target_jobs.len());

    for j in &target_jobs {
        let (mut eligible, mut reason) = evaluate_cleanup_eligibility(j, &ref_jobs, false);
        if eligible {
            match is_file_protected(
                db,
                Some(Path::new(&j.source_path)),
                j.source_fingerprint.as_ref(),
            ) {
                Ok(true) => {
                    eligible = false;
                    reason = Some(
                        "Protected source ★ — original is locked against cleanup.".to_string(),
                    );
                }
                Ok(false) => {}
                Err(e) => {
                    eligible = false;
                    reason = Some(format!("Cannot verify protection state safely: {e}"));
                }
            }
        }
        let vol_id = j
            .source_fingerprint
            .as_ref()
            .map(|f| f.volume_id.clone())
            .unwrap_or_else(|| "unknown".to_string());
        let trash_cache_key = if vol_id != "unknown" && !vol_id.is_empty() {
            format!("vol:{vol_id}")
        } else {
            Path::new(&j.source_path)
                .parent()
                .map(|p| format!("dir:{}", p.to_string_lossy()))
                .unwrap_or_else(|| format!("path:{}", j.source_path))
        };
        let (trash_supported, trash_note) = if let Some(cached) = trash_cache.get(&trash_cache_key)
        {
            cached.clone()
        } else {
            metrics.trash_probes += 1;
            let probed = match check_trash_support(Path::new(&j.source_path)) {
                Ok(true) => (true, None),
                Ok(false) => (
                    false,
                    Some("Recoverable OS Trash is not supported on this volume (direct permanent delete required).".to_string()),
                ),
                Err(e) => (false, Some(e)),
            };
            trash_cache.insert(trash_cache_key, probed.clone());
            probed
        };
        let codec_label = if j.recipe.family == PresetFamily::Remux {
            format!("Remux ({})", j.recipe.container.ext().to_uppercase())
        } else {
            format!(
                "{} / {} (CRF {})",
                j.recipe.codec.display_name(),
                j.recipe.container.ext().to_uppercase(),
                j.recipe.crf
            )
        };
        let has_approved_conversions = j
            .plan
            .as_ref()
            .map(|p| p.has_approved_conversions || p.has_omitted_tracks)
            .unwrap_or(false);

        out.push(CleanupCandidate {
            job_id: j.id.clone(),
            queue_id: j.queue_id.clone(),
            source_path: j.source_path.clone(),
            output_path: j.destination_path.clone(),
            input_bytes: j.input_bytes,
            output_bytes: j.output_bytes.unwrap_or(0),
            source_volume_id: vol_id,
            codec_label,
            full_decode_verified: j.full_decode_verified,
            eligible,
            ineligibility_reason: reason,
            has_approved_conversions,
            cleanup_outcome: j.cleanup_outcome,
            trash_supported,
            trash_note,
        });
    }
    Ok((out, metrics))
}

pub fn execute_cleanup_for_job(
    db: &Database,
    ffmpeg_path: Option<&Path>,
    job_id: &str,
    is_unattended: bool,
) -> Result<JobRecord, String> {
    execute_cleanup_for_job_with_options(db, ffmpeg_path, job_id, is_unattended, false)
}

fn guard_legacy_video(db: &Database, ffmpeg: Option<&Path>, job: &JobRecord) -> Result<(), String> {
    if !crate::verify::needs_coverage(job) { return Ok(()); }
    let explicit = db.get_setting::<String>("ffprobe_path")?;
    let probe = explicit.map(std::path::PathBuf::from).or_else(|| ffmpeg.map(|path| {
        path.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" })
    }));
    crate::verify::require_existing_coverage(job, probe.as_deref(), Path::new(&job.destination_path))
}

pub fn execute_cleanup_for_job_with_options(
    db: &Database,
    ffmpeg_path: Option<&Path>,
    job_id: &str,
    is_unattended: bool,
    allow_permanent_delete: bool,
) -> Result<JobRecord, String> {
    let all_jobs = db.list_all_jobs()?;
    let mut job = all_jobs
        .iter()
        .find(|j| j.id == job_id)
        .cloned()
        .ok_or_else(|| "Job not found".to_string())?;

    if job.cleanup_outcome == CleanupOutcome::Trashed {
        return Ok(job);
    }
    if let Err(e) = guard_legacy_video(db, ffmpeg_path, &job) {
        return Err(record_cleanup_abort(db, &mut job, CleanupOutcome::Skipped, e));
    }

    // Fail-closed Protected ★ verification (applies to BOTH manual and unattended cleanup)
    match is_file_protected(
        db,
        Some(Path::new(&job.source_path)),
        job.source_fingerprint.as_ref(),
    ) {
        Ok(true) => {
            let msg = "Protected source ★ — marked protected after consent or across tabs; keeping original.".to_string();
            job.cleanup_outcome = CleanupOutcome::Skipped;
            job.cleanup_error = Some(msg.clone());
            persist_job_logged(db, &job, "cleanup status");
            return Err(msg);
        }
        Ok(false) => {}
        Err(e) => {
            let msg = format!("Protection check failed ({e}); keeping original for safety.");
            job.cleanup_outcome = CleanupOutcome::Skipped;
            job.cleanup_error = Some(msg.clone());
            persist_job_logged(db, &job, "cleanup status");
            return Err(msg);
        }
    }

    // If manual review is requested on a job that didn't have full_decode_verified yet, run full decode first!
    if !is_unattended && !job.full_decode_verified && job.status == JobStatus::Completed {
        if let Some(ff) = ffmpeg_path {
            let out_p = Path::new(&job.destination_path);
            if let Err(e) = crate::verify::run_full_decode_check(ff, out_p) {
                let msg = format!("Full output decode check failed: {e}");
                job.cleanup_outcome = CleanupOutcome::Failed;
                job.cleanup_error = Some(msg.clone());
                persist_job_logged(db, &job, "cleanup status");
                return Err(msg);
            }
            job.full_decode_verified = true;
            persist_job_logged(db, &job, "cleanup status");
        }
    }

    let (eligible, reason) = evaluate_cleanup_eligibility(&job, &all_jobs, is_unattended);
    if !eligible {
        let msg = reason.unwrap_or_else(|| "Job is ineligible for source cleanup.".to_string());
        job.cleanup_outcome = CleanupOutcome::Skipped;
        job.cleanup_error = Some(msg.clone());
        persist_job_logged(db, &job, "cleanup status");
        return Err(msg);
    }

    if is_unattended {
        if let Err(e) = verify_batch_consent(db, &job) {
            job.cleanup_outcome = CleanupOutcome::Skipped;
            job.cleanup_error = Some(e.clone());
            persist_job_logged(db, &job, "cleanup status");
            return Err(e);
        }
    }

    let out_path = std::path::PathBuf::from(&job.destination_path);
    let src_path = std::path::PathBuf::from(&job.source_path);
    let stored_src_fp = job
        .source_fingerprint
        .clone()
        .ok_or_else(|| "Missing source fingerprint".to_string())?;
    let recorded_out_fp = job
        .output_fingerprint
        .clone()
        .ok_or_else(|| "Missing verified output fingerprint".to_string())?;

    // Recheck verified output presence & full identity/content fingerprint
    let live_out_fp = if recorded_out_fp.full_blake3.is_some() {
        capture_file_identity_with_blake3(&out_path)
    } else {
        capture_file_identity(&out_path)
    }
    .map_err(|e| {
        let msg = format!("Verified output missing or unreadable before cleanup: {e}");
        job.cleanup_outcome = CleanupOutcome::Failed;
        job.cleanup_error = Some(msg.clone());
        persist_job_logged(db, &job, "cleanup status");
        msg
    })?;

    if Some(live_out_fp.size_bytes) != job.output_bytes {
        let msg = format!(
            "Verified output size changed since publication (expected {:?}, got {}). Keeping original.",
            job.output_bytes, live_out_fp.size_bytes
        );
        job.cleanup_outcome = CleanupOutcome::Failed;
        job.cleanup_error = Some(msg.clone());
        persist_job_logged(db, &job, "cleanup status");
        return Err(msg);
    }
    let out_fp = match fingerprint_content_matches_or_refresh(&recorded_out_fp, &live_out_fp) {
        Some(fresh) => fresh,
        None => {
            let msg = format!(
                "{} Keeping original.",
                describe_fingerprint_diff("Verified output", &recorded_out_fp, &live_out_fp)
            );
            job.cleanup_outcome = CleanupOutcome::Failed;
            job.cleanup_error = Some(msg.clone());
            persist_job_logged(db, &job, "cleanup status");
            return Err(msg);
        }
    };

    // Recheck source content and same-volume identity at the authorized path.
    let live_src_fp = capture_matching_identity(&src_path, Some(&stored_src_fp)).map_err(|e| {
        let msg = format!("Source file missing or unreadable before cleanup: {e}");
        job.cleanup_outcome = CleanupOutcome::Failed;
        job.cleanup_error = Some(msg.clone());
        persist_job_logged(db, &job, "cleanup status");
        msg
    })?;
    if live_src_fp.link_count > 1 {
        let msg = "File has multiple hard links (ambiguous identity). Keeping original.".to_string();
        job.cleanup_outcome = CleanupOutcome::Skipped;
        job.cleanup_error = Some(msg.clone());
        persist_job_logged(db, &job, "cleanup status");
        return Err(msg);
    }
    let Some(src_fp) = fingerprint_content_matches_or_refresh(&stored_src_fp, &live_src_fp)
    else {
        let msg = format!(
            "{} Keeping original.",
            describe_fingerprint_diff("Source file", &stored_src_fp, &live_src_fp)
        );
        job.cleanup_outcome = CleanupOutcome::Failed;
        job.cleanup_error = Some(msg.clone());
        persist_job_logged(db, &job, "cleanup status");
        return Err(msg);
    };
    job.source_fingerprint = Some(src_fp.clone());
    job.output_fingerprint = Some(out_fp.clone());

    // Never allow source and output to alias each other
    if out_fp.file_id == src_fp.file_id || out_path == src_path {
        let msg =
            "Source and verified output share the same file identity (alias). Keeping original."
                .to_string();
        job.cleanup_outcome = CleanupOutcome::Failed;
        job.cleanup_error = Some(msg.clone());
        persist_job_logged(db, &job, "cleanup status");
        return Err(msg);
    }

    // Verify Trash support on source volume (allow permanent delete ONLY on explicit manual consent)
    let trash_ok = match check_trash_support(&src_path) {
        Ok(true) => true,
        Ok(false) => {
            if !is_unattended && allow_permanent_delete {
                false
            } else {
                let e = "Recoverable OS Trash is not supported on this volume.".to_string();
                job.cleanup_outcome = CleanupOutcome::Failed;
                job.cleanup_error = Some(e.clone());
                persist_job_logged(db, &job, "cleanup status");
                return Err(e);
            }
        }
        Err(e) => {
            if !is_unattended && allow_permanent_delete {
                false
            } else {
                job.cleanup_outcome = CleanupOutcome::Failed;
                job.cleanup_error = Some(e.clone());
                persist_job_logged(db, &job, "cleanup status");
                return Err(e);
            }
        }
    };

    // Persist intent before deleting / calling OS Trash
    let action_id = Uuid::new_v4().to_string();
    let intent = CleanupIntentRecord {
        action_id: action_id.clone(),
        job_id: job.id.clone(),
        queue_id: job.queue_id.clone(),
        batch_id: job.batch_id.clone(),
        source_path: job.source_path.clone(),
        source_volume_id: src_fp.volume_id.clone(),
        source_file_id: src_fp.file_id.clone(),
        source_size: src_fp.size_bytes,
        verified_output_path: job.destination_path.clone(),
        verified_output_file_id: out_fp.file_id.clone(),
        consent_id: job.consent_id.clone(),
        state: "intent_created".to_string(),
        error_message: None,
    };
    db.save_cleanup_intent(&intent)?;
    db.update_cleanup_intent(&action_id, "executing", None)?;

    let removal_res = if trash_ok {
        move_to_recoverable_trash_verified(&src_path, &src_fp)
    } else {
        // Re-verify source file identity right before permanent unlink
        match capture_file_identity(&src_path) {
            Ok(cur_src)
                if cur_src.file_id == src_fp.file_id
                    && cur_src.volume_id == src_fp.volume_id
                    && cur_src.size_bytes == src_fp.size_bytes
                    && cur_src.mtime_ns == src_fp.mtime_ns
                    && cur_src.head_hash == src_fp.head_hash
                    && cur_src.link_count <= 1 =>
            {
                std::fs::remove_file(&src_path)
                    .map_err(|e| format!("Failed removing original file on non-Trash volume: {e}"))
            }
            Ok(_) => Err(
                "Source file identity changed before permanent deletion; kept safely.".to_string(),
            ),
            Err(e) => Err(format!(
                "Cannot inspect source file before deletion ({e}); kept safely."
            )),
        }
    };

    match removal_res {
        Ok(()) => {
            db.update_cleanup_intent(&action_id, "trashed", None)?;
            job.cleanup_outcome = CleanupOutcome::Trashed;
            job.cleanup_error = None;
            db.upsert_job(&job)?;
            // Drop stale passive Listed rows in other tabs that pointed at the removed source.
            let norm_src = crate::catalog::normalize_display_path(&src_path);
            for other in &all_jobs {
                if other.id != job.id
                    && other.status == JobStatus::Listed
                    && job_references_same_source(other, &norm_src, Some(&src_fp))
                {
                    delete_job_logged(db, &other.id, "duplicate job cleanup");
                }
            }
            Ok(job)
        }
        Err(e) => {
            update_cleanup_intent_logged(db, &action_id, "failed", Some(&e));
            job.cleanup_outcome = CleanupOutcome::Failed;
            job.cleanup_error = Some(e.clone());
            persist_job_logged(db, &job, "cleanup intent failed");
            Err(e)
        }
    }
}

fn capture_matching_identity(
    path: &Path,
    expected: Option<&SourceFingerprint>,
) -> Result<SourceFingerprint, String> {
    if expected.is_some_and(|fp| fp.full_blake3.is_some()) {
        capture_file_identity_with_blake3(path)
    } else {
        capture_file_identity(path)
    }
}

fn describe_fingerprint_diff(
    label: &str,
    expected: &SourceFingerprint,
    actual: &SourceFingerprint,
) -> String {
    let mut diffs = Vec::new();
    if expected.size_bytes != actual.size_bytes {
        diffs.push(format!(
            "size {} -> {} bytes",
            expected.size_bytes, actual.size_bytes
        ));
    }
    if expected.mtime_ns != actual.mtime_ns {
        diffs.push(format!(
            "mtime {} -> {} ns",
            expected.mtime_ns, actual.mtime_ns
        ));
    }
    if expected.head_hash != actual.head_hash {
        diffs.push("head hash changed".to_string());
    }
    if expected.full_blake3.is_some() && expected.full_blake3 != actual.full_blake3 {
        diffs.push("full BLAKE3 changed".to_string());
    }
    if expected.sampled_blake3.is_some()
        && actual.sampled_blake3.is_some()
        && expected.sampled_blake3 != actual.sampled_blake3
    {
        diffs.push("sampled BLAKE3 changed".to_string());
    }
    if expected.volume_id != actual.volume_id || expected.file_id != actual.file_id {
        diffs.push(format!(
            "identity {} -> {}",
            expected.file_id, actual.file_id
        ));
    }
    if diffs.is_empty() {
        format!("{label} identity or content changed.")
    } else {
        format!("{label} changed ({}).", diffs.join(", "))
    }
}

fn record_cleanup_abort(
    db: &Database,
    job: &mut JobRecord,
    outcome: CleanupOutcome,
    msg: String,
) -> String {
    job.cleanup_outcome = outcome;
    job.cleanup_error = Some(msg.clone());
    persist_job_logged(db, job, "cleanup status update");
    msg
}

pub(crate) fn review_content_key(
    fp: &SourceFingerprint,
) -> (u64, i64, &str, Option<&str>, Option<&str>, u64) {
    (
        fp.size_bytes,
        fp.mtime_ns,
        fp.head_hash.as_str(),
        fp.sampled_blake3.as_deref(),
        fp.full_blake3.as_deref(),
        fp.link_count,
    )
}

fn compute_replace_review_token(
    job_id: &str,
    action: &str,
    source_path: &str,
    dest_path: &str,
    live_src_fp: &SourceFingerprint,
    live_out_fp: &SourceFingerprint,
    reasons: &[String],
) -> Result<String, String> {
    let payload = serde_json::to_vec(&(
        job_id,
        action,
        source_path,
        dest_path,
        review_content_key(live_src_fp),
        review_content_key(live_out_fp),
        reasons,
    ))
    .map_err(|e| format!("Failed to serialize review token payload: {e}"))?;
    Ok(blake3::hash(&payload).to_hex().to_string())
}

/// Executes cleanup for a job with explicit review-token override for manual cleanup warnings
/// (protection, missing recorded fingerprints, or real source/output mismatches).
/// Unattended calls delegate verbatim to `execute_cleanup_for_job_with_options`.
/// Missing files, aliases, hard links, non-completed jobs, and active/blocking sibling jobs
/// can never be overridden.
pub fn execute_cleanup_for_job_with_review(
    db: &Database,
    ffmpeg_path: Option<&Path>,
    job_id: &str,
    is_unattended: bool,
    allow_permanent_delete: bool,
    review_token: Option<&str>,
) -> Result<JobRecord, String> {
    if is_unattended {
        return execute_cleanup_for_job_with_options(
            db,
            ffmpeg_path,
            job_id,
            true,
            allow_permanent_delete,
        );
    }

    let all_jobs = db.list_all_jobs()?;
    let mut job = all_jobs
        .iter()
        .find(|j| j.id == job_id)
        .cloned()
        .ok_or_else(|| "Job not found".to_string())?;

    let fail = |db: &Database, job: &mut JobRecord, outcome: CleanupOutcome, msg: String| {
        Err(record_cleanup_abort(db, job, outcome, msg))
    };

    if job.cleanup_outcome == CleanupOutcome::Trashed {
        return Ok(job);
    }
    if let Err(e) = guard_legacy_video(db, ffmpeg_path, &job) {
        return Err(record_cleanup_abort(db, &mut job, CleanupOutcome::Skipped, e));
    }
    if job.status != JobStatus::Completed {
        let msg = format!(
            "Only Completed jobs are eligible for cleanup (current status: {:?}).",
            job.status
        );
        return fail(db, &mut job, CleanupOutcome::Skipped, msg);
    }

    let mut decode_failure: Option<String> = None;
    if !job.full_decode_verified {
        if let Some(ff) = ffmpeg_path {
            let out_p = Path::new(&job.destination_path);
            match crate::verify::run_full_decode_check(ff, out_p) {
                Ok(()) => {
                    job.full_decode_verified = true;
                    persist_job_logged(db, &job, "full decode verified");
                }
                Err(e) => {
                    decode_failure = Some(e);
                }
            }
        }
    }

    if job.output_bytes == Some(0) {
        return fail(
            db,
            &mut job,
            CleanupOutcome::Skipped,
            "Verified output size is zero.".to_string(),
        );
    }

    let out_path = std::path::PathBuf::from(&job.destination_path);
    let src_path = std::path::PathBuf::from(&job.source_path);

    let live_out_fp = match capture_matching_identity(&out_path, job.output_fingerprint.as_ref()) {
        Ok(fp) => fp,
        Err(e) => {
            return fail(
                db,
                &mut job,
                CleanupOutcome::Failed,
                format!("Verified output missing or unreadable before cleanup: {e}"),
            );
        }
    };
    if live_out_fp.size_bytes == 0 {
        return fail(
            db,
            &mut job,
            CleanupOutcome::Failed,
            "Output file is 0 bytes; keeping original.".to_string(),
        );
    }

    let live_src_fp = match capture_matching_identity(&src_path, job.source_fingerprint.as_ref()) {
        Ok(fp) => fp,
        Err(e) => {
            return fail(
                db,
                &mut job,
                CleanupOutcome::Failed,
                format!("Source file missing or unreadable before cleanup: {e}"),
            );
        }
    };
    if live_src_fp.link_count > 1 {
        return fail(
            db,
            &mut job,
            CleanupOutcome::Skipped,
            "File has multiple hard links (ambiguous identity). Keeping original.".to_string(),
        );
    }
    if live_out_fp.file_id == live_src_fp.file_id || out_path == src_path {
        return fail(
            db,
            &mut job,
            CleanupOutcome::Failed,
            "Source and verified output share the same file identity (alias). Keeping original."
                .to_string(),
        );
    }
    if let Some(reason) = find_blocking_job_reference(
        &all_jobs,
        Some(&job.id),
        None,
        &src_path,
        Some(&live_src_fp),
        false,
        Some(job.cleanup_policy),
    ) {
        return fail(db, &mut job, CleanupOutcome::Skipped, reason);
    }

    let mut review_reasons: Vec<String> = Vec::new();
    if let Some(detail) = decode_failure {
        review_reasons.push(format!("Full output decode check failed: {detail}."));
    }
    let protected_live = is_file_protected(db, Some(&src_path), Some(&live_src_fp));
    let protected_stored = if job.source_fingerprint.is_some() {
        is_file_protected(db, Some(&src_path), job.source_fingerprint.as_ref())
    } else {
        Ok(false)
    };
    match (protected_live, protected_stored) {
        (Err(e), _) | (_, Err(e)) => {
            return fail(
                db,
                &mut job,
                CleanupOutcome::Skipped,
                format!("Protection check failed ({e}); keeping original for safety."),
            );
        }
        (Ok(true), _) | (_, Ok(true)) => {
            review_reasons.push("Source file is marked protected ★.".to_string());
        }
        (Ok(false), Ok(false)) => {}
    }

    let out_fp = match job.output_fingerprint.as_ref() {
        None => {
            if job.output_bytes.is_none() {
                review_reasons.push(format!(
                    "Recorded output size is missing (live output is {} bytes).",
                    live_out_fp.size_bytes
                ));
            }
            review_reasons.push("Recorded verified output fingerprint is missing.".to_string());
            live_out_fp.clone()
        }
        Some(recorded_out) => {
            let mut out_ok = true;
            if let Some(expected_bytes) = job.output_bytes {
                if live_out_fp.size_bytes != expected_bytes {
                    review_reasons.push(format!(
                        "Verified output size changed ({expected_bytes} -> {} bytes).",
                        live_out_fp.size_bytes
                    ));
                    out_ok = false;
                }
            } else {
                review_reasons.push(format!(
                    "Recorded output size is missing (live output is {} bytes).",
                    live_out_fp.size_bytes
                ));
            }
            if let Some(fresh) =
                fingerprint_content_matches_or_refresh(recorded_out, &live_out_fp)
            {
                if out_ok {
                    fresh
                } else {
                    live_out_fp.clone()
                }
            } else {
                review_reasons.push(describe_fingerprint_diff(
                    "Verified output",
                    recorded_out,
                    &live_out_fp,
                ));
                live_out_fp.clone()
            }
        }
    };

    let src_fp = match job.source_fingerprint.as_ref() {
        None => {
            review_reasons.push("Recorded source fingerprint is missing.".to_string());
            live_src_fp.clone()
        }
        Some(stored_src) => {
            if let Some(fresh) =
                fingerprint_content_matches_or_refresh(stored_src, &live_src_fp)
            {
                fresh
            } else {
                review_reasons.push(describe_fingerprint_diff(
                    "Source file",
                    stored_src,
                    &live_src_fp,
                ));
                live_src_fp.clone()
            }
        }
    };

    let trash_ok = match check_trash_support(&src_path) {
        Ok(true) => true,
        Ok(false) => {
            if allow_permanent_delete {
                false
            } else {
                return fail(
                    db,
                    &mut job,
                    CleanupOutcome::Failed,
                    "Recoverable OS Trash is not supported on this volume.".to_string(),
                );
            }
        }
        Err(e) => {
            if allow_permanent_delete {
                false
            } else {
                return fail(db, &mut job, CleanupOutcome::Failed, e);
            }
        }
    };

    if !review_reasons.is_empty() {
        let action = if trash_ok {
            "manual_cleanup_trash"
        } else {
            "manual_cleanup_delete"
        };
        let expected_token = compute_replace_review_token(
            &job.id,
            action,
            &job.source_path,
            &job.destination_path,
            &live_src_fp,
            &live_out_fp,
            &review_reasons,
        )?;
        let approved = review_token
            .map(str::trim)
            .is_some_and(|tok| !tok.is_empty() && tok == expected_token);
        if !approved {
            return Err(format!(
                "REPLACE_REVIEW:{expected_token}:{}",
                review_reasons.join(" ")
            ));
        }
    }

    let action_id = Uuid::new_v4().to_string();
    let intent = CleanupIntentRecord {
        action_id: action_id.clone(),
        job_id: job.id.clone(),
        queue_id: job.queue_id.clone(),
        batch_id: job.batch_id.clone(),
        source_path: job.source_path.clone(),
        source_volume_id: src_fp.volume_id.clone(),
        source_file_id: src_fp.file_id.clone(),
        source_size: src_fp.size_bytes,
        verified_output_path: job.destination_path.clone(),
        verified_output_file_id: out_fp.file_id.clone(),
        consent_id: job.consent_id.clone(),
        state: "intent_created".to_string(),
        error_message: None,
    };
    db.save_cleanup_intent(&intent)?;
    db.update_cleanup_intent(&action_id, "executing", None)?;

    let removal_res = if trash_ok {
        move_to_recoverable_trash_verified(&src_path, &src_fp)
    } else {
        match capture_file_identity(&src_path) {
            Ok(cur_src)
                if cur_src.file_id == src_fp.file_id
                    && cur_src.volume_id == src_fp.volume_id
                    && cur_src.size_bytes == src_fp.size_bytes
                    && cur_src.mtime_ns == src_fp.mtime_ns
                    && cur_src.head_hash == src_fp.head_hash
                    && cur_src.link_count <= 1 =>
            {
                std::fs::remove_file(&src_path)
                    .map_err(|e| format!("Failed removing original file on non-Trash volume: {e}"))
            }
            Ok(_) => Err(
                "Source file identity changed before permanent deletion; kept safely.".to_string(),
            ),
            Err(e) => Err(format!(
                "Cannot inspect source file before deletion ({e}); kept safely."
            )),
        }
    };

    match removal_res {
        Ok(()) => {
            db.update_cleanup_intent(&action_id, "trashed", None)?;
            job.source_fingerprint = Some(src_fp.clone());
            job.output_fingerprint = Some(out_fp.clone());
            job.cleanup_outcome = CleanupOutcome::Trashed;
            job.cleanup_error = None;
            db.upsert_job(&job)?;
            let norm_src = crate::catalog::normalize_display_path(&src_path);
            for other in &all_jobs {
                if other.id != job.id
                    && other.status == JobStatus::Listed
                    && job_references_same_source(other, &norm_src, Some(&src_fp))
                {
                    delete_job_logged(db, &other.id, "duplicate job cleanup");
                }
            }
            Ok(job)
        }
        Err(e) => {
            update_cleanup_intent_logged(db, &action_id, "failed", Some(&e));
            job.cleanup_outcome = CleanupOutcome::Failed;
            job.cleanup_error = Some(e.clone());
            persist_job_logged(db, &job, "cleanup intent failed");
            Err(e)
        }
    }
}

pub fn reconcile_cleanup_intents_on_launch(db: &Database) -> Result<(), String> {
    let pending = db.list_pending_cleanup_intents()?;
    for intent in pending {
        let src_path = Path::new(&intent.source_path);
        let msg = match capture_file_identity(src_path) {
            Ok(fp) if fp.file_id == intent.source_file_id => {
                "App exited during cleanup; original file is still present. Review manually (will not replay automatically)."
            }
            Ok(_) => {
                "App exited during cleanup and file at source path has a different identity. Review manually."
            }
            Err(_) => {
                "App exited during cleanup and source path is no longer present (likely moved to Trash). Review manually."
            }
        };
        update_cleanup_intent_logged(db, &intent.action_id, "uncertain", Some(msg));
        if let Ok(Some(mut job)) = db.get_job(&intent.job_id) {
            job.cleanup_outcome = CleanupOutcome::Uncertain;
            job.cleanup_error = Some(msg.to_string());
            persist_job_logged(db, &job, "cleanup intent uncertain");
        }
    }
    Ok(())
}

pub fn record_batch_cleanup_consent(
    db: &Database,
    queue_id: &str,
    batch_id: &str,
    job_ids: &[String],
) -> Result<String, String> {
    let ids: HashSet<_> = job_ids.iter().cloned().collect();
    let selected: Vec<_> = ids.into_iter().collect();
    let jobs = db.list_jobs_by_ids(&selected)?;
    if jobs.len() != selected.len() {
        return Err("A selected job no longer exists. Review cleanup again.".to_string());
    }
    record_reviewed_cleanup_consent(db, queue_id, batch_id, &jobs.iter().collect::<Vec<_>>())
}

/// Never scan or update unrelated jobs. The narrow transaction rechecks the
/// approved rows and commits the manifest and references as one unit.
pub(crate) fn record_reviewed_cleanup_consent(
    db: &Database,
    queue_id: &str,
    batch_id: &str,
    jobs: &[&JobRecord],
) -> Result<String, String> {
    if jobs.is_empty() {
        return Err("No jobs selected for automatic cleanup.".to_string());
    }
    let mut manifest = Vec::with_capacity(jobs.len());
    let mut total_bytes = 0u64;
    for job in jobs {
        if job.queue_id != queue_id {
            return Err("A selected job changed queues. Review cleanup again.".to_string());
        }
        let fp = job.source_fingerprint.as_ref()
            .ok_or("Missing source identity. Re-scan or keep the originals.")?;
        total_bytes = total_bytes.checked_add(job.input_bytes).ok_or("Invalid cleanup size.")?;
        manifest.push(ConsentSourceItem {
            job_id: job.id.clone(),
            source_path: job.source_path.clone(),
            file_id: fp.file_id.clone(),
            size_bytes: job.input_bytes,
            recipe_json: serde_json::to_string(&job.recipe).map_err(|e| e.to_string())?,
        });
    }
    let consent_id = Uuid::new_v4().to_string();
    let manifest_json = serde_json::to_string(&manifest).map_err(|e| e.to_string())?;
    db.save_cleanup_consent(&consent_id, queue_id, batch_id, &manifest_json, total_bytes, jobs)?;
    Ok(consent_id)
}

/// Shared strict Trash preview & execution gate across Queue Items, Queue Duplicates, and Library Duplicates.
/// - Enforces queue scope upfront (rejects entire request if any ID is outside `queue_id`).
/// - Checks Protected ★ by file_id + path (fail-closed on DB errors).
/// - Checks all queues for pending/active job references to the same physical file.
/// - For exact duplicate groups, guarantees at least one distinct physical accessible matching copy survives.
/// - Never authorizes visually similar / perceptual matches for automatic bulk removal without explicit review.
pub fn preview_guarded_trash(
    db: &Database,
    queue_id: Option<&str>,
    item_ids: &[String],
    reason: RemovalReason,
) -> Result<TrashPreviewPlan, String> {
    if item_ids.is_empty() {
        return Err("No items selected to move to Trash.".to_string());
    }

    let queue_name = if let Some(qid) = queue_id {
        Some(
            db.get_queue(qid)?
                .ok_or_else(|| format!("Queue '{qid}' not found."))?
                .name,
        )
    } else {
        None
    };

    let all_jobs = db.list_all_jobs()?;
    let target_job_set: HashSet<String> = item_ids.iter().cloned().collect();
    let dedupe_map: HashMap<String, Vec<TabDedupeGroup>> =
        db.get_workspace_json_strict("ws_tab_dedupe_groups")?;

    let mut preview_items = Vec::new();
    let mut library_targets = HashMap::new();
    let mut total_bytes = 0u64;
    let mut eligible_count = 0usize;
    let mut blocked_count = 0usize;
    let mut trash_supported = true;
    let mut trash_support_error: Option<String> = None;

    match reason {
        RemovalReason::LibraryDuplicateCopy => {
            let entries = crate::catalog::load_entries_by_file_keys(db, item_ids)?;
            let entry_map: HashMap<String, _> = entries
                .into_iter()
                .map(|e| (e.file_key.clone(), e))
                .collect();
            let groups = crate::duplicates::list_duplicate_groups(db, Some("exact"))?;

            for fk in item_ids {
                let Some(entry) = entry_map.get(fk) else {
                    return Err(format!("Library item '{fk}' not found."));
                };
                let p = Path::new(&entry.path);
                let parent_dir = p
                    .parent()
                    .map(|d| d.to_string_lossy().to_string())
                    .unwrap_or_default();
                let mut elig = true;
                let mut block_reason: Option<String> = None;

                let stored_entry_fp = SourceFingerprint {
                    volume_id: entry.volume_id.clone(),
                    file_id: entry.os_file_id.clone(),
                    size_bytes: entry.size_bytes,
                    mtime_ns: entry.mtime_ns,
                    head_hash: entry.head_hash.clone(),
                    link_count: entry.link_count,
                    sampled_blake3: None,
                    full_blake3: entry.blake3_hash.clone(),
                };
                let fp = match capture_matching_identity(p, Some(&stored_entry_fp)) {
                    Ok(f) => f,
                    Err(e) => {
                        elig = false;
                        block_reason = Some(format!("Source file inaccessible or missing: {e}"));
                        SourceFingerprint {
                            volume_id: entry.volume_id.clone(),
                            file_id: entry.os_file_id.clone(),
                            size_bytes: entry.size_bytes,
                            mtime_ns: 0,
                            head_hash: String::new(),
                            link_count: 1,
                            sampled_blake3: None,
                            full_blake3: None,
                        }
                    }
                };
                if elig {
                    if fingerprint_content_matches_or_refresh(&stored_entry_fp, &fp).is_none() {
                        elig = false;
                        block_reason = Some(describe_fingerprint_diff(
                            "File content at path",
                            &stored_entry_fp,
                            &fp,
                        ));
                    }
                }
                if elig && fp.link_count > 1 {
                    elig = false;
                    block_reason =
                        Some("Hard-linked file (link count > 1); excluded for safety.".to_string());
                }
                if elig {
                    match is_file_protected(db, Some(p), Some(&fp)) {
                        Ok(true) => {
                            elig = false;
                            block_reason =
                                Some("Protected source ★ — locked against deletion.".to_string());
                        }
                        Ok(false) => {}
                        Err(e) => {
                            elig = false;
                            block_reason = Some(format!("Cannot verify protection status: {e}"));
                        }
                    }
                }
                if elig {
                    if let Some(msg) = find_blocking_job_reference(
                        &all_jobs,
                        None,
                        None,
                        p,
                        Some(&fp),
                        false,
                        None,
                    ) {
                        elig = false;
                        block_reason = Some(msg);
                    }
                }
                if elig {
                    // Check duplicate group survival invariant
                    let containing = groups
                        .iter()
                        .find(|g| g.members.iter().any(|m| &m.entry.file_key == fk));
                    if let Some(binding) =
                        reviewed_library_target(containing, entry.blake3_hash.as_deref())
                    {
                        library_targets.insert(fk.clone(), binding);
                        if let Some(grp) = containing {
                            let target_keys: HashSet<&str> =
                                item_ids.iter().map(|s| s.as_str()).collect();
                            let has_distinct_survivor = grp.members.iter().any(|m| {
                                if target_keys.contains(m.entry.file_key.as_str()) {
                                    return false;
                                }
                                let mp = Path::new(&m.entry.path);
                                match capture_file_identity_with_blake3(mp) {
                                    Ok(sfp) => {
                                        (sfp.volume_id != fp.volume_id || sfp.file_id != fp.file_id)
                                            && sfp.full_blake3.as_deref()
                                                == entry.blake3_hash.as_deref()
                                    }
                                    Err(_) => false,
                                }
                            });
                            if !has_distinct_survivor {
                                elig = false;
                                block_reason = Some("Cannot remove: no distinct accessible exact copy would survive outside selection.".to_string());
                            }
                        }
                    } else {
                        elig = false;
                        block_reason = Some("Exact copy identity or full hash is unavailable; refresh the duplicate scan.".to_string());
                    }
                }
                if elig {
                    if let Err(e) = check_trash_support(p) {
                        elig = false;
                        trash_supported = false;
                        if trash_support_error.is_none() {
                            trash_support_error = Some(e.clone());
                        }
                        block_reason = Some(e);
                    }
                }

                if elig {
                    eligible_count += 1;
                    total_bytes += fp.size_bytes;
                } else {
                    blocked_count += 1;
                }
                preview_items.push(TrashPreviewItem {
                    item_id: fk.clone(),
                    queue_id: None,
                    filename: entry.filename.clone(),
                    parent_dir,
                    path: entry.path.clone(),
                    size_bytes: fp.size_bytes,
                    volume_id: fp.volume_id,
                    file_id: fp.file_id,
                    head_hash: fp.head_hash,
                    group_id: None,
                    eligible: elig,
                    reason: block_reason,
                });
            }
        }
        RemovalReason::QueueSpecificItems | RemovalReason::QueueDuplicateGroup => {
            let qid = queue_id.ok_or_else(|| "queue_id is required for tab Trash.".to_string())?;
            let queue_groups = dedupe_map.get(qid).cloned().unwrap_or_default();
            let job_by_id: HashMap<&str, &JobRecord> =
                all_jobs.iter().map(|j| (j.id.as_str(), j)).collect();
            let mut group_idx_by_job: HashMap<&str, usize> = HashMap::new();
            for (gidx, grp) in queue_groups.iter().enumerate() {
                for it in &grp.items {
                    group_idx_by_job.insert(it.job_id.as_str(), gidx);
                }
            }

            // Strict queue ownership validation BEFORE touching anything
            let mut target_jobs = Vec::with_capacity(item_ids.len());
            for jid in item_ids {
                let job = job_by_id
                    .get(jid.as_str())
                    .copied()
                    .ok_or_else(|| format!("Selected item '{jid}' does not exist."))?;
                if job.queue_id != qid {
                    return Err(format!(
                        "Scope violation: item '{}' belongs to another tab, not the current tab. Rejected entire request.",
                        job.source_rel_path
                    ));
                }
                target_jobs.push(job.clone());
            }

            // Deduplicate identical physical files referenced multiple times in the selection
            let mut seen_phys: HashSet<(String, String)> = HashSet::new();

            for job in target_jobs {
                let is_mock = job.source_path.starts_with("mock://");
                let p = Path::new(&job.source_path);
                let filename = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| job.source_rel_path.clone());
                let parent_dir = p
                    .parent()
                    .map(|d| d.to_string_lossy().to_string())
                    .unwrap_or_default();
                let mut elig = true;
                let mut block_reason: Option<String> = None;

                let fp = if is_mock {
                    job.source_fingerprint.clone().unwrap_or(SourceFingerprint {
                        volume_id: "mock-vol-1".to_string(),
                        file_id: job.id.clone(),
                        size_bytes: job.input_bytes,
                        mtime_ns: 0,
                        head_hash: String::new(),
                        link_count: 1,
                        sampled_blake3: None,
                        full_blake3: None,
                    })
                } else {
                    match capture_file_identity(p) {
                        Ok(f) => f,
                        Err(e) => {
                            elig = false;
                            block_reason = Some(format!("File missing or unreadable: {e}"));
                            job.source_fingerprint.clone().unwrap_or(SourceFingerprint {
                                volume_id: String::new(),
                                file_id: String::new(),
                                size_bytes: job.input_bytes,
                                mtime_ns: 0,
                                head_hash: String::new(),
                                link_count: 1,
                                sampled_blake3: None,
                                full_blake3: None,
                            })
                        }
                    }
                };
                if elig
                    && fp.file_id != String::new()
                    && !seen_phys.insert((fp.volume_id.clone(), fp.file_id.clone()))
                {
                    elig = false;
                    block_reason =
                        Some("Already queued in this selection (same physical file).".to_string());
                }
                if elig && !is_mock {
                    if let Some(ref stored) = job.source_fingerprint {
                        if fingerprint_content_matches_or_refresh(stored, &fp).is_none() {
                            elig = false;
                            block_reason = Some(describe_fingerprint_diff(
                                "File content at path",
                                stored,
                                &fp,
                            ));
                        }
                    }
                }
                if elig && fp.link_count > 1 {
                    elig = false;
                    block_reason =
                        Some("File has multiple hard links; excluded for safety.".to_string());
                }
                if elig {
                    match is_file_protected(db, Some(p), Some(&fp)) {
                        Ok(true) => {
                            elig = false;
                            block_reason =
                                Some("Protected source ★ — locked against deletion.".to_string());
                        }
                        Ok(false) => {}
                        Err(e) => {
                            elig = false;
                            block_reason = Some(format!("Cannot verify protection state: {e}"));
                        }
                    }
                }
                if elig && !is_mock {
                    if let Some(msg) = find_blocking_job_reference(
                        &all_jobs,
                        Some(&job.id),
                        Some(&target_job_set),
                        p,
                        Some(&fp),
                        false,
                        None,
                    ) {
                        elig = false;
                        block_reason = Some(msg);
                    }
                }
                let grp_opt = group_idx_by_job
                    .get(job.id.as_str())
                    .and_then(|&idx| queue_groups.get(idx));
                if elig && reason == RemovalReason::QueueDuplicateGroup {
                    if let Some(grp) = grp_opt {
                        if grp.match_type.starts_with("Exact") {
                            let target_blake3 = if is_mock {
                                None
                            } else {
                                capture_file_identity_with_blake3(p)
                                    .ok()
                                    .and_then(|f| f.full_blake3)
                            };
                            let has_distinct_survivor = grp.items.iter().any(|it| {
                                if it.trashed || target_job_set.contains(&it.job_id) {
                                    return false;
                                }
                                if is_mock {
                                    if let Some(sjob) = job_by_id.get(it.job_id.as_str()) {
                                        if let Some(ref sfp) = sjob.source_fingerprint {
                                            return (sfp.volume_id != fp.volume_id
                                                || sfp.file_id != fp.file_id)
                                                && sfp.size_bytes == fp.size_bytes;
                                        }
                                    }
                                    return false;
                                }
                                let Some(ref tb3) = target_blake3 else {
                                    return false;
                                };
                                let sp = Path::new(&it.path);
                                if let Ok(sfp) = capture_file_identity_with_blake3(sp) {
                                    (sfp.volume_id != fp.volume_id || sfp.file_id != fp.file_id)
                                        && sfp.size_bytes == fp.size_bytes
                                        && sfp.full_blake3.as_deref() == Some(tb3.as_str())
                                } else {
                                    false
                                }
                            });
                            if !has_distinct_survivor {
                                elig = false;
                                block_reason = Some("Cannot remove: no distinct accessible exact copy would survive.".to_string());
                            }
                        }
                    }
                }
                if elig && !is_mock {
                    if let Err(e) = check_trash_support(p) {
                        elig = false;
                        trash_supported = false;
                        if trash_support_error.is_none() {
                            trash_support_error = Some(e.clone());
                        }
                        block_reason = Some(e);
                    }
                }

                if elig {
                    eligible_count += 1;
                    total_bytes += fp.size_bytes;
                } else {
                    blocked_count += 1;
                }
                preview_items.push(TrashPreviewItem {
                    item_id: job.id.clone(),
                    queue_id: Some(qid.to_string()),
                    filename,
                    parent_dir,
                    path: job.source_path.clone(),
                    size_bytes: fp.size_bytes,
                    volume_id: fp.volume_id,
                    file_id: fp.file_id,
                    head_hash: fp.head_hash,
                    group_id: grp_opt.map(|g| g.id.clone()),
                    eligible: elig,
                    reason: block_reason,
                });
            }
        }
        _ => return Err("Unsupported removal reason for interactive Trash preview.".to_string()),
    }

    let plan_id = Uuid::new_v4().to_string();
    let payload = ReviewedTrashPlanPayload {
        queue_id: queue_id.map(|s| s.to_string()),
        queue_name: queue_name.clone(),
        removal_reason: reason,
        items: preview_items.clone(),
        library_targets,
    };
    let payload_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    db.save_reviewed_plan(&plan_id, "trash", queue_id, &payload_json)?;

    Ok(TrashPreviewPlan {
        plan_id,
        queue_id: queue_id.map(|s| s.to_string()),
        queue_name,
        removal_reason: reason,
        items: preview_items,
        eligible_count,
        total_bytes,
        blocked_count,
        trash_supported,
        trash_support_error,
    })
}

#[must_use]
#[deny(unused_must_use, clippy::let_underscore_must_use)]
pub fn execute_guarded_trash_plan(
    db: &Database,
    plan_id: &str,
) -> Result<TrashBatchResult, String> {
    let (_qid, payload_json) = db.take_reviewed_plan(plan_id, "trash")?;
    let plan: ReviewedTrashPlanPayload = serde_json::from_str(&payload_json)
        .map_err(|e| format!("Invalid reviewed Trash plan: {e}"))?;

    let all_jobs = db.list_all_jobs()?;
    let eligible_ids: HashSet<String> = plan
        .items
        .iter()
        .filter(|i| i.eligible)
        .map(|i| i.item_id.clone())
        .collect();
    let mut outcomes = Vec::new();
    let mut moved_count = 0usize;
    let mut failed_count = 0usize;

    let job_by_id: HashMap<&str, &JobRecord> =
        all_jobs.iter().map(|j| (j.id.as_str(), j)).collect();
    // Validate scope once more upfront before touching any file
    if let Some(ref qid) = plan.queue_id {
        for it in &plan.items {
            let job = job_by_id
                .get(it.item_id.as_str())
                .copied()
                .ok_or_else(|| format!("Item '{}' no longer exists in tab.", it.filename))?;
            if &job.queue_id != qid {
                return Err("Scope mismatch detected in Trash plan; aborted safely.".to_string());
            }
        }
    }

    let mut dedupe_map: HashMap<String, Vec<TabDedupeGroup>> =
        db.get_workspace_json_strict("ws_tab_dedupe_groups")?;
    let mut group_idx_by_id: HashMap<String, usize> = HashMap::new();
    if let Some(ref qid) = plan.queue_id {
        if let Some(gs) = dedupe_map.get(qid) {
            for (idx, g) in gs.iter().enumerate() {
                group_idx_by_id.insert(g.id.clone(), idx);
            }
        }
    }
    let lib_dup_groups = if plan.removal_reason == RemovalReason::LibraryDuplicateCopy {
        crate::duplicates::list_duplicate_groups(db, Some("exact"))?
    } else {
        Vec::new()
    };
    let mut trashed_job_ids = HashSet::new();
    let mut trashed_mock_job_ids: Vec<String> = Vec::new();
    let mut trashed_lib_keys: HashSet<String> = HashSet::new();

    for it in &plan.items {
        if !it.eligible {
            failed_count += 1;
            outcomes.push(TrashItemOutcome {
                item_id: it.item_id.clone(),
                filename: it.filename.clone(),
                path: it.path.clone(),
                moved: false,
                error: it
                    .reason
                    .clone()
                    .or_else(|| Some("Blocked by safety check.".to_string())),
            });
            continue;
        }

        let is_mock = it.path.starts_with("mock://");
        if is_mock {
            if matches!(plan.removal_reason, RemovalReason::QueueDuplicateGroup) {
                if let (Some(qid), Some(gid)) = (&plan.queue_id, &it.group_id) {
                    if let Some(grp) = group_idx_by_id
                        .get(gid)
                        .and_then(|&idx| dedupe_map.get(qid).and_then(|gs| gs.get(idx)))
                    {
                        if grp.match_type.starts_with("Exact") {
                            let has_survivor = grp.items.iter().any(|m| {
                                !m.trashed
                                    && m.job_id != it.item_id
                                    && !trashed_job_ids.contains(&m.job_id)
                            });
                            if !has_survivor {
                                failed_count += 1;
                                outcomes.push(TrashItemOutcome {
                                    item_id: it.item_id.clone(),
                                    filename: it.filename.clone(),
                                    path: it.path.clone(),
                                    moved: false,
                                    error: Some(
                                        "Survivor disappeared before Trash; keeping this copy."
                                            .to_string(),
                                    ),
                                });
                                continue;
                            }
                        }
                    }
                }
            }
            moved_count += 1;
            trashed_job_ids.insert(it.item_id.clone());
            trashed_mock_job_ids.push(it.item_id.clone());
            outcomes.push(TrashItemOutcome {
                item_id: it.item_id.clone(),
                filename: it.filename.clone(),
                path: it.path.clone(),
                moved: true,
                error: None,
            });
            continue;
        }

        let p = Path::new(&it.path);
        let mut live_fp = match capture_file_identity(p) {
            Ok(fp) => fp,
            Err(e) => {
                failed_count += 1;
                outcomes.push(TrashItemOutcome {
                    item_id: it.item_id.clone(),
                    filename: it.filename.clone(),
                    path: it.path.clone(),
                    moved: false,
                    error: Some(format!("File missing or unreadable: {e}")),
                });
                continue;
            }
        };

        if live_fp.size_bytes != it.size_bytes || live_fp.head_hash != it.head_hash {
            failed_count += 1;
            outcomes.push(TrashItemOutcome {
                item_id: it.item_id.clone(),
                filename: it.filename.clone(),
                path: it.path.clone(),
                moved: false,
                error: Some(
                    "File content changed after preview; left untouched.".to_string(),
                ),
            });
            continue;
        }

        if live_fp.link_count > 1 {
            failed_count += 1;
            outcomes.push(TrashItemOutcome {
                item_id: it.item_id.clone(),
                filename: it.filename.clone(),
                path: it.path.clone(),
                moved: false,
                error: Some("File has multiple hard links; left untouched.".to_string()),
            });
            continue;
        }

        match is_file_protected(db, Some(p), Some(&live_fp)) {
            Ok(true) => {
                failed_count += 1;
                outcomes.push(TrashItemOutcome {
                    item_id: it.item_id.clone(),
                    filename: it.filename.clone(),
                    path: it.path.clone(),
                    moved: false,
                    error: Some("Protected ★ (updated after preview); left untouched.".to_string()),
                });
                continue;
            }
            Ok(false) => {}
            Err(e) => {
                failed_count += 1;
                outcomes.push(TrashItemOutcome {
                    item_id: it.item_id.clone(),
                    filename: it.filename.clone(),
                    path: it.path.clone(),
                    moved: false,
                    error: Some(format!(
                        "Protection verification failed ({e}); left untouched."
                    )),
                });
                continue;
            }
        }

        let current_jobs = match db.list_all_jobs() {
            Ok(j) => j,
            Err(e) => {
                failed_count += 1;
                outcomes.push(TrashItemOutcome {
                    item_id: it.item_id.clone(),
                    filename: it.filename.clone(),
                    path: it.path.clone(),
                    moved: false,
                    error: Some(format!(
                        "Queue reference check failed ({e}); left untouched."
                    )),
                });
                continue;
            }
        };
        if let Some(msg) = find_blocking_job_reference(
            &current_jobs,
            Some(&it.item_id),
            Some(&eligible_ids),
            p,
            Some(&live_fp),
            false,
            None,
        ) {
            failed_count += 1;
            outcomes.push(TrashItemOutcome {
                item_id: it.item_id.clone(),
                filename: it.filename.clone(),
                path: it.path.clone(),
                moved: false,
                error: Some(msg),
            });
            continue;
        }

        // Re-verify last exact duplicate copy immediately before Trash in case survivor changed mid-batch
        if plan.removal_reason == RemovalReason::LibraryDuplicateCopy {
            let group = lib_dup_groups.iter().find(|g| {
                g.match_kind == "exact" && g.members.iter().any(|m| m.entry.file_key == it.item_id)
            });
            let my_blake3 = group.and_then(|grp| {
                grp.members
                    .iter()
                    .find(|m| m.entry.file_key == it.item_id)
                    .and_then(|m| m.entry.blake3_hash.as_deref())
            });
            let reviewed = plan.library_targets.get(&it.item_id);
            if !matches_library_review(reviewed, group, my_blake3)
                || live_fp.volume_id != it.volume_id
                || live_fp.file_id != it.file_id
            {
                failed_count += 1;
                outcomes.push(TrashItemOutcome {
                    item_id: it.item_id.clone(),
                    filename: it.filename.clone(),
                    path: it.path.clone(),
                    moved: false,
                    error: Some("Duplicate group, target or full hash changed or was not reviewed; preview again. File left untouched.".to_string()),
                });
                continue;
            }
            if let (Some(grp), Some(ReviewedLibraryTarget::Exact { full_blake3, .. })) =
                (group, reviewed)
            {
                if live_fp.full_blake3.as_deref() != Some(full_blake3.as_str()) {
                    match capture_file_identity_with_blake3(p) {
                        Ok(actual)
                            if actual.volume_id == it.volume_id
                                && actual.file_id == it.file_id
                                && actual.full_blake3.as_deref() == Some(full_blake3.as_str()) =>
                        {
                            live_fp = actual;
                        }
                        Ok(_) => {
                            failed_count += 1;
                            outcomes.push(TrashItemOutcome {
                                item_id: it.item_id.clone(),
                                filename: it.filename.clone(),
                                path: it.path.clone(),
                                moved: false,
                                error: Some(
                                    "Target file identity or BLAKE3 digest changed before Trash; preview again. File left untouched."
                                        .to_string(),
                                ),
                            });
                            continue;
                        }
                        Err(e) => {
                            failed_count += 1;
                            outcomes.push(TrashItemOutcome {
                                item_id: it.item_id.clone(),
                                filename: it.filename.clone(),
                                path: it.path.clone(),
                                moved: false,
                                error: Some(format!(
                                    "Failed to verify target BLAKE3 digest before Trash ({e}); file left untouched."
                                )),
                            });
                            continue;
                        }
                    }
                }
                let has_survivor = grp.members.iter().any(|m| {
                    if m.entry.file_key == it.item_id
                        || trashed_lib_keys.contains(&m.entry.file_key)
                        || eligible_ids.contains(&m.entry.file_key)
                    {
                        return false;
                    }
                    let sp = Path::new(&m.entry.path);
                    capture_file_identity_with_blake3(sp)
                        .map(|sfp| {
                            (sfp.volume_id != live_fp.volume_id || sfp.file_id != live_fp.file_id)
                                && sfp.full_blake3.as_deref() == Some(full_blake3.as_str())
                        })
                        .unwrap_or(false)
                });
                if !has_survivor {
                    failed_count += 1;
                    outcomes.push(TrashItemOutcome {
                        item_id: it.item_id.clone(),
                        filename: it.filename.clone(),
                        path: it.path.clone(),
                        moved: false,
                        error: Some(
                            "Exact duplicate survivor disappeared before Trash; keeping this copy."
                                .to_string(),
                        ),
                    });
                    continue;
                }
            }
        }
        if matches!(plan.removal_reason, RemovalReason::QueueDuplicateGroup) {
            if let (Some(qid), Some(gid)) = (&plan.queue_id, &it.group_id) {
                if let Some(grp) = dedupe_map
                    .get(qid)
                    .and_then(|gs| gs.iter().find(|g| &g.id == gid))
                {
                    if grp.match_type.starts_with("Exact") {
                        let target_blake3 = match capture_file_identity_with_blake3(p) {
                            Ok(f) => f.full_blake3,
                            Err(e) => {
                                eprintln!(
                                    "[cleanup] Failed to compute BLAKE3 for queue duplicate '{}': {e}",
                                    it.path
                                );
                                None
                            }
                        };
                        let has_survivor = grp.items.iter().any(|m| {
                            if m.trashed
                                || m.job_id == it.item_id
                                || trashed_job_ids.contains(&m.job_id)
                            {
                                return false;
                            }
                            let Some(ref tb3) = target_blake3 else {
                                return false;
                            };
                            let sp = Path::new(&m.path);
                            capture_file_identity_with_blake3(sp)
                                .map(|sfp| {
                                    (sfp.volume_id != live_fp.volume_id
                                        || sfp.file_id != live_fp.file_id)
                                        && sfp.size_bytes == live_fp.size_bytes
                                        && sfp.full_blake3.as_deref() == Some(tb3.as_str())
                                })
                                .unwrap_or(false)
                        });
                        if !has_survivor {
                            failed_count += 1;
                            outcomes.push(TrashItemOutcome {
                                item_id: it.item_id.clone(),
                                filename: it.filename.clone(),
                                path: it.path.clone(),
                                moved: false,
                                error: Some(
                                    "Survivor disappeared before Trash; keeping this copy."
                                        .to_string(),
                                ),
                            });
                            continue;
                        }
                    }
                }
            }
        }

        match move_to_recoverable_trash_verified(p, &live_fp) {
            Ok(()) => {
                moved_count += 1;
                if plan.removal_reason == RemovalReason::LibraryDuplicateCopy {
                    trashed_lib_keys.insert(it.item_id.clone());
                    match db.lock_conn() {
                        Ok(conn) => {
                            if let Err(e) = conn.execute(
                                "UPDATE file_locations SET is_online = 0, is_current = 0 WHERE file_key = ?1",
                                rusqlite::params![it.item_id],
                            ) {
                                eprintln!("[cleanup] Failed to mark file_locations offline for '{}': {e}", it.item_id);
                            }
                            if let Err(e) = conn.execute(
                                "UPDATE media_files SET is_online = 0 WHERE file_key = ?1",
                                rusqlite::params![it.item_id],
                            ) {
                                eprintln!("[cleanup] Failed to mark media_files offline for '{}': {e}", it.item_id);
                            }
                            if let Err(e) = conn.execute(
                                "DELETE FROM similarity_edges WHERE file_key_a = ?1 OR file_key_b = ?1",
                                rusqlite::params![it.item_id],
                            ) {
                                eprintln!("[cleanup] Failed to delete similarity_edges for '{}': {e}", it.item_id);
                            }
                        }
                        Err(e) => {
                            eprintln!("[cleanup] Failed to lock DB after trashing '{}': {e}", it.item_id);
                        }
                    }
                } else {
                    trashed_job_ids.insert(it.item_id.clone());
                    if let Err(e) = db.delete_job(&it.item_id) {
                        eprintln!("[cleanup] Failed to delete trashed job '{}': {e}", it.item_id);
                    }
                    if let Some(qid) = &plan.queue_id {
                        if let Some(groups) = dedupe_map.get_mut(qid) {
                            for g in groups.iter_mut() {
                                for m in g.items.iter_mut() {
                                    if m.job_id == it.item_id {
                                        m.trashed = true;
                                    }
                                }
                            }
                        }
                    }
                }
                outcomes.push(TrashItemOutcome {
                    item_id: it.item_id.clone(),
                    filename: it.filename.clone(),
                    path: it.path.clone(),
                    moved: true,
                    error: None,
                });
            }
            Err(e) => {
                failed_count += 1;
                outcomes.push(TrashItemOutcome {
                    item_id: it.item_id.clone(),
                    filename: it.filename.clone(),
                    path: it.path.clone(),
                    moved: false,
                    error: Some(e),
                });
            }
        }
    }

    if !trashed_mock_job_ids.is_empty() {
        if let Err(e) = db.delete_jobs_batch(&trashed_mock_job_ids) {
            eprintln!("[cleanup] Failed to delete trashed mock jobs: {e}");
        }
        if let Some(qid) = &plan.queue_id {
            if let Some(groups) = dedupe_map.get_mut(qid) {
                for g in groups.iter_mut() {
                    for m in g.items.iter_mut() {
                        if trashed_job_ids.contains(&m.job_id) {
                            m.trashed = true;
                        }
                    }
                }
            }
        }
    }
    if !trashed_job_ids.is_empty() {
        if let Err(e) = db.set_workspace_json("ws_tab_dedupe_groups", &dedupe_map) {
            eprintln!("[cleanup] Failed to persist updated ws_tab_dedupe_groups: {e}");
        }
    }

    Ok(TrashBatchResult {
        moved_count,
        failed_count,
        outcomes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::capture_file_identity;

    #[test]
    fn library_trash_binds_exact_group_and_digest_and_rejects_unreviewed_fallbacks() {
        use crate::catalog::{add_library_root, scan_library_root};
        use crate::duplicates::{list_duplicate_groups, run_full_duplicate_scan};
        use std::sync::{atomic::AtomicBool, Arc};

        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        for name in ["one.mp4", "two.mp4", "three.mp4"] {
            std::fs::write(dir.path().join(name), vec![b'V'; 16_384]).unwrap();
        }
        let root = add_library_root(&db, dir.path(), None, true, vec![], false, 1).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        scan_library_root(&db, &root.id, None, None, &cancel, None).unwrap();
        run_full_duplicate_scan(&db, None, true, false, &cancel).unwrap();
        let mut group = list_duplicate_groups(&db, Some("exact")).unwrap().pop().unwrap();
        let key = group.members[0].entry.file_key.clone();
        let hash = group.members[0].entry.blake3_hash.clone().unwrap();
        let preview = preview_guarded_trash(
            &db, None, std::slice::from_ref(&key), RemovalReason::LibraryDuplicateCopy,
        ).unwrap();
        // Inspect the stored approval, without moving files or requiring OS Trash support.
        let (_, json) = db.take_reviewed_plan(&preview.plan_id, "trash").unwrap();
        let payload: ReviewedTrashPlanPayload = serde_json::from_str(&json).unwrap();
        let reviewed = payload.library_targets.get(&key);
        group.edges.reverse();
        assert!(matches_library_review(reviewed, Some(&group), Some(&hash)));
        assert!(!matches_library_review(reviewed, None, None));
        assert!(!matches_library_review(reviewed, Some(&group), None));
        let changed = "0".repeat(64);
        assert!(!matches_library_review(reviewed, Some(&group), Some(&changed)));
        group.edges[0].id.push_str("-rescanned");
        assert!(!matches_library_review(reviewed, Some(&group), Some(&hash)));
        assert!(!matches_library_review(None, None, None));
        let manual = reviewed_library_target(None, None);
        assert!(matches_library_review(manual.as_ref(), None, None));
        assert!(!matches_library_review(manual.as_ref(), Some(&group), Some(&hash)));
    }

    fn make_queue(id: &str, order: i32) -> QueueTab {
        QueueTab {
            id: id.to_string(),
            name: format!("Queue {id}"),
            tab_order: order,
            tab_type: TabType::Encode,
            profile_id: None,
            profile_name: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            priority: ProcessPriority::Background,
            recursive_import: true,
            destination_root: None,
            output_config: OutputConfig::default(),
            keep_awake: false,
            error_policy: ErrorPolicy::Continue,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            full_decode_verify: false,
            is_running: false,
            is_paused: false,
            pause_after_current: false,
            waiting_reason: None,
        }
    }

    fn make_completed_job(
        id: &str,
        queue_id: &str,
        pos: i64,
        src: &Path,
        dst: &Path,
        src_fp: Option<SourceFingerprint>,
        out_fp: Option<SourceFingerprint>,
    ) -> JobRecord {
        let now = chrono::Utc::now().timestamp();
        JobRecord {
            id: id.to_string(),
            queue_id: queue_id.to_string(),
            batch_id: "b1".to_string(),
            position: pos,
            source_path: src.to_string_lossy().to_string(),
            source_rel_path: src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            source_root: src.parent().map(|p| p.to_string_lossy().to_string()),
            source_fingerprint: src_fp,
            destination_path: dst.to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Completed,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: 1024,
            output_bytes: Some(512),
            output_fingerprint: out_fp,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: true,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: Some(now),
        }
    }

    #[test]
    fn cleanup_candidate_discovery_is_bounded_for_one_selected_job_in_10k_db() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("db");
        let q1 = make_queue("q-main", 0);
        let q2 = make_queue("q-other", 1);
        db.upsert_queue(&q1).expect("q1");
        db.upsert_queue(&q2).expect("q2");

        let src = dir.path().join("selected_orig.mp4");
        let dst = dir.path().join("selected_out.mp4");
        std::fs::write(&src, b"original-video-bytes-0001").expect("write src");
        std::fs::write(&dst, b"encoded-video-bytes").expect("write dst");
        let src_fp = capture_file_identity(&src).expect("src fp");
        let out_fp = capture_file_identity(&dst).expect("out fp");

        // Insert 10,000 completed jobs into SQLite (1 real selected job + 9,999 background jobs).
        let mut batch = Vec::with_capacity(10_000);
        batch.push(make_completed_job(
            "job-selected",
            &q1.id,
            0,
            &src,
            &dst,
            Some(src_fp.clone()),
            Some(out_fp.clone()),
        ));
        for i in 1..10_000usize {
            let fake_src = dir.path().join(format!("clip_{i:05}.mp4"));
            let fake_dst = dir.path().join(format!("out_{i:05}.mp4"));
            batch.push(make_completed_job(
                &format!("job-{i:05}"),
                if i % 2 == 0 { &q1.id } else { &q2.id },
                i as i64,
                &fake_src,
                &fake_dst,
                None,
                None,
            ));
        }
        db.upsert_jobs_batch(&batch).expect("insert 10k jobs");

        // Reviewing 1 selected job must decode O(1) records and run exactly 1 Trash probe.
        let selected = vec!["job-selected".to_string()];
        let (cands, metrics) =
            build_cleanup_candidates_for_jobs_with_metrics(&db, &q1.id, Some(&selected))
                .expect("bounded discovery");
        assert_eq!(cands.len(), 1);
        assert!(
            cands[0].eligible,
            "unblocked selected job should be eligible"
        );
        assert_eq!(
            metrics.decoded_job_records, 1,
            "must decode only the 1 selected job (not 10,000)"
        );
        assert_eq!(
            metrics.trash_probes, 1,
            "must probe Trash support only once for the 1 selected job"
        );

        // Cross-queue reference to the same source must still block eligibility.
        let mut blocking_job = make_completed_job(
            "job-cross-ref",
            &q2.id,
            10_001,
            &src,
            &dir.path().join("other_out.mp4"),
            Some(src_fp.clone()),
            Some(out_fp.clone()),
        );
        blocking_job.status = JobStatus::Queued;
        db.upsert_job(&blocking_job)
            .expect("upsert cross-queue ref");

        let (cands2, metrics2) =
            build_cleanup_candidates_for_jobs_with_metrics(&db, &q1.id, Some(&selected))
                .expect("bounded discovery with cross-queue ref");
        assert_eq!(cands2.len(), 1);
        assert!(
            !cands2[0].eligible,
            "cross-queue queued reference must block cleanup"
        );
        assert_eq!(
            metrics2.decoded_job_records, 2,
            "must decode only the selected job + 1 matching cross-queue reference"
        );
        assert_eq!(metrics2.trash_probes, 1);

        // Remove the cross-queue blocker and verify protected & replaced files are refused at execution.
        db.delete_job("job-cross-ref").expect("delete cross-ref");

        // 1) Mark source protected -> execution must refuse and keep the file.
        let protected_list = vec![src.to_string_lossy().to_string()];
        db.set_workspace_json("ws_protected_sources", &protected_list)
            .expect("mark protected");
        let prot_err = execute_cleanup_for_job_with_options(&db, None, "job-selected", false, true)
            .unwrap_err();
        assert!(
            prot_err.contains("Protected"),
            "expected protection refusal, got: {prot_err}"
        );
        assert!(src.is_file(), "protected source must survive");

        // 2) Unprotect, then modify/replace source on disk -> execution must refuse due to fingerprint mismatch.
        let empty_prot: Vec<String> = Vec::new();
        db.set_workspace_json("ws_protected_sources", &empty_prot)
            .expect("clear protected");
        std::fs::write(&src, b"user-replaced-source-with-different-content!!")
            .expect("replace src");
        let rep_err = execute_cleanup_for_job_with_options(&db, None, "job-selected", false, true)
            .unwrap_err();
        assert!(
            rep_err.contains("modified")
                || rep_err.contains("fingerprint")
                || rep_err.contains("changed")
                || rep_err.contains("identity"),
            "expected replaced-file refusal, got: {rep_err}"
        );
        assert!(src.is_file(), "replaced source must survive");
    }

    #[test]
    fn passive_listed_sibling_does_not_block_cleanup_and_is_pruned() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q1 = make_queue("q-main", 0);
        let q2 = make_queue("q-other", 1);
        db.upsert_queue(&q1).expect("q1");
        db.upsert_queue(&q2).expect("q2");

        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.compressed.mp4");
        std::fs::write(&src, b"original-source-content").expect("write src");
        std::fs::write(&out, b"encoded-output-content").expect("write out");
        let src_fp = capture_file_identity(&src).expect("src_fp");
        let out_fp = capture_file_identity_with_blake3(&out).expect("out_fp");

        let mut completed = make_completed_job(
            "job-completed",
            &q1.id,
            1,
            &src,
            &out,
            Some(src_fp.clone()),
            Some(out_fp.clone()),
        );
        completed.output_bytes = Some(out_fp.size_bytes);
        db.upsert_job(&completed).expect("upsert completed");

        let mut listed_sibling = make_completed_job(
            "job-listed-other-tab",
            &q2.id,
            1,
            &src,
            &dir.path().join("unused.mp4"),
            Some(src_fp.clone()),
            None,
        );
        listed_sibling.status = JobStatus::Listed;
        db.upsert_job(&listed_sibling).expect("upsert listed");

        let all = db.list_all_jobs().expect("all jobs");
        let (eligible, reason) = evaluate_cleanup_eligibility(&completed, &all, false);
        assert!(
            eligible,
            "passive Listed sibling must not block: {reason:?}"
        );

        let cleaned = execute_cleanup_for_job_with_options(&db, None, &completed.id, false, true)
            .expect("cleanup with listed sibling");
        assert_eq!(cleaned.cleanup_outcome, CleanupOutcome::Trashed);
        assert!(!src.exists(), "source should be deleted");
        assert!(
            db.get_job(&listed_sibling.id)
                .expect("get sibling")
                .is_none(),
            "stale passive Listed sibling should be removed after source cleanup"
        );
    }

    #[test]
    fn unattended_cleanup_blocks_on_retryable_sibling_while_manual_allows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.compressed.mp4");
        std::fs::write(&src, b"original-source-content").expect("write src");
        std::fs::write(&out, b"encoded-output-content").expect("write out");
        let src_fp = capture_file_identity(&src).expect("src_fp");
        let out_fp = capture_file_identity_with_blake3(&out).expect("out_fp");

        let mut completed = make_completed_job(
            "job-completed",
            "q-main",
            1,
            &src,
            &out,
            Some(src_fp.clone()),
            Some(out_fp.clone()),
        );
        completed.output_bytes = Some(out_fp.size_bytes);
        completed.cleanup_policy = CleanupPolicy::TrashAfterEachFile;
        completed.consent_id = Some("consent-1".to_string());

        for status in [
            JobStatus::Failed,
            JobStatus::Canceled,
            JobStatus::Interrupted,
            JobStatus::NeedsAttention,
        ] {
            let mut sibling = make_completed_job(
                "job-sibling",
                "q-main",
                2,
                &src,
                &dir.path().join("other.mp4"),
                Some(src_fp.clone()),
                None,
            );
            sibling.status = status;
            sibling.cleanup_policy = CleanupPolicy::TrashAfterEachFile;

            let all = vec![completed.clone(), sibling];
            let (unattended_ok, unattended_reason) =
                evaluate_cleanup_eligibility(&completed, &all, true);
            assert!(
                !unattended_ok,
                "unattended cleanup must hold source for retryable sibling status {status:?}"
            );
            assert!(unattended_reason.is_some());

            let (manual_ok, manual_reason) =
                evaluate_cleanup_eligibility(&completed, &all, false);
            assert!(
                manual_ok,
                "manual cleanup/replacement must not be blocked by terminal sibling {status:?}: {manual_reason:?}"
            );
        }
    }

    fn fake_dev_and_ino(fp: &SourceFingerprint, dev: &str, ino: &str) -> SourceFingerprint {
        let mut changed = fp.clone();
        changed.volume_id = format!("dev:{dev}");
        changed.file_id = format!("dev:{dev}:ino:{ino}");
        changed
    }

    #[test]
    fn same_volume_replacement_does_not_inherit_cleanup_consent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q = make_queue("q-same-volume", 0);
        db.upsert_queue(&q).unwrap();
        let src = dir.path().join("source.mp4");
        let out = dir.path().join("encoded.mp4");
        std::fs::write(&src, b"original").unwrap();
        std::fs::write(&out, b"encoded").unwrap();
        let live_src = capture_file_identity_with_blake3(&src).unwrap();
        let live_out = capture_file_identity_with_blake3(&out).unwrap();
        for replace_source in [true, false] {
            let mut saved_src = live_src.clone();
            let mut saved_out = live_out.clone();
            let replaced = if replace_source { &mut saved_src } else { &mut saved_out };
            replaced.file_id.push_str("-previous");
            let mut job = make_completed_job(
                "swapped-id", &q.id, 1, &src, &out, Some(saved_src), Some(saved_out),
            );
            job.output_bytes = Some(live_out.size_bytes);
            job.cleanup_policy = CleanupPolicy::TrashAfterEachFile;
            job.batch_id = "batch-swap".to_string();
            db.upsert_job(&job).unwrap();
            record_batch_cleanup_consent(&db, &q.id, &job.batch_id, &[job.id.clone()]).unwrap();
            for unattended in [false, true] {
                let err = execute_cleanup_for_job_with_options(
                    &db, None, &job.id, unattended, false,
                ).unwrap_err();
                assert!(err.contains("identity"), "{err}");
                assert!(src.is_file() && out.is_file());
            }
        }
    }

    #[test]
    fn changed_device_and_inode_at_same_path_allowed_without_matching_other_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q = make_queue("q-remount", 0);
        db.upsert_queue(&q).expect("upsert queue");

        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.compressed.mp4");
        std::fs::write(&src, b"original-source-bytes-remount").expect("write src");
        std::fs::write(&out, b"encoded-output-bytes-remount").expect("write out");
        let live_src = capture_file_identity(&src).expect("live_src");
        let live_out = capture_file_identity_with_blake3(&out).expect("live_out");

        // Arbitrary unrelated device ID AND inode number.
        let stale_src = fake_dev_and_ino(&live_src, "9999991", "1111111");
        let stale_out = fake_dev_and_ino(&live_out, "9999992", "2222222");

        let mut job = make_completed_job(
            "job-remount",
            &q.id,
            1,
            &src,
            &out,
            Some(stale_src.clone()),
            Some(stale_out.clone()),
        );
        job.output_bytes = Some(live_out.size_bytes);
        db.upsert_job(&job).expect("upsert job");

        // Path-keyed association matches same path, does NOT match an unrelated copy at another path.
        let norm = crate::catalog::normalize_display_path(&src);
        assert!(job_references_same_source(&job, &norm, Some(&live_src)));
        let other_path = dir.path().join("unrelated-copy.mp4");
        let other_norm = crate::catalog::normalize_display_path(&other_path);
        assert!(!job_references_same_source(&job, &other_norm, Some(&live_src)));

        // preview_guarded_trash accepts changed dev + ino at same path and emits fresh live IDs.
        let plan = preview_guarded_trash(
            &db,
            Some(&q.id),
            &[job.id.clone()],
            RemovalReason::QueueSpecificItems,
        )
        .expect("preview should succeed");
        assert_eq!(plan.items.len(), 1);
        assert!(
            plan.items[0].eligible,
            "remounted file at same path should be eligible in preview: {:?}",
            plan.items[0].reason
        );
        assert_eq!(plan.items[0].volume_id, live_src.volume_id);
        assert_eq!(plan.items[0].file_id, live_src.file_id);

        // Protection decision on another path with identical content/stale ID does NOT match when path is supplied.
        let mut prot_other = make_completed_job(
            "job-prot-other",
            &q.id,
            2,
            &other_path,
            &dir.path().join("other-out.mp4"),
            Some(stale_src.clone()),
            None,
        );
        prot_other.status = JobStatus::Listed;
        db.upsert_job(&prot_other).expect("upsert prot_other");
        let mut decisions: HashMap<String, String> = HashMap::new();
        decisions.insert(prot_other.id.clone(), "protected".to_string());
        db.set_workspace_json("ws_job_decisions", &decisions)
            .expect("set decision");
        assert!(
            !is_file_protected(&db, Some(&src), Some(&live_src)).expect("check protected by path"),
            "unrelated copy at another path must not protect this path"
        );

        // Manual cleanup succeeds with changed dev + ino and records live fingerprints.
        decisions.clear();
        db.set_workspace_json("ws_job_decisions", &decisions)
            .expect("clear decision");
        let cleaned = execute_cleanup_for_job_with_options(&db, None, &job.id, false, true)
            .expect("manual cleanup after dev/ino change should succeed");
        assert_eq!(cleaned.cleanup_outcome, CleanupOutcome::Trashed);
        assert_eq!(
            cleaned.source_fingerprint.as_ref().map(|f| f.file_id.as_str()),
            Some(live_src.file_id.as_str())
        );
        assert_eq!(
            cleaned.output_fingerprint.as_ref().map(|f| f.file_id.as_str()),
            Some(live_out.file_id.as_str())
        );
        assert!(!src.exists(), "source should be removed after manual cleanup");
    }

    #[test]
    fn unattended_cleanup_allows_changed_dev_and_ino_when_consent_and_content_match() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q = make_queue("q-unattended-remount", 0);
        db.upsert_queue(&q).expect("upsert queue");

        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.compressed.mp4");
        std::fs::write(&src, b"original-source-unattended").expect("write src");
        std::fs::write(&out, b"encoded-output-unattended").expect("write out");
        let live_src = capture_file_identity(&src).expect("live_src");
        let live_out = capture_file_identity_with_blake3(&out).expect("live_out");

        let stale_src = fake_dev_and_ino(&live_src, "8888881", "3333331");
        let stale_out = fake_dev_and_ino(&live_out, "8888882", "3333332");

        let mut job = make_completed_job(
            "job-unattended",
            &q.id,
            1,
            &src,
            &out,
            Some(stale_src),
            Some(stale_out),
        );
        job.output_bytes = Some(live_out.size_bytes);
        job.cleanup_policy = CleanupPolicy::TrashAfterEachFile;
        job.batch_id = "b-remount".to_string();
        db.upsert_job(&job).expect("upsert job");

        let _consent_id =
            record_batch_cleanup_consent(&db, &q.id, "b-remount", &[job.id.clone()])
                .expect("record consent");

        // Unattended cleanup verifies consent strictly and checks content at the authorized path.
        // Note: on volumes without OS Trash it fails for Trash support, not dev/ino mismatch.
        let res = execute_cleanup_for_job_with_options(&db, None, &job.id, true, false);
        match res {
            Ok(cleaned) => assert_eq!(cleaned.cleanup_outcome, CleanupOutcome::Trashed),
            Err(err) => assert!(
                err.contains("Trash"),
                "expected only Trash-support failure if unsupported, got: {err}"
            ),
        }
    }

    fn parse_review_token(err: &str) -> &str {
        err.strip_prefix("REPLACE_REVIEW:")
            .and_then(|rest| rest.split_once(':'))
            .map(|(tok, _)| tok)
            .expect("expected REPLACE_REVIEW:<token>:<reason>")
    }

    #[test]
    fn review_cleanup_requires_exact_token_for_warnings_and_stores_no_token() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q = make_queue("q-review", 0);
        db.upsert_queue(&q).expect("upsert queue");

        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.compressed.mp4");
        std::fs::write(&src, b"original-review-content").expect("write src");
        std::fs::write(&out, b"encoded-review-content").expect("write out");
        let out_fp = capture_file_identity(&out).expect("out_fp");

        // Missing recorded fingerprints + protected source -> REPLACE_REVIEW token required.
        let mut job = make_completed_job("job-review", &q.id, 1, &src, &out, None, None);
        job.output_bytes = Some(out_fp.size_bytes);
        db.upsert_job(&job).expect("upsert job");
        let prot = vec![src.to_string_lossy().to_string()];
        db.set_workspace_json("ws_protected_sources", &prot)
            .expect("protect src");

        let err = execute_cleanup_for_job_with_review(&db, None, &job.id, false, true, None)
            .unwrap_err();
        let token = parse_review_token(&err).to_string();
        assert!(err.contains("protected") && err.contains("missing"), "got: {err}");
        assert!(src.exists(), "must not delete before token approval");

        // Raw token must not be stored in job state.
        let saved = db.get_job(&job.id).expect("get job").expect("job exists");
        assert!(
            saved.cleanup_error.as_deref().is_none_or(|e| !e.contains(&token)),
            "raw token must not be persisted"
        );

        // Wrong token is rejected.
        let bad_err = execute_cleanup_for_job_with_review(
            &db,
            None,
            &job.id,
            false,
            true,
            Some("deadbeef"),
        )
        .unwrap_err();
        assert_eq!(parse_review_token(&bad_err), token);
        assert!(src.exists());

        // Real mismatch changes the required token so old token cannot override new state.
        std::fs::write(&src, b"modified-review-content-longer").expect("modify src");
        let mismatch_err = execute_cleanup_for_job_with_review(
            &db,
            None,
            &job.id,
            false,
            true,
            Some(&token),
        )
        .unwrap_err();
        let new_token = parse_review_token(&mismatch_err).to_string();
        assert_ne!(new_token, token);
        assert!(src.exists());

        // Exact token for current live state succeeds and records live fingerprints.
        let live_src = capture_file_identity(&src).expect("live_src");
        let live_out = capture_file_identity(&out).expect("live_out");
        let cleaned = execute_cleanup_for_job_with_review(
            &db,
            None,
            &job.id,
            false,
            true,
            Some(&new_token),
        )
        .expect("exact token should override warnings");
        assert_eq!(cleaned.cleanup_outcome, CleanupOutcome::Trashed);
        assert_eq!(
            cleaned.source_fingerprint.as_ref().map(|f| f.file_id.as_str()),
            Some(live_src.file_id.as_str())
        );
        assert_eq!(
            cleaned.output_fingerprint.as_ref().map(|f| f.file_id.as_str()),
            Some(live_out.file_id.as_str())
        );
        assert!(!src.exists());
    }

    #[test]
    fn review_cleanup_blocks_non_overridable_conditions_and_unattended() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q = make_queue("q-review-hard", 0);
        db.upsert_queue(&q).expect("upsert queue");

        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.out.mp4");
        std::fs::write(&src, b"src-bytes").expect("write src");
        std::fs::write(&out, b"out-bytes").expect("write out");
        let out_fp = capture_file_identity(&out).expect("out_fp");

        // Alias (destination_path == source_path) is never overridable.
        let mut alias_job = make_completed_job("job-alias", &q.id, 1, &src, &src, None, None);
        alias_job.output_bytes = Some(out_fp.size_bytes);
        db.upsert_job(&alias_job).expect("upsert alias");
        let alias_err =
            execute_cleanup_for_job_with_review(&db, None, &alias_job.id, false, true, Some("x"))
                .unwrap_err();
        assert!(!alias_err.starts_with("REPLACE_REVIEW:"), "got: {alias_err}");

        // Blocking active sibling job is never overridable.
        let mut main_job = make_completed_job("job-main", &q.id, 2, &src, &out, None, None);
        main_job.output_bytes = Some(out_fp.size_bytes);
        db.upsert_job(&main_job).expect("upsert main");
        let mut blocker = make_completed_job("job-blocker", &q.id, 3, &src, &out, None, None);
        blocker.status = JobStatus::Encoding;
        db.upsert_job(&blocker).expect("upsert blocker");
        let block_err =
            execute_cleanup_for_job_with_review(&db, None, &main_job.id, false, true, Some("x"))
                .unwrap_err();
        assert!(!block_err.starts_with("REPLACE_REVIEW:"), "got: {block_err}");

        // Unattended never emits REPLACE_REVIEW.
        db.delete_job(&blocker.id).expect("delete blocker");
        let unatt_err =
            execute_cleanup_for_job_with_review(&db, None, &main_job.id, true, false, Some("x"))
                .unwrap_err();
        assert!(!unatt_err.starts_with("REPLACE_REVIEW:"), "got: {unatt_err}");

        // Missing source file is never overridable.
        std::fs::remove_file(&src).expect("remove src");
        let missing_err =
            execute_cleanup_for_job_with_review(&db, None, &main_job.id, false, true, Some("x"))
                .unwrap_err();
        assert!(!missing_err.starts_with("REPLACE_REVIEW:"), "got: {missing_err}");
    }

    #[test]
    fn review_cleanup_allows_missing_output_size_if_live_nonzero_and_keeps_zero_blocked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q = make_queue("q-review-size", 0);
        db.upsert_queue(&q).expect("upsert queue");

        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.out.mp4");
        std::fs::write(&src, b"src-content-123").expect("write src");
        std::fs::write(&out, b"nonzero-out-bytes").expect("write out");
        let live_src = capture_file_identity_with_blake3(&src).expect("live_src");
        let live_out = capture_file_identity_with_blake3(&out).expect("live_out");

        // Missing stored output_bytes with nonzero live output -> reviewable warning.
        let mut job = make_completed_job(
            "job-missing-size",
            &q.id,
            1,
            &src,
            &out,
            Some(live_src.clone()),
            Some(live_out.clone()),
        );
        job.output_bytes = None;
        db.upsert_job(&job).expect("upsert job");

        let err = execute_cleanup_for_job_with_review(&db, None, &job.id, false, true, None)
            .unwrap_err();
        let tok = parse_review_token(&err).to_string();
        assert!(err.contains("output size is missing"), "got: {err}");

        // Stored full BLAKE3 source hash must be preserved after review override.
        let cleaned =
            execute_cleanup_for_job_with_review(&db, None, &job.id, false, true, Some(&tok))
                .expect("review token should approve missing stored output size");
        assert_eq!(cleaned.cleanup_outcome, CleanupOutcome::Trashed);
        assert_eq!(
            cleaned.source_fingerprint.as_ref().and_then(|f| f.full_blake3.as_deref()),
            live_src.full_blake3.as_deref()
        );

        // 0-byte live output is never overridable.
        std::fs::write(&src, b"src-content-zero").expect("write src2");
        std::fs::write(&out, b"").expect("write zero out");
        let mut zero_job = make_completed_job("job-zero-out", &q.id, 2, &src, &out, None, None);
        zero_job.output_bytes = None;
        db.upsert_job(&zero_job).expect("upsert zero job");
        let zero_err =
            execute_cleanup_for_job_with_review(&db, None, &zero_job.id, false, true, Some("x"))
                .unwrap_err();
        assert!(!zero_err.starts_with("REPLACE_REVIEW:"), "got: {zero_err}");
    }

    #[test]
    fn review_cleanup_reports_full_blake3_mismatch_and_precise_diffs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q = make_queue("q-review-diff", 0);
        db.upsert_queue(&q).expect("upsert queue");

        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.out.mp4");
        std::fs::write(&src, b"src-blake3-check").expect("write src");
        std::fs::write(&out, b"out-blake3-check").expect("write out");
        let mut stored_src = capture_file_identity_with_blake3(&src).expect("stored_src");
        let live_out = capture_file_identity_with_blake3(&out).expect("live_out");
        stored_src.full_blake3 = Some("0000000000000000".to_string());
        stored_src.size_bytes = 9999;

        let mut job = make_completed_job(
            "job-diff",
            &q.id,
            1,
            &src,
            &out,
            Some(stored_src),
            Some(live_out.clone()),
        );
        job.output_bytes = Some(live_out.size_bytes);
        db.upsert_job(&job).expect("upsert job");

        let err = execute_cleanup_for_job_with_review(&db, None, &job.id, false, true, None)
            .unwrap_err();
        assert!(err.starts_with("REPLACE_REVIEW:"), "got: {err}");
        assert!(err.contains("size 9999 ->"), "expected size diff, got: {err}");
        assert!(
            err.contains("full BLAKE3 changed"),
            "expected full BLAKE3 diff, got: {err}"
        );
    }

    #[test]
    fn verify_batch_consent_matches_path_size_recipe_across_dev_and_ino_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).expect("open db");
        let q = make_queue("q-consent", 0);
        db.upsert_queue(&q).expect("upsert queue");

        let src = dir.path().join("clip.mp4");
        let out = dir.path().join("clip.out.mp4");
        std::fs::write(&src, b"consent-source-bytes").expect("write src");
        std::fs::write(&out, b"consent-output-bytes").expect("write out");
        let live_src = capture_file_identity(&src).expect("live_src");
        let live_out = capture_file_identity(&out).expect("live_out");

        let mut job = make_completed_job(
            "job-consent",
            &q.id,
            1,
            &src,
            &out,
            Some(live_src.clone()),
            Some(live_out),
        );
        job.input_bytes = live_src.size_bytes;
        job.batch_id = "b-consent".to_string();
        db.upsert_job(&job).expect("upsert job");

        let _consent_id =
            record_batch_cleanup_consent(&db, &q.id, "b-consent", &[job.id.clone()])
                .expect("record consent");

        // Changing device ID and inode after consent still validates for the same path, size, and recipe.
        let mut remounted_job = db.get_job(&job.id).expect("get job").expect("job exists");
        remounted_job.source_fingerprint = Some(fake_dev_and_ino(&live_src, "7777", "8888"));
        verify_batch_consent(&db, &remounted_job).expect("consent valid after dev/ino change");

        // Changing source path must fail consent.
        let mut moved_job = remounted_job.clone();
        moved_job.source_path = dir.path().join("different.mp4").to_string_lossy().to_string();
        assert!(
            verify_batch_consent(&db, &moved_job).is_err(),
            "different source path must fail batch consent"
        );

        // Changing recorded size must fail consent.
        let mut resized_job = remounted_job;
        resized_job.input_bytes += 1;
        assert!(
            verify_batch_consent(&db, &resized_job).is_err(),
            "changed recorded size must fail batch consent"
        );

        // Review token hashes content fields only (independent of device/inode IDs).
        let a = fake_dev_and_ino(&live_src, "100", "200");
        let b = fake_dev_and_ino(&live_src, "300", "400");
        let reasons = vec!["test".to_string()];
        let tok_a = compute_replace_review_token(
            "job-1",
            "manual_cleanup_trash",
            &job.source_path,
            &job.destination_path,
            &a,
            &a,
            &reasons,
        )
        .expect("tok_a");
        let tok_b = compute_replace_review_token(
            "job-1",
            "manual_cleanup_trash",
            &job.source_path,
            &job.destination_path,
            &b,
            &b,
            &reasons,
        )
        .expect("tok_b");
        assert_eq!(tok_a, tok_b, "review token must not depend on dev/ino IDs");
    }
}
