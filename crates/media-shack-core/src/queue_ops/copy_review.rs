#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use crate::cleanup::{find_blocking_job_reference, is_file_protected};
use crate::models::{JobStatus, SourceFingerprint};
use crate::platform::{
    capture_file_identity, capture_file_identity_with_sampled_blake3, capture_full_blake3_for_path, destination_capabilities,
    fault_tolerant_replace_impl, move_to_recoverable_trash_verified,
};
use crate::scheduler::Scheduler;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyDisposition {
    Keep,
    Replace,
    Delete,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CopyChoice {
    pub path: String,
    pub disposition: CopyDisposition,
}

#[derive(Clone, Debug, Serialize)]
pub struct CopyReviewRow {
    pub path: String,
    pub replace_blocked: Option<String>,
    pub delete_blocked: Option<String>,
    pub replacement_path: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CopyReview {
    pub token: String,
    pub rows: Vec<CopyReviewRow>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CopyActionResult {
    pub path: String,
    pub disposition: CopyDisposition,
    pub error: Option<String>,
    pub backup_path: Option<String>,
    pub replacement_path: Option<String>,
}

pub(crate) struct CopyReviewSnapshot {
    pub(crate) job_id: String,
    view: CopyReview,
    source_path: String,
    source: SourceFingerprint,
    destination_path: String,
    intent_final_path: Option<String>,
    attempt_id: Option<String>,
    encoded_extension: String,
    intent_id: Option<String>,
    stage: PathBuf,
    staged: SourceFingerprint,
    targets: BTreeMap<String, SourceFingerprint>,
}

fn physically_matches(a: &SourceFingerprint, b: &SourceFingerprint) -> bool {
    a.volume_id == b.volume_id && a.file_id == b.file_id && a.link_count == b.link_count
        && a.size_bytes == b.size_bytes && a.mtime_ns == b.mtime_ns && a.head_hash == b.head_hash
}

fn matches_or_sampled_matches(saved: &SourceFingerprint, live: &SourceFingerprint) -> bool {
    physically_matches(saved, live)
        || (saved.size_bytes == live.size_bytes
            && !saved.head_hash.is_empty()
            && saved.head_hash == live.head_hash
            && saved.sampled_blake3.is_some()
            && saved.sampled_blake3 == live.sampled_blake3)
}

fn capture_live(path: &Path) -> Result<SourceFingerprint, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|err| err.to_string())?;
    if !meta.is_file() {
        return Err("Not a regular file at the reviewed path.".into());
    }
    let fp = capture_file_identity(path)?;
    if fp.volume_id.is_empty() || fp.file_id.is_empty() || fp.link_count == 0 {
        return Err("The filesystem did not report a verifiable file identity.".into());
    }
    Ok(fp)
}

fn same_quick(a: &SourceFingerprint, b: &SourceFingerprint) -> bool {
    a.size_bytes == b.size_bytes && !a.head_hash.is_empty() && a.head_hash == b.head_hash
}

fn exact_hash(path: &Path, expected: &SourceFingerprint) -> Result<String, String> {
    let hash = capture_full_blake3_for_path(path, None, None)?;
    if !physically_matches(expected, &capture_live(path)?) {
        return Err("File changed while matching copies.".into());
    }
    Ok(hash)
}

fn replacement_path(path: &Path, encoded_extension: &str) -> PathBuf {
    if path.extension().and_then(|e| e.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case(encoded_extension)) {
        path.to_owned()
    } else {
        path.with_extension(encoded_extension)
    }
}

#[deny(unused_must_use, clippy::let_underscore_must_use)]
fn show_row(
    sched: &Scheduler,
    jobs: &[crate::models::JobRecord],
    job_id: &str,
    path: &str,
    fp: &SourceFingerprint,
    encoded_extension: &str,
) -> Result<CopyReviewRow, String> {
    let p = Path::new(path);
    let blocked = if fp.link_count != 1 {
        Some("This path has hard links. Keep it to avoid touching another link.".into())
    } else if is_file_protected(&sched.db, Some(p), Some(fp))? {
        Some("This original is protected.".into())
    } else {
        find_blocking_job_reference(jobs, Some(job_id), None, p, Some(fp), false, None)
    };
    let replace_blocked = blocked.clone().or_else(|| {
        let destination = replacement_path(p, encoded_extension);
        match std::fs::symlink_metadata(&destination) {
            Ok(_) if !crate::platform::paths_refer_to_same_file(&destination, p) => {
                Some("Another file already exists at the replacement path.".into())
            }
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Some("The replacement destination could not be checked.".into()),
            _ => None,
        }
    });
    let delete_blocked = blocked.or_else(|| match destination_capabilities(p) {
        Ok(caps) if caps.supports_trash => None,
        _ => Some("Recoverable Trash is unavailable for this path.".into()),
    });
    let destination = replacement_path(p, encoded_extension);
    let replacement_path = (!crate::platform::paths_refer_to_same_file(&destination, p))
        .then(|| destination.to_string_lossy().into_owned());
    Ok(CopyReviewRow { path: path.to_string(), replace_blocked, delete_blocked, replacement_path })
}

fn matching_paths(
    sched: &Scheduler,
    owner_path: &str,
    source_fp: &SourceFingerprint,
    original_still_present: bool,
) -> Result<BTreeMap<String, SourceFingerprint>, String> {
    let candidates = {
        let conn = sched.db.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT l.path FROM media_files f JOIN file_locations l ON l.file_key = f.file_key
             WHERE f.size_bytes = ?1 AND f.head_hash = ?2 AND l.is_current = 1 AND l.is_online = 1
             UNION SELECT j.source_path FROM jobs j WHERE j.input_bytes = ?1 AND
             json_extract(j.source_fingerprint_json, '$.head_hash') = ?2",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![source_fp.size_bytes as i64, source_fp.head_hash], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<BTreeSet<_>, _>>().map_err(|e| e.to_string())?
    };
    let mut quick_matches = BTreeMap::new();
    for path in candidates {
        if path == owner_path { continue; }
        let p = Path::new(&path);
        if let Ok(fp) = capture_live(p) {
            if same_quick(source_fp, &fp) && (fp.volume_id != source_fp.volume_id || fp.file_id != source_fp.file_id) {
                quick_matches.insert(path, fp);
            }
        }
    }
    let mut targets = BTreeMap::new();
    if !quick_matches.is_empty() {
        let root_hash = if original_still_present {
            exact_hash(Path::new(owner_path), source_fp)?
        } else {
            source_fp.full_blake3.clone().ok_or("Original content record is unavailable.")?
        };
        for (path, fp) in quick_matches {
            if exact_hash(Path::new(&path), &fp).ok().as_ref() == Some(&root_hash) {
                targets.insert(path, fp);
            }
        }
    }
    if original_still_present {
        targets.insert(owner_path.to_owned(), source_fp.clone());
    }
    Ok(targets)
}

pub(crate) fn needs_copy_review(
    sched: &Scheduler,
    job: &crate::models::JobRecord,
) -> Result<bool, String> {
    let saved = job.source_fingerprint.as_ref().ok_or("Missing original identity.")?;
    let live = capture_live(Path::new(&job.source_path))?;
    if !physically_matches(saved, &live) {
        return Err("Original changed since encoding.".into());
    }
    Ok(matching_paths(sched, &job.source_path, saved, true)?.len() > 1)
}

pub(crate) fn prepare(sched: &Scheduler, job_id: &str) -> Result<Option<(CopyReview, CopyReviewSnapshot)>, String> {
    let owner = sched.db.get_job(job_id)?.ok_or("Job is not available.")?;
    let intent = sched.db.get_latest_publish_intent_for_job(job_id)?
        .filter(|intent| intent.state == "awaiting_exact_path_review");
    let completed = owner.status == JobStatus::Completed;
    if intent.as_ref().is_some_and(|it| {
        completed || it.attempt_id.is_empty() || owner.current_attempt_id.as_ref() != Some(&it.attempt_id)
            || owner.staged_path.as_ref() != Some(&it.staged_path)
    }) {
        return Err("The staged output no longer belongs to this encode. Refresh the queue.".into());
    }
    if !completed && (owner.status != JobStatus::NeedsAttention || intent.is_none()) {
        return Ok(None);
    }
    if completed && crate::platform::paths_refer_to_same_file(
        Path::new(&owner.source_path), Path::new(&owner.destination_path),
    ) {
        return Ok(None);
    }
    let source = Path::new(&owner.source_path);
    let Some(source_fp) = owner.source_fingerprint.as_ref() else {
        return if completed { Ok(None) } else { Err("Original has no recorded file identity.".into()) };
    };
    let original_still_present = capture_live(source).is_ok_and(|live| physically_matches(source_fp, &live));
    if !original_still_present && source_fp.full_blake3.is_none() {
        return if completed { Ok(None) } else {
            Err("Original location changed and there is no exact content record for the remaining copies.".into())
        };
    }
    let targets = matching_paths(sched, &owner.source_path, source_fp, original_still_present)?;
    if completed && targets.len() < 2 { return Ok(None); }
    let stage = PathBuf::from(intent.as_ref().map(|intent| intent.staged_path.as_str())
        .unwrap_or(&owner.destination_path));
    let staged = capture_live(&stage)?;
    let verified = if let Some(intent) = &intent {
        intent.matches_staged_file(&staged)
    } else {
        owner.output_fingerprint.as_ref().is_some_and(|fp| physically_matches(fp, &staged))
    };
    if !verified {
        return Err("Encoded output changed or could not be verified. No originals were modified.".into());
    }
    if targets.values().any(|fp| fp.volume_id == staged.volume_id && fp.file_id == staged.file_id) {
        return Err("The encoded output aliases an original. No originals were modified.".into());
    }
    let paths: Vec<String> = targets.keys().cloned().collect();
    let ids: Vec<String> = targets.values().map(|fp| fp.file_id.clone()).collect();
    let jobs = sched.db.list_jobs_referencing_sources(&paths, &ids)?;
    let rows = targets.iter().map(|(path, fp)| show_row(sched, &jobs, job_id, path, fp, owner.recipe.container.ext()))
        .collect::<Result<Vec<_>, _>>()?;
    let view = CopyReview { token: uuid::Uuid::new_v4().to_string(), rows };
    let saved = CopyReviewSnapshot {
        job_id: job_id.to_string(), view: view.clone(), source_path: owner.source_path,
        source: source_fp.clone(), attempt_id: owner.current_attempt_id,
        destination_path: owner.destination_path,
        intent_final_path: intent.as_ref().map(|it| it.final_path.clone()),
        encoded_extension: owner.recipe.container.ext().to_owned(),
        intent_id: intent.map(|saved| saved.intent_id), stage, staged, targets,
    };
    Ok(Some((view, saved)))
}

#[must_use]
#[deny(unused_must_use, clippy::let_underscore_must_use)]
pub(crate) fn apply(
    sched: &Scheduler,
    saved: CopyReviewSnapshot,
    token: &str,
    choices: Vec<CopyChoice>,
) -> Result<Vec<CopyActionResult>, String> {
    if saved.view.token != token {
        return Err("This review has changed. Open it again before applying choices.".into());
    }
    let _guard = sched.cleanup_lock.lock().map_err(|e| e.to_string())?;
    let owner = sched.db.get_job(&saved.job_id)?.ok_or("Job is no longer available.")?;
    let output_still_bound = match saved.intent_id.as_deref() {
        Some(expected) => owner.status == JobStatus::NeedsAttention
            && sched.db.get_latest_publish_intent_for_job(&saved.job_id)?.is_some_and(|intent| {
                intent.intent_id == expected && intent.state == "awaiting_exact_path_review"
                    && saved.intent_final_path.as_ref() == Some(&intent.final_path)
                    && owner.current_attempt_id.as_ref() == Some(&intent.attempt_id)
                    && owner.staged_path.as_ref() == Some(&intent.staged_path)
                    && intent.matches_staged_file(&saved.staged)
                    && Path::new(&intent.staged_path) == saved.stage
            }),
        None => owner.status == JobStatus::Completed && Path::new(&owner.destination_path) == saved.stage
            && owner.output_fingerprint.as_ref().is_some_and(|fp| physically_matches(fp, &saved.staged)),
    };
    if !output_still_bound || owner.source_path != saved.source_path
        || owner.destination_path != saved.destination_path
        || owner.current_attempt_id != saved.attempt_id
        || owner.recipe.container.ext() != saved.encoded_extension
        || !owner.source_fingerprint.as_ref().is_some_and(|fp| physically_matches(fp, &saved.source))
        || !physically_matches(&saved.staged, &capture_live(&saved.stage)?)
    {
        return Err("The job or its output changed. No originals were modified.".into());
    }
    let mut selected = BTreeSet::new();
    for choice in &choices {
        if !selected.insert(choice.path.as_str()) || !saved.targets.contains_key(&choice.path) {
            return Err("The request included an unknown or repeated path. No originals were modified.".into());
        }
    }
    let paths: Vec<String> = choices.iter().map(|choice| choice.path.clone()).collect();
    let ids: Vec<String> = choices.iter().map(|choice| saved.targets[&choice.path].file_id.clone()).collect();
    let jobs = sched.db.list_jobs_referencing_sources(&paths, &ids)?;
    let sampled_output = if choices.iter().any(|choice| matches!(choice.disposition, CopyDisposition::Replace)) {
        let current = capture_file_identity_with_sampled_blake3(&saved.stage, None, None)?;
        if !matches_or_sampled_matches(&saved.staged, &current) || current.sampled_blake3.is_none() {
            return Err("The encoded output changed before replacement. No originals were modified.".into());
        }
        Some(current)
    } else {
        None
    };
    let mut results = Vec::new();
    for choice in choices {
        if matches!(choice.disposition, CopyDisposition::Keep) { continue; }
        let path = Path::new(&choice.path);
        let expected = &saved.targets[&choice.path];
        let outcome: Result<Option<PathBuf>, String> = (|| {
            let mut live = capture_live(path)?;
            if !physically_matches(expected, &live) {
                let sampled_live = capture_file_identity_with_sampled_blake3(path, None, None)?;
                if !matches_or_sampled_matches(expected, &sampled_live) {
                    return Err("The original at this path changed; it was kept.".into());
                }
                live = sampled_live;
            }
            let row = show_row(sched, &jobs, &saved.job_id, &choice.path, &live, owner.recipe.container.ext())?;
            match choice.disposition {
                CopyDisposition::Keep => Ok(None),
                CopyDisposition::Delete => {
                    if let Some(reason) = row.delete_blocked { return Err(reason); }
                    move_to_recoverable_trash_verified(path, &live)?;
                    Ok(None)
                }
                CopyDisposition::Replace => {
                    if let Some(reason) = row.replace_blocked { return Err(reason); }
                    let work = tempfile::Builder::new().prefix(".ffq-copy-review-").tempdir_in(
                        path.parent().ok_or("Reviewed path has no parent directory.")?,
                    ).map_err(|e| e.to_string())?;
                    let output = work.path().join("encoded");
                    let stage_live = capture_file_identity_with_sampled_blake3(&saved.stage, None, None)?;
                    if !matches_or_sampled_matches(&saved.staged, &stage_live) {
                        return Err("Staged output changed; original kept.".into());
                    }
                    std::fs::copy(&saved.stage, &output).map_err(|e| e.to_string())?;
                    let copied = capture_file_identity_with_sampled_blake3(&output, None, None)?;
                    let stage_after = capture_file_identity_with_sampled_blake3(&saved.stage, None, None)?;
                    if !same_quick(&saved.staged, &copied) ||
                        !sampled_output.as_ref().is_some_and(|current|
                            current.sampled_blake3 == copied.sampled_blake3)
                        || !matches_or_sampled_matches(&saved.staged, &stage_after)
                    {
                        return Err("Output copy could not be verified; original kept.".into());
                    }
                    let destination = replacement_path(path, owner.recipe.container.ext());
                    match fault_tolerant_replace_impl(
                        &output, path, &destination, copied.size_bytes, Some(&live), false, true,
                        Some(&copied), None, true,
                    ) {
                        Ok(backup) => {
                            if let Err(err) = work.close() {
                                eprintln!("[copy_review] Failed removing temporary staging directory: {err}");
                            }
                            Ok(backup)
                        }
                        Err(err) => {
                            if output.exists() {
                                let retained_dir = work.keep();
                                Err(format!(
                                    "{err} (retained encoded copy in {})",
                                    retained_dir.display()
                                ))
                            } else {
                                if let Err(close_err) = work.close() {
                                    eprintln!("[copy_review] Failed removing temporary staging directory: {close_err}");
                                }
                                Err(err)
                            }
                        }
                    }
                }
            }
        })();
        match outcome {
            Ok(path) => results.push(CopyActionResult {
                path: choice.path.clone(), disposition: choice.disposition, error: None,
                backup_path: path.map(|p| p.to_string_lossy().into_owned()),
                replacement_path: matches!(choice.disposition, CopyDisposition::Replace)
                    .then(|| replacement_path(Path::new(&choice.path), owner.recipe.container.ext()).to_string_lossy().into_owned()),
            }),
            Err(error) => results.push(CopyActionResult {
                path: choice.path, disposition: choice.disposition, error: Some(error), backup_path: None, replacement_path: None,
            }),
        }
    }
    sched.emit_snapshot_changed();
    Ok(results)
}
