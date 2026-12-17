use crate::db::{Database, RescanJobReferenceUpdate};
use crate::models::{JobRecord, JobStatus, SourceFingerprint};
use crate::platform::common::SAMPLED_BLAKE3_MAX_FULL_BYTES;
use crate::platform::{
    capture_file_identity_with_sampled_blake3, capture_file_stat_identity,
    capture_full_blake3_for_path,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Default)]
pub struct QueueRescanIdentityReport {
    /// Complete fingerprints for discovered paths, keyed by normalized display path.
    pub fingerprints_by_path: HashMap<String, SourceFingerprint>,
    /// Paths already represented in this queue or safely claimed by an existing output.
    pub suppress_new_import_paths: HashSet<String>,
    /// Existing source rows at these paths had different bytes and were pruned so
    /// the caller can create one fresh Listed row for the current file.
    pub content_changed_paths: HashSet<String>,
    /// Old source path -> current path for groups safely rebound by content/native identity.
    pub relinked_paths: HashMap<String, String>,
    pub relinked_job_ids: HashSet<String>,
    /// Active or otherwise unprunable missing references that remain in the database.
    pub preserved_missing_job_ids: HashSet<String>,
    /// Non-active jobs whose source file no longer exists on disk (or was replaced by
    /// different bytes at the same path) and were pruned from the database.
    pub pruned_missing_job_ids: HashSet<String>,
    /// Discovered paths for which multiple old/new identities make automatic binding unsafe.
    pub ambiguous_paths: HashSet<String>,
    /// Existing jobs whose on-disk file matched by identity, but whose stored `probe` is missing
    /// or has a stale file size (e.g. after in-place replacement) and should be re-probed.
    pub stale_probe_job_ids: HashSet<String>,
    /// Paths (files or directories) that were skipped due to caller-reported unreadable folders,
    /// metadata failures, or unreadable hashes. Jobs under these paths are never pruned, treated
    /// as missing, relinked, or modified.
    pub skipped_paths: Vec<PathBuf>,
    pub updated_count: usize,
}

#[derive(Debug, Clone)]
pub struct RescanIdentityProgress {
    pub stage: &'static str,
    pub detail: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: usize,
    pub files_total: usize,
    pub hashed_files: usize,
    pub cached_files: usize,
}

/// Capture a fast sampled BLAKE3 fingerprint (size + up to three 2 MB windows: head/mid/tail)
/// gated by `(path, volume_id, file_id, size_bytes, mtime_ns)` in `file_content_hash_cache`.
/// When the stat tuple matches the cache, zero media bytes are read.
/// On cache miss, the file is opened once and stat-verified again after hashing so a concurrent
/// replacement cannot be mistaken for the bytes that were read.
pub fn capture_file_identity_with_hash_cache(
    db: &Database,
    path: &Path,
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<SourceFingerprint, String> {
    if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err("Canceled while fingerprinting files.".to_string());
    }
    let before = capture_file_stat_identity(path)?;
    let path_key = crate::catalog::normalize_display_path(path);
    if let Some((head_hash, sampled_blake3, full_blake3)) =
        db.content_hashes_for_identity(&path_key, &before)?
    {
        if let Some(on_progress) = progress {
            on_progress(before.size_bytes, before.size_bytes);
        }
        return Ok(SourceFingerprint {
            volume_id: before.volume_id,
            file_id: before.file_id,
            size_bytes: before.size_bytes,
            mtime_ns: before.mtime_ns,
            head_hash,
            link_count: before.link_count,
            sampled_blake3: Some(sampled_blake3),
            full_blake3,
        });
    }
    let fp = capture_file_identity_with_sampled_blake3(path, cancel_flag, progress)?;
    let after = capture_file_stat_identity(path)?;
    if before.volume_id != after.volume_id
        || before.file_id != after.file_id
        || before.size_bytes != after.size_bytes
        || before.mtime_ns != after.mtime_ns
        || fp.volume_id != after.volume_id
        || fp.file_id != after.file_id
        || fp.size_bytes != after.size_bytes
        || fp.mtime_ns != after.mtime_ns
    {
        return Err(format!(
            "{} changed while its content identity was being captured.",
            path.display()
        ));
    }
    db.cache_content_fingerprint(&path_key, &fp)?;
    Ok(fp)
}

/// Safely reconnect queue source/output references after a folder rescan and prune
/// non-active rows whose source files no longer exist on disk (or were replaced).
/// Active in-flight jobs are never deleted, and matched/relinked jobs preserve their history.
pub fn reconcile_queue_rescan_identities(
    db: &Database,
    queue_id: &str,
    scanned_roots: &[PathBuf],
    discovered_paths: &[PathBuf],
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<QueueRescanIdentityReport, String> {
    reconcile_queue_rescan_identities_with_status(
        db,
        queue_id,
        scanned_roots,
        discovered_paths,
        cancel_flag,
        progress,
        None,
    )
}

/// Variant of `reconcile_queue_rescan_identities` that also emits human-readable stage/detail updates.
pub fn reconcile_queue_rescan_identities_with_status(
    db: &Database,
    queue_id: &str,
    scanned_roots: &[PathBuf],
    discovered_paths: &[PathBuf],
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
    status: Option<&(dyn Fn(&RescanIdentityProgress) + Sync)>,
) -> Result<QueueRescanIdentityReport, String> {
    reconcile_queue_rescan_identities_with_skips(
        db,
        queue_id,
        scanned_roots,
        discovered_paths,
        cancel_flag,
        progress,
        status,
        &[],
    )
}

/// Variant of `reconcile_queue_rescan_identities_with_status` that preserves jobs under
/// caller-supplied skipped paths (e.g. unreadable directories) as well as any files that
/// fail metadata lookup or hashing during reconciliation.
#[allow(clippy::too_many_arguments)]
pub fn reconcile_queue_rescan_identities_with_skips(
    db: &Database,
    queue_id: &str,
    scanned_roots: &[PathBuf],
    discovered_paths: &[PathBuf],
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
    status: Option<&(dyn Fn(&RescanIdentityProgress) + Sync)>,
    skipped_paths: &[PathBuf],
) -> Result<QueueRescanIdentityReport, String> {
    reconcile_queue_rescan(db, queue_id, scanned_roots, discovered_paths, cancel_flag, progress, status, skipped_paths, false)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn reconcile_queue_rescan(
    db: &Database,
    queue_id: &str,
    scanned_roots: &[PathBuf],
    discovered_paths: &[PathBuf],
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
    status: Option<&(dyn Fn(&RescanIdentityProgress) + Sync)>,
    skipped_paths: &[PathBuf],
    defer_pruning: bool,
) -> Result<QueueRescanIdentityReport, String> {
    let jobs = db.list_jobs_for_queue(queue_id)?;
    let all_jobs = db.list_all_jobs()?;
    let mut report = QueueRescanIdentityReport::default();
    let mut skipped_keys: HashSet<String> = HashSet::new();
    for path in skipped_paths {
        record_skipped_path(&mut report, &mut skipped_keys, path);
    }

    // Index the stored source/output fingerprints once. The previous path loop
    // scanned every queue row for every discovered file (50k x 50k in a large
    // library), despite only needing references keyed by normalized path.
    let mut stored_fingerprints_by_path: HashMap<String, Vec<&SourceFingerprint>> =
        HashMap::with_capacity(jobs.len().saturating_mul(2));
    for job in &jobs {
        if let Some(fp) = job.source_fingerprint.as_ref() {
            stored_fingerprints_by_path
                .entry(crate::catalog::normalize_display_path(Path::new(&job.source_path)))
                .or_default()
                .push(fp);
        }
        if let Some(fp) = job.output_fingerprint.as_ref() {
            stored_fingerprints_by_path
                .entry(crate::catalog::normalize_display_path(Path::new(&job.destination_path)))
                .or_default()
                .push(fp);
        }
    }

    let unique_paths: HashSet<String> = discovered_paths
        .iter()
        .map(|p| crate::catalog::normalize_display_path(p))
        .collect();
    let mut total_bytes = 0u64;
    for path in discovered_paths {
        if path_is_under_skipped(path, &skipped_keys) {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(path) {
            total_bytes = total_bytes.saturating_add(meta.len());
        }
    }
    let files_total = unique_paths.len();
    let mut files_done = 0usize;
    let mut hashed_files = 0usize;
    let mut cached_files = 0usize;
    let mut processed = 0u64;
    for path in discovered_paths {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while fingerprinting rescan files.".to_string());
        }
        let path_key = crate::catalog::normalize_display_path(path);
        if path_is_under_skipped(path, &skipped_keys) {
            report.suppress_new_import_paths.insert(path_key);
            continue;
        }
        if report.fingerprints_by_path.contains_key(&path_key) {
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&path_key);
        let stat = match capture_file_stat_identity(path) {
            Ok(s) => s,
            Err(_) => {
                record_skipped_path(&mut report, &mut skipped_keys, path);
                report.suppress_new_import_paths.insert(path_key);
                continue;
            }
        };
        let before_size = stat.size_bytes;
        let matching_stored: Vec<&SourceFingerprint> = stored_fingerprints_by_path
            .get(&path_key)
            .into_iter()
            .flatten()
            .copied()
            .filter(|fp| {
                (fp.sampled_blake3.is_some() || fp.full_blake3.is_some())
                    && !stat.volume_id.is_empty()
                    && !stat.file_id.is_empty()
                    && fp.volume_id == stat.volume_id
                    && fp.file_id == stat.file_id
                    && fp.size_bytes == stat.size_bytes
                    && fp.mtime_ns == stat.mtime_ns
            })
            .collect();
        let unique_stored_tokens: HashSet<(String, &str)> = matching_stored
            .iter()
            .map(|fp| (identity_token(fp), fp.head_hash.as_str()))
            .collect();
        let (capture, was_hashed) = if unique_stored_tokens.len() == 1 {
            let mut reused = (*matching_stored[0]).clone();
            reused.link_count = stat.link_count;
            (Ok(reused), false)
        } else if let Ok(Some((head_hash, sampled_blake3, full_blake3))) =
            db.content_hashes_for_identity(&path_key, &stat)
        {
            let reused = SourceFingerprint {
                volume_id: stat.volume_id,
                file_id: stat.file_id,
                size_bytes: stat.size_bytes,
                mtime_ns: stat.mtime_ns,
                head_hash,
                link_count: stat.link_count,
                sampled_blake3: Some(sampled_blake3),
                full_blake3,
            };
            (Ok(reused), false)
        } else {
            if let Some(on_status) = status {
                let current_idx = files_done + 1;
                on_status(&RescanIdentityProgress {
                    stage: "Quick hashing",
                    detail: format!(
                        "Quick hashing {current_idx}/{files_total} files ({hashed_files} hashed, {cached_files} cached) · {file_name}"
                    ),
                    bytes_done: processed,
                    bytes_total: total_bytes,
                    files_done,
                    files_total,
                    hashed_files,
                    cached_files,
                });
            }
            let cb = |amount: u64, _file_size: u64| {
                let cur_bytes = processed.saturating_add(amount.min(before_size));
                if let Some(on_progress) = progress {
                    on_progress(cur_bytes, total_bytes);
                }
                if let Some(on_status) = status {
                    let current_idx = files_done + 1;
                    on_status(&RescanIdentityProgress {
                        stage: "Quick hashing",
                        detail: format!(
                            "Quick hashing {current_idx}/{files_total} files ({hashed_files} hashed, {cached_files} cached) · {file_name}"
                        ),
                        bytes_done: cur_bytes,
                        bytes_total: total_bytes,
                        files_done,
                        files_total,
                        hashed_files,
                        cached_files,
                    });
                }
            };
            (
                capture_file_identity_with_hash_cache(db, path, cancel_flag, Some(&cb)),
                true,
            )
        };
        match capture {
            Ok(fp) => {
                processed = processed.saturating_add(before_size);
                files_done += 1;
                if was_hashed {
                    hashed_files += 1;
                } else {
                    cached_files += 1;
                }
                if let Some(on_progress) = progress {
                    on_progress(processed, total_bytes);
                }
                if let Some(on_status) = status {
                    on_status(&RescanIdentityProgress {
                        stage: if was_hashed {
                            "Quick hashing"
                        } else {
                            "Checking file metadata"
                        },
                        detail: if was_hashed {
                            format!(
                                "Quick hashing {files_done}/{files_total} files ({cached_files} unchanged, {hashed_files} hashed) · {file_name}"
                            )
                        } else {
                            format!(
                                "{files_done}/{files_total} files ({cached_files} unchanged, {hashed_files} hashed) · {file_name}"
                            )
                        },
                        bytes_done: processed,
                        bytes_total: total_bytes,
                        files_done,
                        files_total,
                        hashed_files,
                        cached_files,
                    });
                }
                report.fingerprints_by_path.insert(path_key.clone(), fp);
            }
            Err(error) if error.starts_with("Canceled") => return Err(error),
            Err(_) => {
                record_skipped_path(&mut report, &mut skipped_keys, path);
                report.suppress_new_import_paths.insert(path_key);
                continue;
            }
        }
    }
    let collision_failed = resolve_sampled_hash_collisions(
        db,
        &jobs,
        &mut report.fingerprints_by_path,
        cancel_flag,
        status,
        files_done,
        files_total,
        hashed_files,
        cached_files,
        processed,
        total_bytes,
    )?;
    for path in collision_failed {
        report.fingerprints_by_path.remove(&path);
        record_skipped_path(&mut report, &mut skipped_keys, Path::new(&path));
        report.suppress_new_import_paths.insert(path);
    }

    if let Some(on_progress) = progress {
        on_progress(total_bytes, total_bytes);
    }

    let queue = db.get_queue(queue_id)?;
    let mut reserved_dests: HashSet<String> = all_jobs
        .iter()
        .map(|j| j.destination_path.to_ascii_lowercase())
        .collect();

    let active_paths: HashSet<String> = all_jobs
        .iter()
        .filter(|j| is_active(&j.status))
        .flat_map(|j| [j.source_path.as_str(), j.destination_path.as_str()])
        .map(|p| crate::catalog::normalize_display_path(Path::new(p)))
        .collect();

    let mut by_source_path: HashMap<String, Vec<&JobRecord>> = HashMap::new();
    for job in &jobs {
        by_source_path
            .entry(crate::catalog::normalize_display_path(Path::new(
                &job.source_path,
            )))
            .or_default()
            .push(job);
    }

    let mut prunable_ids: HashSet<String> = HashSet::new();
    // Displaced source groups: (old_path_key, source_group, was_same_path_mismatch)
    let mut displaced_groups: Vec<(String, SourceGroup<'_>, bool)> = Vec::new();
    let mut unmatched_same_path_legacy_paths: HashSet<String> = HashSet::new();

    // Pass A: handle identities at paths that are still present. Unchanged files are a no-op
    // (no DB rewrite and updated_count stays 0). Non-matching same-path groups enter displaced
    // move/swap matching before deciding whether to prune and mark content_changed.
    for (path_key, group) in &by_source_path {
        if path_is_under_skipped(Path::new(path_key), &skipped_keys) {
            report.suppress_new_import_paths.insert(path_key.clone());
            continue;
        }
        let Some(current) = report.fingerprints_by_path.get(path_key) else {
            continue;
        };
        let non_skipped_group: Vec<&JobRecord> = group
            .iter()
            .copied()
            .filter(|job| !job_is_under_skipped(job, &skipped_keys))
            .collect();
        let has_skipped_job = non_skipped_group.len() < group.len();
        if has_skipped_job {
            report.suppress_new_import_paths.insert(path_key.clone());
        }
        if non_skipped_group.is_empty() {
            continue;
        }
        if non_skipped_group.iter().any(|job| is_active(&job.status)) {
            report.suppress_new_import_paths.insert(path_key.clone());
            continue;
        }
        let source_groups = group_jobs_by_source_identity(&non_skipped_group);
        let mut any_match = false;
        let mut matched_job_ids: HashSet<String> = HashSet::new();
        for source_group in source_groups {
            if identity_matches_expected(&source_group.fingerprint, current) {
                any_match = true;
                let mut updates: Vec<RescanJobReferenceUpdate> = Vec::new();
                let mut output_refresh_updates: Vec<(SourceFingerprint, RescanJobReferenceUpdate)> =
                    Vec::new();
                for job in &source_group.jobs {
                    matched_job_ids.insert(job.id.clone());
                    if job_needs_reprobe(job, current) {
                        report.stale_probe_job_ids.insert(job.id.clone());
                    }
                    let replaces_same_path = job.destination_path == job.source_path;
                    let update_output = replaces_same_path
                        && (job.status == JobStatus::Completed || job.output_fingerprint.is_some());
                    let source_changed = job.source_fingerprint.as_ref() != Some(current);
                    let output_changed =
                        update_output && job.output_fingerprint.as_ref() != Some(current);
                    if source_changed || output_changed {
                        updates.push(RescanJobReferenceUpdate {
                            job_id: job.id.clone(),
                            old_source_path: job.source_path.clone(),
                            expected_source_fingerprint: job.source_fingerprint.clone(),
                            new_source_path: Some(job.source_path.clone()),
                            new_source_rel_path: Some(job.source_rel_path.clone()),
                            new_source_root: job.source_root.clone(),
                            new_source_fingerprint: Some(current.clone()),
                            old_destination_path: job.destination_path.clone(),
                            expected_output_fingerprint: job.output_fingerprint.clone(),
                            new_destination_path: update_output
                                .then(|| job.destination_path.clone()),
                            new_output_fingerprint: update_output.then(|| current.clone()),
                        });
                    }
                    if !replaces_same_path
                        && (job.status == JobStatus::Completed || job.output_fingerprint.is_some())
                        && !job.destination_path.is_empty()
                    {
                        let dest_key = crate::catalog::normalize_display_path(Path::new(
                            &job.destination_path,
                        ));
                        if let (Some(expected_out), Some(current_out)) = (
                            job.output_fingerprint.as_ref(),
                            report.fingerprints_by_path.get(&dest_key),
                        ) {
                            if expected_out != current_out
                                && identity_matches_expected(expected_out, current_out)
                            {
                                output_refresh_updates.push((
                                    current_out.clone(),
                                    RescanJobReferenceUpdate {
                                        job_id: job.id.clone(),
                                        old_source_path: job.source_path.clone(),
                                        expected_source_fingerprint: if source_changed {
                                            Some(current.clone())
                                        } else {
                                            job.source_fingerprint.clone()
                                        },
                                        new_source_path: None,
                                        new_source_rel_path: None,
                                        new_source_root: None,
                                        new_source_fingerprint: None,
                                        old_destination_path: job.destination_path.clone(),
                                        expected_output_fingerprint: Some(expected_out.clone()),
                                        new_destination_path: Some(job.destination_path.clone()),
                                        new_output_fingerprint: Some(current_out.clone()),
                                    },
                                ));
                            }
                        }
                    }
                }
                if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    return Err("Canceled while reconciling rescan identities.".to_string());
                }
                let source_committed = if !updates.is_empty() {
                    if db.relink_rescan_reference_group(&updates, current)? {
                        for update in updates {
                            report.relinked_job_ids.insert(update.job_id);
                            report.updated_count += 1;
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    true
                };
                if source_committed {
                    for (current_out, out_update) in output_refresh_updates {
                        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                            return Err("Canceled while reconciling rescan identities.".to_string());
                        }
                        let job_id = out_update.job_id.clone();
                        if db.relink_rescan_reference_group(&[out_update], &current_out)? {
                            report.relinked_job_ids.insert(job_id);
                            report.updated_count += 1;
                        }
                    }
                }
            } else {
                displaced_groups.push((path_key.clone(), source_group, true));
            }
        }
        // Backfill legacy rows imported before fingerprinting existed when their recorded size
        // matches the on-disk file, preventing duplicate Listed rows on every rescan.
        if !any_match {
            let legacy_same_size: Vec<&&JobRecord> = non_skipped_group
                .iter()
                .filter(|job| {
                    job.source_fingerprint.is_none() && job.input_bytes == current.size_bytes
                })
                .collect();
            if !legacy_same_size.is_empty() {
                any_match = true;
                for job in &legacy_same_size {
                    matched_job_ids.insert(job.id.clone());
                    if job_needs_reprobe(job, current) {
                        report.stale_probe_job_ids.insert(job.id.clone());
                    }
                }
                let updates: Vec<RescanJobReferenceUpdate> = legacy_same_size
                    .iter()
                    .map(|job| {
                        let replaces_same_path = job.destination_path == job.source_path;
                        let update_output = replaces_same_path
                            && (job.status == JobStatus::Completed
                                || job.output_fingerprint.is_some());
                        RescanJobReferenceUpdate {
                            job_id: job.id.clone(),
                            old_source_path: job.source_path.clone(),
                            expected_source_fingerprint: None,
                            new_source_path: Some(job.source_path.clone()),
                            new_source_rel_path: Some(job.source_rel_path.clone()),
                            new_source_root: job.source_root.clone(),
                            new_source_fingerprint: Some(current.clone()),
                            old_destination_path: job.destination_path.clone(),
                            expected_output_fingerprint: job.output_fingerprint.clone(),
                            new_destination_path: update_output
                                .then(|| job.destination_path.clone()),
                            new_output_fingerprint: update_output.then(|| current.clone()),
                        }
                    })
                    .collect();
                if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    return Err("Canceled while reconciling rescan identities.".to_string());
                }
                if db.relink_rescan_reference_group(&updates, current)? {
                    for update in updates {
                        report.relinked_job_ids.insert(update.job_id);
                        report.updated_count += 1;
                    }
                }
            }
        }
        if any_match {
            report.suppress_new_import_paths.insert(path_key.clone());
            // Prune any remaining legacy (fingerprintless) non-active rows at this matched path.
            for job in &non_skipped_group {
                if job.source_fingerprint.is_none()
                    && !matched_job_ids.contains(&job.id)
                    && !is_active(&job.status)
                {
                    prunable_ids.insert(job.id.clone());
                }
            }
        } else {
            // Any legacy (fingerprintless) non-active rows at a content-changed path cannot
            // participate in move matching and should be pruned.
            let mut had_legacy = false;
            for job in &non_skipped_group {
                if job.source_fingerprint.is_none() && !is_active(&job.status) {
                    prunable_ids.insert(job.id.clone());
                    had_legacy = true;
                }
            }
            if had_legacy && !has_skipped_job {
                unmatched_same_path_legacy_paths.insert(path_key.clone());
            }
        }
    }

    let missing_source_paths: HashSet<String> = by_source_path
        .keys()
        .filter(|path_key| {
            !unique_paths.contains(*path_key)
                && !path_is_under_skipped(Path::new(path_key), &skipped_keys)
                && path_is_within_roots(Path::new(path_key), scanned_roots)
                && is_not_found(Path::new(path_key))
                && by_source_path[*path_key].iter().all(|job| {
                    job.source_fingerprint.as_ref().is_none_or(|fp| {
                        crate::catalog::missing_on_volume(
                            &crate::catalog::to_long_fs_path(Path::new(path_key)), &fp.volume_id,
                        )
                    })
                })
        })
        .cloned()
        .collect();

    // Suppress already-known encoded variant outputs and staged files belonging to jobs whose
    // sources still exist (or are outside the scanned roots). Outputs of missing sources are
    // only suppressed after we know whether those rows were relinked or pruned.
    let suppress_job_outputs = |job: &JobRecord, report: &mut QueueRescanIdentityReport| {
        if (job.status == JobStatus::Completed || job.output_fingerprint.is_some())
            && !job.destination_path.is_empty()
        {
            let dest_key = crate::catalog::normalize_display_path(Path::new(&job.destination_path));
            if !by_source_path.contains_key(&dest_key) {
                if let Some(current_dest) = report.fingerprints_by_path.get(&dest_key) {
                    let matches_output = job
                        .output_fingerprint
                        .as_ref()
                        .map(|fp| identity_matches_expected(fp, current_dest))
                        .unwrap_or(true);
                    if matches_output {
                        report.suppress_new_import_paths.insert(dest_key);
                    }
                }
            }
        }
        if let Some(ref staged) = job.staged_path {
            if !staged.is_empty() {
                let staged_key = crate::catalog::normalize_display_path(Path::new(staged));
                if !by_source_path.contains_key(&staged_key)
                    && report.fingerprints_by_path.contains_key(&staged_key)
                {
                    report.suppress_new_import_paths.insert(staged_key);
                }
            }
        }
    };

    for job in &jobs {
        if prunable_ids.contains(&job.id) {
            continue;
        }
        let src_key = crate::catalog::normalize_display_path(Path::new(&job.source_path));
        if !missing_source_paths.contains(&src_key) {
            suppress_job_outputs(job, &mut report);
        }
    }

    // Add missing source groups into displaced_groups alongside non-matching same-path groups
    // so renames, moves, and swaps (A <-> B) are all resolved uniformly.
    for (path_key, group) in &by_source_path {
        if !missing_source_paths.contains(path_key) {
            continue;
        }
        let non_skipped_group: Vec<&JobRecord> = group
            .iter()
            .copied()
            .filter(|job| !job_is_under_skipped(job, &skipped_keys))
            .collect();
        for source_group in group_jobs_by_source_identity(&non_skipped_group) {
            displaced_groups.push((path_key.clone(), source_group, false));
        }
    }
    let mut claimed_paths: HashSet<String> = report.suppress_new_import_paths.clone();
    let mut resolved_displaced: Vec<bool> = vec![false; displaced_groups.len()];

    // Helper closure to build and commit a relink update for a displaced source group.
    let mut relink_displaced_group = |old_path: &str,
                                      source_group: &SourceGroup<'_>,
                                      new_path: String,
                                      claimed_paths: &mut HashSet<String>,
                                      report: &mut QueueRescanIdentityReport|
     -> Result<(), String> {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while reconciling rescan identities.".to_string());
        }
        let current = report
            .fingerprints_by_path
            .get(&new_path)
            .expect("candidate fingerprint exists")
            .clone();
        let root = scanned_roots
            .iter()
            .filter(|root| Path::new(&new_path).starts_with(root))
            .max_by_key(|root| root.components().count());
        let new_rel = root
            .and_then(|root| Path::new(&new_path).strip_prefix(root).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| {
                Path::new(&new_path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| new_path.clone())
            });
        let updates: Vec<RescanJobReferenceUpdate> = source_group
            .jobs
            .iter()
            .map(|job| {
                let replaces_same_path = job.destination_path == job.source_path;
                let update_output = replaces_same_path
                    && (job.status == JobStatus::Completed || job.output_fingerprint.is_some());
                let new_destination_path = if replaces_same_path {
                    Some(new_path.clone())
                } else if job.status.is_pending_editable() {
                    if let Some(ref q) = queue {
                        reserved_dests.remove(&job.destination_path.to_ascii_lowercase());
                        let dest_root = q
                            .destination_root
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                            .unwrap_or_else(|| {
                                Path::new(&new_path)
                                    .parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or_else(|| Path::new("."))
                                    .to_path_buf()
                            });
                        crate::planner::resolve_destination_path_with_config(
                            Path::new(&new_path),
                            Path::new(&new_rel),
                            &dest_root,
                            &job.recipe,
                            &q.output_config,
                            &mut reserved_dests,
                        )
                        .ok()
                        .map(|p| p.to_string_lossy().to_string())
                    } else {
                        None
                    }
                } else {
                    None
                };
                RescanJobReferenceUpdate {
                    job_id: job.id.clone(),
                    old_source_path: job.source_path.clone(),
                    expected_source_fingerprint: job.source_fingerprint.clone(),
                    new_source_path: Some(new_path.clone()),
                    new_source_rel_path: Some(new_rel.clone()),
                    new_source_root: root.map(|path| crate::catalog::normalize_display_path(path)),
                    new_source_fingerprint: Some(current.clone()),
                    old_destination_path: job.destination_path.clone(),
                    expected_output_fingerprint: job.output_fingerprint.clone(),
                    new_destination_path,
                    new_output_fingerprint: update_output.then(|| current.clone()),
                }
            })
            .collect();
        if db.relink_rescan_reference_group(&updates, &current)? {
            for update in updates {
                report.relinked_job_ids.insert(update.job_id);
                report.suppress_new_import_paths.insert(new_path.clone());
                claimed_paths.insert(new_path.clone());
                report
                    .relinked_paths
                    .insert(old_path.to_string(), new_path.clone());
                report.updated_count += 1;
            }
        } else {
            for job in &source_group.jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            report.suppress_new_import_paths.insert(new_path.clone());
            claimed_paths.insert(new_path);
        }
        Ok(())
    };

    // First preserve any active in-flight displaced groups (never relink or prune active jobs).
    for (idx, (_old_path, source_group, _was_same_path)) in displaced_groups.iter().enumerate() {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while reconciling rescan identities.".to_string());
        }
        if source_group.jobs.iter().any(|job| is_active(&job.status)) {
            resolved_displaced[idx] = true;
            for job in &source_group.jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            let active_matches: Vec<String> = report
                .fingerprints_by_path
                .iter()
                .filter(|(path, fp)| {
                    !claimed_paths.contains(*path)
                        && content_hash_matches(&source_group.fingerprint, fp)
                })
                .map(|(path, _)| path.clone())
                .collect();
            if active_matches.len() == 1 {
                report
                    .suppress_new_import_paths
                    .insert(active_matches[0].clone());
                claimed_paths.insert(active_matches[0].clone());
            } else if active_matches.len() > 1 {
                report.ambiguous_paths.extend(active_matches);
            }
        }
    }

    // Ensure legacy full_blake3 hashes are computed before move matching.
    for (idx, (_old_path, source_group, _was_same_path)) in displaced_groups.iter().enumerate() {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while reconciling rescan identities.".to_string());
        }
        if resolved_displaced[idx] {
            continue;
        }
        let legacy_failed = ensure_legacy_full_blake3_for_size(
            db,
            &mut report.fingerprints_by_path,
            &claimed_paths,
            &source_group.fingerprint,
            cancel_flag,
            status,
            files_done,
            files_total,
            hashed_files,
            cached_files,
            processed,
            total_bytes,
        )?;
        for path in legacy_failed {
            report.fingerprints_by_path.remove(&path);
            record_skipped_path(&mut report, &mut skipped_keys, Path::new(&path));
            report.suppress_new_import_paths.insert(path);
        }
    }

    // Pass B1: match displaced groups by native OS (volume_id, file_id) + matching content
    // against unclaimed, non-active paths first. This cleanly resolves same-volume renames even
    // when duplicate copies exist on disk, as well as A <-> B file swaps.
    let mut displaced_native_counts: HashMap<(&str, &str), usize> = HashMap::new();
    for (idx, (_old_path, source_group, _was_same_path)) in displaced_groups.iter().enumerate() {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while reconciling rescan identities.".to_string());
        }
        if resolved_displaced[idx] {
            continue;
        }
        if !source_group.fingerprint.volume_id.is_empty()
            && !source_group.fingerprint.file_id.is_empty()
        {
            *displaced_native_counts
                .entry((
                    source_group.fingerprint.volume_id.as_str(),
                    source_group.fingerprint.file_id.as_str(),
                ))
                .or_insert(0) += 1;
        }
    }
    for (idx, (old_path, source_group, _was_same_path)) in displaced_groups.iter().enumerate() {
        if resolved_displaced[idx] {
            continue;
        }
        if source_group.fingerprint.volume_id.is_empty()
            || source_group.fingerprint.file_id.is_empty()
        {
            continue;
        }
        let native_key = (
            source_group.fingerprint.volume_id.as_str(),
            source_group.fingerprint.file_id.as_str(),
        );
        if displaced_native_counts
            .get(&native_key)
            .copied()
            .unwrap_or(0)
            != 1
        {
            continue;
        }
        let native_matches: Vec<String> = report
            .fingerprints_by_path
            .iter()
            .filter(|(path, fp)| {
                !claimed_paths.contains(*path)
                    && !active_paths.contains(*path)
                    && native_id_matches(&source_group.fingerprint, fp)
                    && content_hash_matches(&source_group.fingerprint, fp)
            })
            .map(|(path, _)| path.clone())
            .collect();
        if native_matches.len() == 1 {
            relink_displaced_group(
                old_path,
                source_group,
                native_matches[0].clone(),
                &mut claimed_paths,
                &mut report,
            )?;
            resolved_displaced[idx] = true;
        }
    }

    // Pass B2: fall back to cross-volume content-hash matching using only remaining unmatched
    // displaced groups and unclaimed, non-active candidate paths.
    let mut b2_candidates: Vec<(usize, String)> = Vec::new();
    for (idx, (_old_path, source_group, _was_same_path)) in displaced_groups.iter().enumerate() {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while reconciling rescan identities.".to_string());
        }
        if resolved_displaced[idx] {
            continue;
        }
        let unmatched_old_count = displaced_groups
            .iter()
            .enumerate()
            .filter(|(other_idx, (_, other_group, _))| {
                !resolved_displaced[*other_idx]
                    && content_hash_matches(&source_group.fingerprint, &other_group.fingerprint)
            })
            .count();
        let unclaimed_matches: Vec<String> = report
            .fingerprints_by_path
            .iter()
            .filter(|(path, fp)| {
                !claimed_paths.contains(*path)
                    && !active_paths.contains(*path)
                    && content_hash_matches(&source_group.fingerprint, fp)
            })
            .map(|(path, _)| path.clone())
            .collect();
        if unmatched_old_count == 1 && unclaimed_matches.len() == 1 {
            b2_candidates.push((idx, unclaimed_matches[0].clone()));
        }
    }
    for (idx, new_path) in b2_candidates {
        if resolved_displaced[idx]
            || claimed_paths.contains(&new_path)
            || active_paths.contains(&new_path)
        {
            continue;
        }
        let (old_path, source_group, _) = &displaced_groups[idx];
        let mut explicit_location = false;
        for job in &source_group.jobs {
            if job.output_mode == crate::models::OutputMode::ReplaceOriginal
                || job.destination_path == job.source_path
                || job_has_staged_work(job)
                || db.get_latest_publish_intent_for_job(&job.id)?.is_some_and(|intent| {
                    matches!(intent.state.as_str(), "pending" | "failed" | "needs_attention" | "awaiting_confirmation")
                })
            {
                explicit_location = true;
                break;
            }
        }
        if explicit_location {
            // Equal bytes do not authorize moving a replacement or its staged
            // output to a different pathname. Leave the old reference for review.
            report.preserved_missing_job_ids.extend(source_group.jobs.iter().map(|job| job.id.clone()));
            resolved_displaced[idx] = true;
            continue;
        }
        relink_displaced_group(
            old_path,
            source_group,
            new_path,
            &mut claimed_paths,
            &mut report,
        )?;
        resolved_displaced[idx] = true;
    }

    // Pass B3: prune still-unmatched displaced groups (preserving completed jobs whose output
    // still exists on disk) and mark unclaimed same-path mismatches as content_changed.
    for (idx, (old_path, source_group, was_same_path)) in displaced_groups.iter().enumerate() {
        if resolved_displaced[idx] {
            continue;
        }
        for job in &source_group.jobs {
            if job_has_existing_output(job, &skipped_keys) {
                report.preserved_missing_job_ids.insert(job.id.clone());
            } else {
                prunable_ids.insert(job.id.clone());
            }
        }
        if *was_same_path && !claimed_paths.contains(old_path) {
            report.content_changed_paths.insert(old_path.clone());
        }
    }
    for path_key in unmatched_same_path_legacy_paths {
        if !claimed_paths.contains(&path_key) {
            report.content_changed_paths.insert(path_key);
        }
    }

    // Account for any remaining missing source rows (e.g., legacy rows without a stored
    // fingerprint): preserve active in-flight jobs and completed jobs with existing outputs,
    // and prune other non-active missing rows.
    for old_path in &missing_source_paths {
        if path_is_under_skipped(Path::new(old_path), &skipped_keys) {
            continue;
        }
        if let Some(group) = by_source_path.get(old_path) {
            for job in group {
                if job_is_under_skipped(job, &skipped_keys)
                    || report.relinked_job_ids.contains(&job.id)
                    || report.preserved_missing_job_ids.contains(&job.id)
                {
                    continue;
                }
                if is_active(&job.status) || job_has_existing_output(job, &skipped_keys) {
                    report.preserved_missing_job_ids.insert(job.id.clone());
                } else {
                    prunable_ids.insert(job.id.clone());
                }
            }
        }
    }

    // Suppress outputs/staged files for missing-source jobs that survived via relink or active status.
    for job in &jobs {
        if prunable_ids.contains(&job.id) {
            continue;
        }
        let src_key = crate::catalog::normalize_display_path(Path::new(&job.source_path));
        if missing_source_paths.contains(&src_key) {
            suppress_job_outputs(job, &mut report);
            if !job.destination_path.is_empty() {
                let dest_key =
                    crate::catalog::normalize_display_path(Path::new(&job.destination_path));
                if report.suppress_new_import_paths.contains(&dest_key) {
                    claimed_paths.insert(dest_key);
                }
            }
        }
    }

    // Completed outputs may be moved independently from their source. Relink only when the
    // surviving job's output identity has a unique missing prior path and unique unclaimed
    // candidate. Skip ReplaceOriginal jobs already relinked in Pass B.
    let mut missing_outputs: HashMap<(String, String), Vec<&JobRecord>> = HashMap::new();
    for job in &jobs {
        if prunable_ids.contains(&job.id) || job_is_under_skipped(job, &skipped_keys) {
            continue;
        }
        if job.source_path == job.destination_path && report.relinked_job_ids.contains(&job.id) {
            continue;
        }
        if job.status == JobStatus::Completed
            && !job.destination_path.is_empty()
            && !Path::new(&job.destination_path).exists()
            && job.output_fingerprint.is_some()
        {
            let token = job
                .output_fingerprint
                .as_ref()
                .map(identity_token)
                .unwrap_or_default();
            missing_outputs
                .entry((
                    crate::catalog::normalize_display_path(Path::new(&job.destination_path)),
                    token,
                ))
                .or_default()
                .push(job);
        }
    }
    for ((old_path, _token), output_jobs) in missing_outputs {
        if path_is_under_skipped(Path::new(&old_path), &skipped_keys)
            || !path_is_within_roots(Path::new(&old_path), scanned_roots)
            || !is_not_found(Path::new(&old_path))
        {
            continue;
        }
        let Some(expected) = output_jobs
            .first()
            .and_then(|job| job.output_fingerprint.as_ref())
        else {
            continue;
        };
        if output_jobs.iter().any(|job| is_active(&job.status)) {
            for job in output_jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            continue;
        }
        let legacy_failed = ensure_legacy_full_blake3_for_size(
            db,
            &mut report.fingerprints_by_path,
            &claimed_paths,
            expected,
            cancel_flag,
            status,
            files_done,
            files_total,
            hashed_files,
            cached_files,
            processed,
            total_bytes,
        )?;
        for path in legacy_failed {
            report.fingerprints_by_path.remove(&path);
            record_skipped_path(&mut report, &mut skipped_keys, Path::new(&path));
            report.suppress_new_import_paths.insert(path);
        }
        let native_candidates: Vec<String> = report
            .fingerprints_by_path
            .iter()
            .filter(|(path, fp)| {
                !claimed_paths.contains(*path)
                    && !active_paths.contains(*path)
                    && native_id_matches(expected, fp)
                    && content_hash_matches(expected, fp)
            })
            .map(|(path, _)| path.clone())
            .collect();
        let new_path_opt = if native_candidates.len() == 1 {
            Some(native_candidates[0].clone())
        } else if output_jobs.iter().any(|job| job.source_path == job.destination_path) {
            // A verified file move may update history. Equal bytes cannot
            // assign another copy to an in-place replacement reference.
            None
        } else {
            let old_count = all_reference_path_count(&jobs, expected);
            let candidates: Vec<String> = report
                .fingerprints_by_path
                .iter()
                .filter(|(path, fp)| {
                    !claimed_paths.contains(*path)
                        && !active_paths.contains(*path)
                        && content_hash_matches(expected, fp)
                })
                .map(|(path, _)| path.clone())
                .collect();
            if old_count == 1 && candidates.len() == 1 {
                Some(candidates[0].clone())
            } else {
                None
            }
        };
        let Some(new_path) = new_path_opt else {
            for job in &output_jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            continue;
        };
        let current = report
            .fingerprints_by_path
            .get(&new_path)
            .expect("candidate fingerprint exists");
        let latest_jobs: Vec<JobRecord> = output_jobs
            .iter()
            .filter_map(|job| db.get_job(&job.id).ok().flatten())
            .filter(|job| job.status == JobStatus::Completed)
            .collect();
        let updates: Vec<RescanJobReferenceUpdate> = latest_jobs
            .iter()
            .map(|job| {
                let replaces_same_path = job.source_path == job.destination_path;
                let new_source_rel_path = replaces_same_path.then(|| {
                    Path::new(&job.source_rel_path)
                        .parent()
                        .filter(|parent| !parent.as_os_str().is_empty())
                        .map(|parent| {
                            parent
                                .join(Path::new(&new_path).file_name().unwrap_or_default())
                                .to_string_lossy()
                                .replace('\\', "/")
                        })
                        .unwrap_or_else(|| {
                            Path::new(&new_path)
                                .file_name()
                                .map(|name| name.to_string_lossy().to_string())
                                .unwrap_or_else(|| new_path.clone())
                        })
                });
                RescanJobReferenceUpdate {
                    job_id: job.id.clone(),
                    old_source_path: job.source_path.clone(),
                    expected_source_fingerprint: job.source_fingerprint.clone(),
                    new_source_path: replaces_same_path.then(|| new_path.clone()),
                    new_source_rel_path,
                    new_source_root: None,
                    new_source_fingerprint: replaces_same_path.then(|| current.clone()),
                    old_destination_path: job.destination_path.clone(),
                    expected_output_fingerprint: job.output_fingerprint.clone(),
                    new_destination_path: Some(new_path.clone()),
                    new_output_fingerprint: Some(current.clone()),
                }
            })
            .collect();
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while reconciling rescan identities.".to_string());
        }
        if db.relink_rescan_reference_group(&updates, current)? {
            for update in updates {
                report.relinked_job_ids.insert(update.job_id);
                report.suppress_new_import_paths.insert(new_path.clone());
                claimed_paths.insert(new_path.clone());
                report
                    .relinked_paths
                    .insert(old_path.clone(), new_path.clone());
                report.updated_count += 1;
            }
        } else {
            for job in &output_jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            report.suppress_new_import_paths.insert(new_path.clone());
            claimed_paths.insert(new_path);
        }
    }

    // Re-verify live status before deleting so a job claimed in-flight by the scheduler is
    // never pruned out from under an active worker.
    let mut ids_to_delete: Vec<String> = Vec::new();
    for jid in prunable_ids {
        match db.get_job(&jid)? {
            Some(current_job) if is_active(&current_job.status) || job_has_staged_work(&current_job) => {
                report.preserved_missing_job_ids.insert(jid);
            }
            Some(_) => {
                ids_to_delete.push(jid);
            }
            None => {}
        }
    }
    if !ids_to_delete.is_empty() {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while reconciling rescan identities.".to_string());
        }
        if defer_pruning {
            report.pruned_missing_job_ids.extend(ids_to_delete);
        } else {
            let proposed: HashSet<_> = ids_to_delete.into_iter().collect();
            let never_cancel = AtomicBool::new(false);
            let removed = db.commit_rescan_rows(&jobs, &proposed, &[], cancel_flag.unwrap_or(&never_cancel))?;
            report.preserved_missing_job_ids.extend(proposed.difference(&removed).cloned());
            report.pruned_missing_job_ids.extend(removed);
        }
    }

    report
        .suppress_new_import_paths
        .extend(report.ambiguous_paths.iter().cloned());
    Ok(report)
}

#[derive(Debug)]
struct SourceGroup<'a> {
    fingerprint: SourceFingerprint,
    jobs: Vec<&'a JobRecord>,
}

fn group_jobs_by_source_identity<'a>(jobs: &[&'a JobRecord]) -> Vec<SourceGroup<'a>> {
    let mut groups: HashMap<String, SourceGroup<'a>> = HashMap::new();
    for job in jobs {
        let Some(fp) = job.source_fingerprint.as_ref() else {
            continue;
        };
        let key = identity_token(fp);
        groups
            .entry(key)
            .and_modify(|group| group.jobs.push(job))
            .or_insert_with(|| SourceGroup {
                fingerprint: fp.clone(),
                jobs: vec![job],
            });
    }
    groups.into_values().collect()
}

#[allow(clippy::too_many_arguments)]
fn ensure_full_blake3_for_path(
    db: &Database,
    path_key: &str,
    fp: &mut SourceFingerprint,
    cancel_flag: Option<&AtomicBool>,
    status: Option<&(dyn Fn(&RescanIdentityProgress) + Sync)>,
    stage: &'static str,
    detail_prefix: &str,
    files_done: usize,
    files_total: usize,
    hashed_files: usize,
    cached_files: usize,
    bytes_done: u64,
    bytes_total: u64,
) -> Result<bool, String> {
    if fp.full_blake3.is_some() {
        return Ok(true);
    }
    if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err("Canceled while verifying duplicate files.".to_string());
    }
    let path = Path::new(path_key);
    let before = match capture_file_stat_identity(path) {
        Ok(s) => s,
        Err(_) => return Ok(false),
    };
    if before.volume_id != fp.volume_id
        || before.file_id != fp.file_id
        || before.size_bytes != fp.size_bytes
        || before.mtime_ns != fp.mtime_ns
    {
        return Ok(false);
    }
    if let Ok(Some((head, sample, Some(cached_full)))) =
        db.content_hashes_for_identity(path_key, &before)
    {
        if fp.head_hash == head && fp.sampled_blake3.as_deref() == Some(sample.as_str()) {
            fp.full_blake3 = Some(cached_full);
            return Ok(true);
        }
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path_key);
    if let Some(on_status) = status {
        on_status(&RescanIdentityProgress {
            stage,
            detail: format!("{detail_prefix} · {file_name}"),
            bytes_done,
            bytes_total,
            files_done,
            files_total,
            hashed_files,
            cached_files,
        });
    }
    let full_hash = match capture_full_blake3_for_path(path, cancel_flag, None) {
        Ok(h) => h,
        Err(err) if err.starts_with("Canceled") => return Err(err),
        Err(_) => return Ok(false),
    };
    let after = match capture_file_stat_identity(path) {
        Ok(s) => s,
        Err(_) => return Ok(false),
    };
    if before.volume_id != after.volume_id
        || before.file_id != after.file_id
        || before.size_bytes != after.size_bytes
        || before.mtime_ns != after.mtime_ns
    {
        return Ok(false);
    }
    fp.full_blake3 = Some(full_hash);
    let _ = db.cache_content_fingerprint(path_key, fp);
    Ok(true)
}

/// When two or more distinct physical files (>6 MB) share the same `sampled_blake3`—or when a
/// discovered file matches a stored job that already carries a `full_blake3`—lazily confirm
/// identity with a cached full BLAKE3 hash so rare sampled collisions are never conflated.
/// Hardlinks (identical `(volume_id, file_id)`) and files <=6 MB (already 100% hashed by
/// `sampled_blake3`) skip the extra full read.
#[allow(clippy::too_many_arguments)]
fn resolve_sampled_hash_collisions(
    db: &Database,
    jobs: &[JobRecord],
    fingerprints_by_path: &mut HashMap<String, SourceFingerprint>,
    cancel_flag: Option<&AtomicBool>,
    status: Option<&(dyn Fn(&RescanIdentityProgress) + Sync)>,
    files_done: usize,
    files_total: usize,
    hashed_files: usize,
    cached_files: usize,
    bytes_done: u64,
    bytes_total: u64,
) -> Result<Vec<String>, String> {
    struct CollisionBucket {
        discovered_paths: Vec<String>,
        physical_ids: HashSet<(String, String)>,
        has_stored_full_hash: bool,
    }
    let mut buckets: HashMap<String, CollisionBucket> = HashMap::new();
    for (path, fp) in fingerprints_by_path.iter() {
        if fp.size_bytes <= SAMPLED_BLAKE3_MAX_FULL_BYTES {
            continue;
        }
        let Some(sampled) = fp.sampled_blake3.as_ref() else {
            continue;
        };
        let bucket = buckets
            .entry(sampled.clone())
            .or_insert_with(|| CollisionBucket {
                discovered_paths: Vec::new(),
                physical_ids: HashSet::new(),
                has_stored_full_hash: false,
            });
        bucket.discovered_paths.push(path.clone());
        bucket
            .physical_ids
            .insert((fp.volume_id.clone(), fp.file_id.clone()));
    }
    for job in jobs {
        for fp in job
            .source_fingerprint
            .iter()
            .chain(job.output_fingerprint.iter())
        {
            if fp.size_bytes <= SAMPLED_BLAKE3_MAX_FULL_BYTES {
                continue;
            }
            let Some(sampled) = fp.sampled_blake3.as_ref() else {
                continue;
            };
            if let Some(bucket) = buckets.get_mut(sampled) {
                bucket
                    .physical_ids
                    .insert((fp.volume_id.clone(), fp.file_id.clone()));
                if fp.full_blake3.is_some() {
                    bucket.has_stored_full_hash = true;
                }
            }
        }
    }

    let mut paths_to_verify: Vec<String> = Vec::new();
    for bucket in buckets.values() {
        if bucket.physical_ids.len() > 1 || bucket.has_stored_full_hash {
            for path in &bucket.discovered_paths {
                if fingerprints_by_path
                    .get(path)
                    .is_some_and(|fp| fp.full_blake3.is_none())
                {
                    paths_to_verify.push(path.clone());
                }
            }
        }
    }
    paths_to_verify.sort();
    let total_verify = paths_to_verify.len();
    let mut failed_paths: Vec<String> = Vec::new();
    for (idx, path) in paths_to_verify.into_iter().enumerate() {
        let detail_prefix = format!("Computing full hash ({}/{})", idx + 1, total_verify);
        if let Some(fp) = fingerprints_by_path.get_mut(&path) {
            let ok = match ensure_full_blake3_for_path(
                db,
                &path,
                fp,
                cancel_flag,
                status,
                "Verifying duplicate video",
                &detail_prefix,
                files_done,
                files_total,
                hashed_files,
                cached_files,
                bytes_done,
                bytes_total,
            ) {
                Ok(verified) => verified,
                Err(err) if err.starts_with("Canceled") => return Err(err),
                Err(_) => false,
            };
            if !ok {
                failed_paths.push(path);
            }
        }
    }
    Ok(failed_paths)
}

#[allow(clippy::too_many_arguments)]
fn ensure_legacy_full_blake3_for_size(
    db: &Database,
    fingerprints_by_path: &mut HashMap<String, SourceFingerprint>,
    claimed_paths: &HashSet<String>,
    expected: &SourceFingerprint,
    cancel_flag: Option<&AtomicBool>,
    status: Option<&(dyn Fn(&RescanIdentityProgress) + Sync)>,
    files_done: usize,
    files_total: usize,
    hashed_files: usize,
    cached_files: usize,
    bytes_done: u64,
    bytes_total: u64,
) -> Result<Vec<String>, String> {
    if expected.sampled_blake3.is_some() || expected.full_blake3.is_none() {
        return Ok(Vec::new());
    }
    let mut failed_paths: Vec<String> = Vec::new();
    for (path, fp) in fingerprints_by_path.iter_mut() {
        if claimed_paths.contains(path)
            || fp.size_bytes != expected.size_bytes
            || fp.full_blake3.is_some()
        {
            continue;
        }
        let ok = match ensure_full_blake3_for_path(
            db,
            path,
            fp,
            cancel_flag,
            status,
            "Verifying moved video",
            "Computing full hash to match renamed legacy file",
            files_done,
            files_total,
            hashed_files,
            cached_files,
            bytes_done,
            bytes_total,
        ) {
            Ok(verified) => verified,
            Err(err) if err.starts_with("Canceled") => return Err(err),
            Err(_) => false,
        };
        if !ok {
            failed_paths.push(path.clone());
        }
    }
    Ok(failed_paths)
}

fn identity_token(fp: &SourceFingerprint) -> String {
    if let Some(hash) = fp.full_blake3.as_ref() {
        format!("hash:{hash}")
    } else if let Some(hash) = fp.sampled_blake3.as_ref() {
        format!("sampled:{hash}")
    } else {
        format!(
            "native:{}:{}:{}:{}:{}:{}",
            fp.volume_id, fp.file_id, fp.size_bytes, fp.mtime_ns, fp.head_hash, fp.link_count
        )
    }
}

fn job_needs_reprobe(job: &JobRecord, current: &SourceFingerprint) -> bool {
    match job.probe.as_ref() {
        None => true,
        Some(probe) => probe
            .format
            .size_bytes
            .is_some_and(|sz| sz > 0 && sz != current.size_bytes),
    }
}

/// Content-hash equality only (safe for matching across separate paths / moves).
fn content_hash_matches(expected: &SourceFingerprint, current: &SourceFingerprint) -> bool {
    if let (Some(e), Some(c)) = (
        expected.full_blake3.as_deref(),
        current.full_blake3.as_deref(),
    ) {
        e == c
    } else if let (Some(e), Some(c)) = (
        expected.sampled_blake3.as_deref(),
        current.sampled_blake3.as_deref(),
    ) {
        e == c
    } else {
        false
    }
}

/// Same-path identity check: compares content hashes when both records carry them,
/// otherwise falls back to `native_and_metadata_match` (size + mtime + head_hash,
/// without requiring matching device/volume or inode IDs).
fn identity_matches_expected(expected: &SourceFingerprint, current: &SourceFingerprint) -> bool {
    if (expected.full_blake3.is_some() && current.full_blake3.is_some())
        || (expected.sampled_blake3.is_some() && current.sampled_blake3.is_some())
    {
        content_hash_matches(expected, current)
    } else {
        native_and_metadata_match(expected, current)
    }
}

fn native_id_matches(a: &SourceFingerprint, b: &SourceFingerprint) -> bool {
    !a.volume_id.is_empty()
        && !a.file_id.is_empty()
        && a.volume_id == b.volume_id
        && a.file_id == b.file_id
}

/// Matches a file at the same path by metadata and head/tail hash without requiring
/// matching device/volume or inode IDs.
fn native_and_metadata_match(a: &SourceFingerprint, b: &SourceFingerprint) -> bool {
    !a.head_hash.is_empty()
        && a.size_bytes == b.size_bytes
        && a.mtime_ns == b.mtime_ns
        && a.head_hash == b.head_hash
}

fn job_has_staged_work(job: &JobRecord) -> bool {
    // Keep the reference even if the staging device is temporarily unavailable.
    job.status == JobStatus::BelowSavingsTarget
        || job.staged_path.as_deref().is_some_and(|path| !path.is_empty())
}

fn job_has_existing_output(job: &JobRecord, skipped_keys: &HashSet<String>) -> bool {
    job_has_staged_work(job) || (job.status == JobStatus::Completed
        && (job.output_fingerprint.is_some()
            || (!job.destination_path.is_empty()
                && job.destination_path != job.source_path
                && !path_is_under_skipped(Path::new(&job.destination_path), skipped_keys)
                && Path::new(&job.destination_path).exists())))
}

fn is_active(status: &JobStatus) -> bool {
    matches!(
        status,
        JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
    )
}

fn path_is_within_roots(path: &Path, roots: &[PathBuf]) -> bool {
    roots.is_empty() || roots.iter().any(|root| path.starts_with(root))
}

fn path_is_under_skipped(path: &Path, skipped_keys: &HashSet<String>) -> bool {
    if skipped_keys.is_empty() {
        return false;
    }
    let norm = crate::catalog::normalize_display_path(path);
    Path::new(&norm)
        .ancestors()
        .any(|ancestor| skipped_keys.contains(ancestor.to_string_lossy().as_ref()))
}

fn job_is_under_skipped(job: &JobRecord, skipped_keys: &HashSet<String>) -> bool {
    if skipped_keys.is_empty() {
        return false;
    }
    path_is_under_skipped(Path::new(&job.source_path), skipped_keys)
        || (!job.destination_path.is_empty()
            && path_is_under_skipped(Path::new(&job.destination_path), skipped_keys))
}

fn record_skipped_path(
    report: &mut QueueRescanIdentityReport,
    skipped_keys: &mut HashSet<String>,
    path: &Path,
) {
    let key = crate::catalog::normalize_display_path(path);
    if skipped_keys.insert(key) {
        report.skipped_paths.push(path.to_path_buf());
    }
}

fn is_not_found(path: &Path) -> bool {
    matches!(std::fs::metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

fn all_reference_path_count(jobs: &[JobRecord], expected: &SourceFingerprint) -> usize {
    let mut paths = HashSet::new();
    for job in jobs {
        if job
            .source_fingerprint
            .as_ref()
            .is_some_and(|fp| content_hash_matches(expected, fp))
        {
            paths.insert(crate::catalog::normalize_display_path(Path::new(
                &job.source_path,
            )));
        }
        if job
            .output_fingerprint
            .as_ref()
            .is_some_and(|fp| content_hash_matches(expected, fp))
        {
            paths.insert(crate::catalog::normalize_display_path(Path::new(
                &job.destination_path,
            )));
        }
    }
    paths.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        CleanupOutcome, CleanupPolicy, CompatOverrides, EncodeRecipe, OutputMode, QueueTab,
        ReplaceBehavior, TabType,
    };
    use crate::platform::capture_file_identity_with_blake3;
    use tempfile::TempDir;
    use uuid::Uuid;

    fn db() -> (TempDir, Database, String) {
        let temp = tempfile::tempdir().unwrap();
        let db = Database::open(&temp.path().join("rescan.sqlite")).unwrap();
        let queue = QueueTab {
            id: Uuid::new_v4().to_string(),
            name: "Rescan".to_string(),
            tab_order: 0,
            tab_type: TabType::Encode,
            profile_id: None,
            profile_name: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            priority: crate::models::ProcessPriority::Background,
            recursive_import: true,
            destination_root: None,
            output_config: Default::default(),
            keep_awake: true,
            error_policy: crate::models::ErrorPolicy::Continue,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            full_decode_verify: false,
            is_running: false,
            is_paused: false,
            pause_after_current: false,
            waiting_reason: None,
        };
        let id = queue.id.clone();
        db.upsert_queue(&queue).unwrap();
        (temp, db, id)
    }

    fn job(queue_id: &str, path: &Path, fp: SourceFingerprint, status: JobStatus) -> JobRecord {
        JobRecord {
            id: Uuid::new_v4().to_string(),
            queue_id: queue_id.to_string(),
            batch_id: "batch".to_string(),
            position: 1,
            source_path: path.to_string_lossy().to_string(),
            source_rel_path: path.file_name().unwrap().to_string_lossy().to_string(),
            source_root: path.parent().map(|p| p.to_string_lossy().to_string()),
            source_fingerprint: Some(fp),
            destination_path: format!("{}.out.mkv", path.display()),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::KeepForComparison,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status,
            status_reason: Some("historical reason".to_string()),
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: 123,
            output_bytes: Some(42),
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            cleanup_outcome: CleanupOutcome::Kept,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: true,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: Some(1.5),
            created_at: 1,
            updated_at: 1,
            completed_at: Some(2),
        }
    }

    #[test]
    fn canceled_rescan_stops_before_fingerprinting_or_mutating_queue_rows() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("source");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("candidate.mp4");
        std::fs::write(&path, vec![0x27u8; 2048]).unwrap();
        let cancel = AtomicBool::new(true);
        let result = reconcile_queue_rescan_identities_with_status(
            &db,
            &queue_id,
            std::slice::from_ref(&root),
            std::slice::from_ref(&path),
            Some(&cancel),
            None,
            None,
        );
        assert!(result.unwrap_err().contains("Canceled"));
        assert!(db.list_jobs_for_queue(&queue_id).unwrap().is_empty());
    }

    #[test]
    fn hash_cache_rehashes_when_mtime_changes_even_at_same_size() {
        let (_temp, db, _) = db();
        let path = std::env::temp_dir().join(format!("queue-rescan-{}.bin", Uuid::new_v4()));
        std::fs::write(&path, b"first bytes").unwrap();
        let first = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        std::fs::write(&path, b"other bytes").unwrap();
        let second = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        assert_eq!(first.size_bytes, second.size_bytes);
        assert_ne!(first.mtime_ns, second.mtime_ns);
        assert_ne!(first.sampled_blake3, second.sampled_blake3);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unique_move_relinks_variant_group_and_preserves_history() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let old_dir = root.join("old");
        let new_dir = root.join("new");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&new_dir).unwrap();
        let old = old_dir.join("clip.mp4");
        let new = new_dir.join("renamed.mp4");
        std::fs::write(&old, b"stable source content").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();
        let mut first = job(&queue_id, &old, fp.clone(), JobStatus::Completed);
        first.destination_path = format!("{}.one.mkv", old.display());
        let mut second = job(&queue_id, &old, fp, JobStatus::Ready);
        second.destination_path = format!("{}.two.mkv", old.display());
        db.upsert_job(&first).unwrap();
        db.upsert_job(&second).unwrap();
        // Copy-and-remove models a cross-volume move: OS file IDs differ, bytes do not.
        std::fs::copy(&old, &new).unwrap();
        std::fs::remove_file(&old).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root.clone()],
            &[new.clone()],
            None,
            None,
        )
        .unwrap();
        assert_eq!(report.relinked_job_ids.len(), 2);
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&new)));
        let loaded = db.list_jobs_for_queue(&queue_id).unwrap();
        for row in loaded {
            assert_eq!(row.source_path, new.to_string_lossy());
            assert_eq!(row.input_bytes, 123);
            assert_eq!(row.output_bytes, Some(42));
            assert_eq!(row.status_reason.as_deref(), Some("historical reason"));
            assert_eq!(row.encode_elapsed_secs, Some(1.5));
        }
    }

    #[test]
    fn changed_same_path_prunes_old_row_and_allows_fresh_import() {
        let (_temp, db, queue_id) = db();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("clip.mp4");
        std::fs::write(&path, b"old bytes").unwrap();
        let old_fp = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        let old = job(&queue_id, &path, old_fp, JobStatus::Completed);
        db.upsert_job(&old).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        std::fs::write(&path, b"new bytes").unwrap();
        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root.path().to_path_buf()],
            &[path.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(db.get_job(&old.id).unwrap().is_none());
        assert!(report.pruned_missing_job_ids.contains(&old.id));
        assert!(report
            .content_changed_paths
            .contains(&crate::catalog::normalize_display_path(&path)));
        assert!(!report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&path)));
    }

    #[test]
    fn duplicate_content_candidates_prune_missing_row_and_allow_import() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let old = root.join("old.mp4");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&old, b"duplicate bytes").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();
        let historical = job(&queue_id, &old, fp, JobStatus::Completed);
        db.upsert_job(&historical).unwrap();
        std::fs::remove_file(&old).unwrap();
        let a = root.join("a.mp4");
        let b = root.join("b.mp4");
        std::fs::write(&a, b"duplicate bytes").unwrap();
        std::fs::write(&b, b"duplicate bytes").unwrap();
        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[a.clone(), b.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(report.pruned_missing_job_ids.contains(&historical.id));
        assert!(db.get_job(&historical.id).unwrap().is_none());
        assert!(!report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&a)));
        assert!(!report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&b)));
    }

    #[test]
    fn output_moved_into_scanned_root_is_relinked_and_not_imported() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let source = root.join("src").join("clip.mp4");
        let old_output = root.join("old-output").join("clip.mkv");
        let new_output = root.join("new-output").join("clip.mkv");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::create_dir_all(old_output.parent().unwrap()).unwrap();
        std::fs::create_dir_all(new_output.parent().unwrap()).unwrap();
        std::fs::write(&source, b"original source").unwrap();
        std::fs::write(&old_output, b"verified encoded output").unwrap();
        let source_fp = capture_file_identity_with_hash_cache(&db, &source, None, None).unwrap();
        let output_fp =
            capture_file_identity_with_hash_cache(&db, &old_output, None, None).unwrap();
        let mut completed = job(&queue_id, &source, source_fp, JobStatus::Completed);
        completed.destination_path = old_output.to_string_lossy().to_string();
        completed.output_fingerprint = Some(output_fp);
        db.upsert_job(&completed).unwrap();
        std::fs::rename(&old_output, &new_output).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root.clone()],
            &[source.clone(), new_output.clone()],
            None,
            None,
        )
        .unwrap();
        let loaded = db.get_job(&completed.id).unwrap().unwrap();
        assert!(
            report.relinked_job_ids.contains(&completed.id),
            "report: {report:?}"
        );
        assert_eq!(loaded.destination_path, new_output.to_string_lossy());
        assert_eq!(loaded.source_path, source.to_string_lossy());
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&new_output)));
        assert!(!report
            .content_changed_paths
            .contains(&crate::catalog::normalize_display_path(&new_output)));
    }

    #[test]
    fn scoped_rescan_does_not_relink_from_outside_selected_root() {
        let (temp, db, queue_id) = db();
        let root_a = temp.path().join("A");
        let root_b = temp.path().join("B");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();
        let old = root_b.join("old.mp4");
        let candidate = root_a.join("new.mp4");
        std::fs::write(&old, b"same source bytes").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();
        let historical = job(&queue_id, &old, fp, JobStatus::Completed);
        db.upsert_job(&historical).unwrap();
        std::fs::rename(&old, &candidate).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root_a.clone()],
            &[candidate],
            None,
            None,
        )
        .unwrap();
        let loaded = db.get_job(&historical.id).unwrap().unwrap();
        assert_eq!(loaded.source_path, old.to_string_lossy());
        assert!(!report.relinked_job_ids.contains(&historical.id));
        assert!(report.preserved_missing_job_ids.is_empty());
    }

    #[test]
    fn changed_bytes_at_new_path_prunes_old_row_and_allows_new_import() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let old = root.join("old.mp4");
        let candidate = root.join("new.mp4");
        std::fs::create_dir_all(&root).unwrap();
        let expected_bytes = vec![b'a'; 200_000];
        std::fs::write(&old, &expected_bytes).unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();
        let historical = job(&queue_id, &old, fp, JobStatus::Completed);
        db.upsert_job(&historical).unwrap();
        std::fs::remove_file(&old).unwrap();
        // Same length and sampled head/tail; only the full content digest distinguishes it.
        let mut changed_bytes = expected_bytes;
        changed_bytes[100_000] = b'b';
        std::fs::write(&candidate, changed_bytes).unwrap();
        assert_eq!(std::fs::metadata(&candidate).unwrap().len(), 200_000);

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[candidate.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(!report.relinked_job_ids.contains(&historical.id));
        assert!(report.pruned_missing_job_ids.contains(&historical.id));
        assert!(db.get_job(&historical.id).unwrap().is_none());
        assert!(!report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&candidate)));
    }

    #[test]
    fn active_job_is_preserved_and_matching_candidate_is_not_imported() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let old = root.join("old.mp4");
        let candidate = root.join("new.mp4");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&old, b"active source").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();
        let active = job(&queue_id, &old, fp, JobStatus::Encoding);
        db.upsert_job(&active).unwrap();
        std::fs::copy(&old, &candidate).unwrap();
        std::fs::remove_file(&old).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[candidate.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(!report.relinked_job_ids.contains(&active.id));
        assert!(report.preserved_missing_job_ids.contains(&active.id));
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&candidate)));
        assert_eq!(
            db.get_job(&active.id).unwrap().unwrap().source_path,
            old.to_string_lossy()
        );
    }

    #[test]
    fn in_flight_status_change_during_hash_cannot_be_overwritten_by_relink() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let old = root.join("old.mp4");
        let candidate = root.join("new.mp4");
        std::fs::create_dir_all(&root).unwrap();
        let expected = vec![b'x'; 2 * 1024 * 1024];
        std::fs::write(&old, &expected).unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();
        let row = job(&queue_id, &old, fp, JobStatus::Ready);
        db.upsert_job(&row).unwrap();
        std::fs::copy(&old, &candidate).unwrap();
        std::fs::remove_file(&old).unwrap();

        let claimed = AtomicBool::new(false);
        let simulate_scheduler_claim = |_, _| {
            if !claimed.swap(true, Ordering::SeqCst) {
                assert!(db.claim_job_for_dispatch(&row.id).unwrap().is_some());
            }
        };
        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[candidate.clone()],
            None,
            Some(&simulate_scheduler_claim),
        )
        .unwrap();
        let current = db.get_job(&row.id).unwrap().unwrap();
        assert!(claimed.load(Ordering::SeqCst));
        assert_eq!(current.status, JobStatus::Probing);
        assert_eq!(current.source_path, old.to_string_lossy());
        assert!(!report.relinked_job_ids.contains(&row.id));
        assert!(report.preserved_missing_job_ids.contains(&row.id));
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&candidate)));
    }

    #[test]
    fn multiple_prior_paths_with_same_hash_prune_missing_and_allow_current() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let old_a = root.join("old-a.mp4");
        let old_b = root.join("old-b.mp4");
        let current = root.join("current.mp4");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&old_a, b"same historical content").unwrap();
        let fp_a = capture_file_identity_with_hash_cache(&db, &old_a, None, None).unwrap();
        std::fs::write(&old_b, b"same historical content").unwrap();
        let fp_b = capture_file_identity_with_hash_cache(&db, &old_b, None, None).unwrap();
        let a = job(&queue_id, &old_a, fp_a, JobStatus::Completed);
        let b = job(&queue_id, &old_b, fp_b, JobStatus::Completed);
        db.upsert_job(&a).unwrap();
        db.upsert_job(&b).unwrap();
        std::fs::remove_file(&old_a).unwrap();
        std::fs::remove_file(&old_b).unwrap();
        std::fs::write(&current, b"same historical content").unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[current.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(!report.relinked_job_ids.contains(&a.id));
        assert!(!report.relinked_job_ids.contains(&b.id));
        assert!(report.pruned_missing_job_ids.contains(&a.id));
        assert!(report.pruned_missing_job_ids.contains(&b.id));
        assert!(db.get_job(&a.id).unwrap().is_none());
        assert!(db.get_job(&b.id).unwrap().is_none());
        assert!(!report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&current)));
    }

    #[test]
    fn encoded_and_deleted_original_preserves_completed_job_when_output_exists() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("clip.mp4");
        let output = root.join("clip.av1_crf24.mkv");
        std::fs::write(&source, b"original source bytes").unwrap();
        std::fs::write(&output, b"encoded output bytes").unwrap();
        let source_fp = capture_file_identity_with_hash_cache(&db, &source, None, None).unwrap();
        let output_fp = capture_file_identity_with_hash_cache(&db, &output, None, None).unwrap();
        let mut completed = job(&queue_id, &source, source_fp, JobStatus::Completed);
        completed.destination_path = output.to_string_lossy().to_string();
        completed.output_fingerprint = Some(output_fp);
        db.upsert_job(&completed).unwrap();
        std::fs::remove_file(&source).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[output.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(!report.pruned_missing_job_ids.contains(&completed.id));
        assert!(report.preserved_missing_job_ids.contains(&completed.id));
        assert!(db.get_job(&completed.id).unwrap().is_some());
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&output)));
    }

    #[test]
    fn deleted_non_active_and_legacy_rows_are_pruned() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let listed_p = root.join("listed.mp4");
        let queued_p = root.join("queued.mp4");
        let legacy_p = root.join("legacy.mp4");
        std::fs::write(&listed_p, b"listed bytes").unwrap();
        std::fs::write(&queued_p, b"queued bytes").unwrap();
        std::fs::write(&legacy_p, b"legacy bytes").unwrap();
        let fp1 = capture_file_identity_with_hash_cache(&db, &listed_p, None, None).unwrap();
        let fp2 = capture_file_identity_with_hash_cache(&db, &queued_p, None, None).unwrap();
        let fp3 = capture_file_identity_with_hash_cache(&db, &legacy_p, None, None).unwrap();
        let j1 = job(&queue_id, &listed_p, fp1, JobStatus::Listed);
        let j2 = job(&queue_id, &queued_p, fp2, JobStatus::Queued);
        let mut j3 = job(&queue_id, &legacy_p, fp3, JobStatus::Completed);
        j3.source_fingerprint = None;
        db.upsert_job(&j1).unwrap();
        db.upsert_job(&j2).unwrap();
        db.upsert_job(&j3).unwrap();
        std::fs::remove_file(&listed_p).unwrap();
        std::fs::remove_file(&queued_p).unwrap();
        std::fs::remove_file(&legacy_p).unwrap();

        let report =
            reconcile_queue_rescan_identities(&db, &queue_id, &[root], &[], None, None).unwrap();
        assert_eq!(report.pruned_missing_job_ids.len(), 3);
        assert!(report.preserved_missing_job_ids.is_empty());
        assert!(db.list_jobs_for_queue(&queue_id).unwrap().is_empty());
    }

    #[test]
    fn existing_completed_variant_outputs_are_suppressed_from_reimport() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("clip.mp4");
        let variant_a = root.join("clip.hevc_crf20.mkv");
        let variant_b = root.join("clip.av1_crf24.mkv");
        std::fs::write(&source, b"original source bytes").unwrap();
        std::fs::write(&variant_a, b"encoded hevc variant").unwrap();
        std::fs::write(&variant_b, b"encoded av1 variant").unwrap();
        let source_fp = capture_file_identity_with_hash_cache(&db, &source, None, None).unwrap();
        let fp_a = capture_file_identity_with_hash_cache(&db, &variant_a, None, None).unwrap();

        let mut job_a = job(&queue_id, &source, source_fp.clone(), JobStatus::Completed);
        job_a.destination_path = variant_a.to_string_lossy().to_string();
        job_a.output_fingerprint = Some(fp_a);
        db.upsert_job(&job_a).unwrap();

        // Legacy completed variant without output_fingerprint should also be suppressed.
        let mut job_b = job(&queue_id, &source, source_fp, JobStatus::Completed);
        job_b.destination_path = variant_b.to_string_lossy().to_string();
        job_b.output_fingerprint = None;
        db.upsert_job(&job_b).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[source.clone(), variant_a.clone(), variant_b.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&source)));
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&variant_a)));
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&variant_b)));
    }

    #[test]
    fn legacy_row_without_fingerprint_backfills_without_duplicating() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("legacy.mp4");
        std::fs::write(&source, b"legacy bytes 12345").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &source, None, None).unwrap();
        let mut legacy = job(&queue_id, &source, fp, JobStatus::Listed);
        legacy.source_fingerprint = None;
        legacy.input_bytes = std::fs::metadata(&source).unwrap().len();
        db.upsert_job(&legacy).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[source.clone()],
            None,
            None,
        )
        .unwrap();
        let norm = crate::catalog::normalize_display_path(&source);
        assert!(report.suppress_new_import_paths.contains(&norm));
        assert!(!report.content_changed_paths.contains(&norm));
        assert!(db.get_job(&legacy.id).unwrap().unwrap().source_fingerprint.is_some());
    }

    #[test]
    fn replaced_job_with_missing_probe_is_flagged_for_reprobe() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("replaced.mp4");
        std::fs::write(&source, b"encoded replacement bytes").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &source, None, None).unwrap();
        let mut replaced = job(&queue_id, &source, fp.clone(), JobStatus::Completed);
        replaced.destination_path = source.to_string_lossy().to_string();
        replaced.output_fingerprint = Some(fp);
        replaced.probe = None;
        db.upsert_job(&replaced).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[source.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(report.stale_probe_job_ids.contains(&replaced.id));
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&source)));
    }

    #[test]
    fn changed_file_identity_never_inherits_a_cached_sample_or_full_hash() {
        let (temp, db, _) = db();
        let file = temp.path().join("clip.mp4");
        let replacement = temp.path().join("different.mp4");
        std::fs::write(&file, b"video-alpha").unwrap();
        std::fs::write(&replacement, b"video-bravo").unwrap();
        let mtime = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(mtime))
            .unwrap();
        let key = crate::catalog::normalize_display_path(&file);
        let mut old = capture_file_identity_with_hash_cache(&db, &file, None, None).unwrap();
        old.full_blake3 = Some(capture_full_blake3_for_path(&file, None, None).unwrap());
        db.cache_content_fingerprint(&key, &old).unwrap();
        assert_eq!(
            db.get_cached_content_hashes(&key, old.size_bytes, old.mtime_ns)
                .unwrap()
                .unwrap()
                .2,
            old.full_blake3
        );

        // Keep both physical objects alive to exclude inode-number recycling.
        std::fs::rename(&file, temp.path().join("original.mp4")).unwrap();
        std::fs::rename(replacement, &file).unwrap();
        let live = capture_file_stat_identity(&file).unwrap();
        assert_eq!(
            (old.size_bytes, old.mtime_ns),
            (live.size_bytes, live.mtime_ns)
        );
        assert_ne!(live.file_id, old.file_id);
        assert!(db
            .content_hashes_for_identity(&key, &live)
            .unwrap()
            .is_none());
        let revised = capture_file_identity_with_hash_cache(&db, &file, None, None).unwrap();
        assert_ne!(revised.sampled_blake3, old.sampled_blake3);
        let cached = db
            .content_hashes_for_identity(&key, &live)
            .unwrap()
            .unwrap();
        assert_eq!(Some(cached.1), revised.sampled_blake3);
        assert!(
            cached.2.is_none(),
            "prior full hash must not survive the sample update"
        );
        let other_volume = crate::platform::common::FileStatIdentity {
            volume_id: "other-volume".into(),
            ..live
        };
        assert!(db
            .content_hashes_for_identity(&key, &other_volume)
            .unwrap()
            .is_none());
    }

    #[test]
    fn legacy_cache_rows_miss_until_a_verified_live_capture() {
        let temp = tempfile::tempdir().unwrap();
        // Recreate the pre-identity schema, then exercise the actual app migration.
        let legacy = rusqlite::Connection::open(temp.path().join("media_shack.db")).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE file_content_hash_cache (
                 path TEXT PRIMARY KEY,
                 size_bytes INTEGER NOT NULL,
                 mtime_ns INTEGER NOT NULL,
                 head_hash TEXT NOT NULL,
                 sampled_blake3 TEXT NOT NULL,
                 full_blake3 TEXT,
                 updated_at INTEGER NOT NULL
             );",
            )
            .unwrap();
        let file = temp.path().join("legacy.mp4");
        std::fs::write(&file, b"current video").unwrap();
        let key = crate::catalog::normalize_display_path(&file);
        let live = capture_file_stat_identity(&file).unwrap();
        legacy
            .execute(
                "INSERT INTO file_content_hash_cache
                (path, size_bytes, mtime_ns, head_hash, sampled_blake3, full_blake3, updated_at)
             VALUES (?1,?2,?3,'stale head','stale sample','stale full',0)",
                rusqlite::params![key, live.size_bytes as i64, live.mtime_ns],
            )
            .unwrap();
        drop(legacy);
        let db = Database::open(temp.path()).unwrap();
        assert!(db
            .content_hashes_for_identity(&key, &live)
            .unwrap()
            .is_none());
        let fp = capture_file_identity_with_hash_cache(&db, &file, None, None).unwrap();
        let hit = db
            .content_hashes_for_identity(&key, &live)
            .unwrap()
            .unwrap();
        assert_eq!(hit.0, fp.head_hash);
        assert_ne!(hit.0, "stale head");
        assert_eq!(Some(hit.1), fp.sampled_blake3);
        assert!(hit.2.is_none());
    }

    #[test]
    fn hash_cache_reuses_sampled_blake3_when_stat_unchanged() {
        let (_temp, db, _) = db();
        let path = std::env::temp_dir().join(format!("queue-rescan-cache-{}.bin", Uuid::new_v4()));
        std::fs::write(&path, b"cached video bytes").unwrap();
        let first = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        assert!(first.sampled_blake3.is_some());
        assert!(first.full_blake3.is_none());

        let path_key = crate::catalog::normalize_display_path(&path);
        let cached = db
            .get_cached_sampled_hash(&path_key, first.size_bytes, first.mtime_ns)
            .unwrap()
            .expect("sampled hash should be cached");
        assert_eq!(cached.0, first.head_hash);
        assert_eq!(Some(cached.1), first.sampled_blake3);

        let second = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        assert_eq!(first.sampled_blake3, second.sampled_blake3);
        assert_eq!(first.head_hash, second.head_hash);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn sampled_blake3_detects_head_mid_tail_changes_on_large_files() {
        let (_temp, db, _) = db();
        let path = std::env::temp_dir().join(format!("queue-rescan-large-{}.bin", Uuid::new_v4()));
        let size = 7 * 1024 * 1024usize;
        let mut data = vec![0x42u8; size];
        std::fs::write(&path, &data).unwrap();
        let base = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        assert!(base.sampled_blake3.is_some());

        std::thread::sleep(std::time::Duration::from_millis(5));
        data[16] ^= 0xff;
        std::fs::write(&path, &data).unwrap();
        let head_changed = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        assert_ne!(base.sampled_blake3, head_changed.sampled_blake3);

        std::thread::sleep(std::time::Duration::from_millis(5));
        data[size / 2] ^= 0xff;
        std::fs::write(&path, &data).unwrap();
        let mid_changed = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        assert_ne!(head_changed.sampled_blake3, mid_changed.sampled_blake3);

        std::thread::sleep(std::time::Duration::from_millis(5));
        data[size - 16] ^= 0xff;
        std::fs::write(&path, &data).unwrap();
        let tail_changed = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        assert_ne!(mid_changed.sampled_blake3, tail_changed.sampled_blake3);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn legacy_full_blake3_job_reuses_at_same_path_and_relinks_on_move() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("legacy-root");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("legacy.mp4");
        std::fs::write(&source, b"legacy full blake3 payload").unwrap();
        let legacy_fp = capture_file_identity_with_blake3(&source).unwrap();
        assert!(legacy_fp.sampled_blake3.is_none());
        assert!(legacy_fp.full_blake3.is_some());

        let record = job(&queue_id, &source, legacy_fp.clone(), JobStatus::Completed);
        db.upsert_job(&record).unwrap();

        let same_report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root.clone()],
            &[source.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(same_report.content_changed_paths.is_empty());
        assert!(same_report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&source)));

        let renamed = root.join("legacy-renamed.mp4");
        std::fs::rename(&source, &renamed).unwrap();
        let move_report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[renamed.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(move_report.relinked_job_ids.contains(&record.id));
        let updated = db.get_job(&record.id).unwrap().unwrap();
        assert_eq!(
            updated.source_path,
            crate::catalog::normalize_display_path(&renamed)
        );
    }

    #[test]
    fn sampled_hash_collision_escalates_to_full_blake3_and_keeps_distinct_files_apart() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("collision-root");
        std::fs::create_dir_all(&root).unwrap();
        let size = 7 * 1024 * 1024usize;
        let data_a = vec![0x33u8; size];
        let mut data_b = data_a.clone();
        // Flip a byte in the unsampled gap between head (0..2MB) and mid (~2.5MB..4.5MB).
        data_b[2_200_000] ^= 0xff;

        let orig = root.join("orig.mp4");
        let other = root.join("other.mp4");
        std::fs::write(&orig, &data_a).unwrap();
        std::fs::write(&other, &data_b).unwrap();

        let first_report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root.clone()],
            &[orig.clone(), other.clone()],
            None,
            None,
        )
        .unwrap();
        let orig_key = crate::catalog::normalize_display_path(&orig);
        let other_key = crate::catalog::normalize_display_path(&other);
        let orig_fp = first_report.fingerprints_by_path.get(&orig_key).unwrap();
        let other_fp = first_report.fingerprints_by_path.get(&other_key).unwrap();
        assert_eq!(orig_fp.sampled_blake3, other_fp.sampled_blake3);
        assert!(orig_fp.full_blake3.is_some());
        assert!(other_fp.full_blake3.is_some());
        assert_ne!(orig_fp.full_blake3, other_fp.full_blake3);

        // Store job for orig with its full-verified fingerprint, then rename orig -> moved.
        let record = job(&queue_id, &orig, orig_fp.clone(), JobStatus::Completed);
        db.upsert_job(&record).unwrap();
        let moved = root.join("moved.mp4");
        std::fs::rename(&orig, &moved).unwrap();

        let move_report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[moved.clone(), other.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(move_report.relinked_job_ids.contains(&record.id));
        assert!(move_report.ambiguous_paths.is_empty());
        let updated = db.get_job(&record.id).unwrap().unwrap();
        assert_eq!(
            updated.source_path,
            crate::catalog::normalize_display_path(&moved)
        );
    }

    #[test]
    fn confirmed_duplicate_large_files_cache_full_blake3_for_future_rescans() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("dup-cache-root");
        std::fs::create_dir_all(&root).unwrap();
        let data = vec![0x55u8; 7 * 1024 * 1024];
        let a = root.join("a.mp4");
        let b = root.join("b.mp4");
        std::fs::write(&a, &data).unwrap();
        std::fs::write(&b, &data).unwrap();

        let saw_verify_first = std::sync::Mutex::new(false);
        let cb1 = |p: &RescanIdentityProgress| {
            if p.stage == "Verifying duplicate video" {
                *saw_verify_first.lock().unwrap() = true;
            }
        };
        let report1 = reconcile_queue_rescan_identities_with_status(
            &db,
            &queue_id,
            &[root.clone()],
            &[a.clone(), b.clone()],
            None,
            None,
            Some(&cb1),
        )
        .unwrap();
        assert!(*saw_verify_first.lock().unwrap());
        let a_key = crate::catalog::normalize_display_path(&a);
        let b_key = crate::catalog::normalize_display_path(&b);
        let fp_a = report1.fingerprints_by_path.get(&a_key).unwrap();
        let fp_b = report1.fingerprints_by_path.get(&b_key).unwrap();
        assert!(fp_a.full_blake3.is_some());
        assert_eq!(fp_a.full_blake3, fp_b.full_blake3);

        let cached_a = db
            .get_cached_content_hashes(&a_key, fp_a.size_bytes, fp_a.mtime_ns)
            .unwrap()
            .expect("a should be cached");
        assert_eq!(cached_a.2, fp_a.full_blake3);

        // Second rescan should load full_blake3 from SQLite cache with zero full reads.
        let saw_verify_second = std::sync::Mutex::new(false);
        let cb2 = |p: &RescanIdentityProgress| {
            if p.stage == "Verifying duplicate video" {
                *saw_verify_second.lock().unwrap() = true;
            }
        };
        let report2 = reconcile_queue_rescan_identities_with_status(
            &db,
            &queue_id,
            &[root],
            &[a, b],
            None,
            None,
            Some(&cb2),
        )
        .unwrap();
        assert!(!*saw_verify_second.lock().unwrap());
        assert_eq!(
            report2.fingerprints_by_path.get(&a_key).unwrap().full_blake3,
            fp_a.full_blake3
        );
    }

    #[test]
    fn hardlinked_large_files_skip_full_blake3_verification() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("hardlink-root");
        std::fs::create_dir_all(&root).unwrap();
        let data = vec![0x77u8; 7 * 1024 * 1024];
        let a = root.join("a.mp4");
        let b = root.join("b.mp4");
        std::fs::write(&a, &data).unwrap();
        std::fs::hard_link(&a, &b).unwrap();

        let saw_verify = std::sync::Mutex::new(false);
        let cb = |p: &RescanIdentityProgress| {
            if p.stage == "Verifying duplicate video" {
                *saw_verify.lock().unwrap() = true;
            }
        };
        let report = reconcile_queue_rescan_identities_with_status(
            &db,
            &queue_id,
            &[root],
            &[a.clone(), b.clone()],
            None,
            None,
            Some(&cb),
        )
        .unwrap();
        assert!(!*saw_verify.lock().unwrap());
        let a_key = crate::catalog::normalize_display_path(&a);
        let b_key = crate::catalog::normalize_display_path(&b);
        assert!(report.fingerprints_by_path.get(&a_key).unwrap().full_blake3.is_none());
        assert!(report.fingerprints_by_path.get(&b_key).unwrap().full_blake3.is_none());
    }

    #[test]
    fn noop_rescan_does_not_count_unchanged_files_as_updated() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let clip = root.join("clip.mp4");
        std::fs::write(&clip, b"unchanged video bytes").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &clip, None, None).unwrap();
        let row = job(&queue_id, &clip, fp, JobStatus::Listed);
        db.upsert_job(&row).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[clip.clone()],
            None,
            None,
        )
        .unwrap();
        assert_eq!(report.updated_count, 0);
        assert!(report.relinked_job_ids.is_empty());
        assert!(report.content_changed_paths.is_empty());
        assert!(report.pruned_missing_job_ids.is_empty());
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&clip)));
    }

    #[test]
    fn same_volume_rename_relinks_even_when_duplicate_copy_exists() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let orig = root.join("orig.mp4");
        let dup = root.join("dup.mp4");
        std::fs::write(&orig, b"identical duplicate content").unwrap();
        std::fs::write(&dup, b"identical duplicate content").unwrap();
        let orig_fp = capture_file_identity_with_hash_cache(&db, &orig, None, None).unwrap();
        let dup_fp = capture_file_identity_with_hash_cache(&db, &dup, None, None).unwrap();

        let orig_job = job(&queue_id, &orig, orig_fp, JobStatus::Completed);
        let dup_job = job(&queue_id, &dup, dup_fp, JobStatus::Listed);
        db.upsert_job(&orig_job).unwrap();
        db.upsert_job(&dup_job).unwrap();

        // Rename orig -> renamed on the same volume while dup stays untouched.
        let renamed = root.join("renamed.mp4");
        std::fs::rename(&orig, &renamed).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[renamed.clone(), dup.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(report.relinked_job_ids.contains(&orig_job.id));
        assert!(report.pruned_missing_job_ids.is_empty());
        assert_eq!(
            db.get_job(&orig_job.id).unwrap().unwrap().source_path,
            crate::catalog::normalize_display_path(&renamed)
        );
        assert_eq!(
            db.get_job(&dup_job.id).unwrap().unwrap().source_path,
            crate::catalog::normalize_display_path(&dup)
        );
    }

    #[test]
    fn swapped_files_preserve_both_histories_without_pruning() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let a = root.join("a.mp4");
        let b = root.join("b.mp4");
        let tmp = root.join("tmp.mp4");
        std::fs::write(&a, b"content alpha").unwrap();
        std::fs::write(&b, b"content beta!").unwrap();
        // Deterministic on coarse and nanosecond-resolution filesystems:
        // neither path, size nor mtime distinguishes these swapped files.
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_400);
        for file in [&a, &b] {
            std::fs::OpenOptions::new()
                .write(true)
                .open(file)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(time))
                .unwrap();
        }
        let fp_a = capture_file_identity_with_hash_cache(&db, &a, None, None).unwrap();
        let fp_b = capture_file_identity_with_hash_cache(&db, &b, None, None).unwrap();

        assert_eq!(
            (fp_a.size_bytes, fp_a.mtime_ns),
            (fp_b.size_bytes, fp_b.mtime_ns)
        );
        assert_ne!(fp_a.file_id, fp_b.file_id);
        let mut job_a = job(&queue_id, &a, fp_a, JobStatus::Completed);
        job_a.status_reason = Some("history A".to_string());
        let mut job_b = job(&queue_id, &b, fp_b, JobStatus::Completed);
        job_b.status_reason = Some("history B".to_string());
        db.upsert_job(&job_a).unwrap();
        db.upsert_job(&job_b).unwrap();

        // Swap A <-> B on disk.
        std::fs::rename(&a, &tmp).unwrap();
        std::fs::rename(&b, &a).unwrap();
        std::fs::rename(&tmp, &b).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[a.clone(), b.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(report.relinked_job_ids.contains(&job_a.id));
        assert!(report.relinked_job_ids.contains(&job_b.id));
        assert!(report.pruned_missing_job_ids.is_empty());
        assert!(report.content_changed_paths.is_empty());
        let loaded_a = db.get_job(&job_a.id).unwrap().unwrap();
        let loaded_b = db.get_job(&job_b.id).unwrap().unwrap();
        assert_eq!(loaded_a.source_path, crate::catalog::normalize_display_path(&b));
        assert_eq!(loaded_a.status_reason.as_deref(), Some("history A"));
        assert_eq!(loaded_b.source_path, crate::catalog::normalize_display_path(&a));
        assert_eq!(loaded_b.status_reason.as_deref(), Some("history B"));
    }

    #[test]
    fn completed_job_survives_missing_source_and_a_moved_output() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("original.mp4");
        let out = root.join("encoded.mkv");
        let moved = root.join("renamed.mkv");
        std::fs::write(&src, b"synthetic input").unwrap();
        std::fs::write(&out, b"synthetic output").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &src, None, None).unwrap();
        let mut row = job(&queue_id, &src, fp, JobStatus::Completed);
        row.destination_path = crate::catalog::normalize_display_path(&out);
        row.output_fingerprint = Some(capture_file_identity_with_hash_cache(&db, &out, None, None).unwrap());
        db.upsert_job(&row).unwrap();
        std::fs::remove_file(&src).unwrap();
        std::fs::rename(&out, &moved).unwrap();
        let report = reconcile_queue_rescan_identities(
            &db, &queue_id, &[root], &[moved.clone()], None, None,
        ).unwrap();
        assert!(!report.pruned_missing_job_ids.contains(&row.id));
        let saved = db.get_job(&row.id).unwrap().unwrap();
        assert_eq!(saved.status, JobStatus::Completed);
        assert_eq!(saved.destination_path, crate::catalog::normalize_display_path(&moved));
        assert!(moved.exists());
    }

    #[test]
    fn content_only_match_cannot_retarget_a_replace_job() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let old = root.join("original.mp4");
        let copy = root.join("other-copy.mp4");
        std::fs::write(&old, b"synthetic bytes").unwrap();
        std::fs::copy(&old, &copy).unwrap();
        let fingerprint = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();
        let mut row = job(&queue_id, &old, fingerprint, JobStatus::Listed);
        row.output_mode = OutputMode::ReplaceOriginal;
        row.destination_path = crate::catalog::normalize_display_path(&old);
        db.upsert_job(&row).unwrap();
        std::fs::remove_file(&old).unwrap();
        let report = reconcile_queue_rescan_identities(
            &db, &queue_id, &[root], &[copy.clone()], None, None,
        ).unwrap();
        assert!(report.preserved_missing_job_ids.contains(&row.id));
        assert!(!report.suppress_new_import_paths.contains(&crate::catalog::normalize_display_path(&copy)));
        let kept = db.get_job(&row.id).unwrap().unwrap();
        assert_eq!(kept.destination_path, row.destination_path);
        assert!(copy.exists());
    }

    #[test]
    fn moved_replace_original_job_relinks_cleanly_without_ambiguous_or_preserved_missing() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        std::fs::create_dir_all(&root).unwrap();
        let old = root.join("replaced.mp4");
        let moved = root.join("replaced-moved.mp4");
        std::fs::write(&old, b"replaced output bytes").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();

        let mut row = job(&queue_id, &old, fp.clone(), JobStatus::Completed);
        row.output_mode = OutputMode::ReplaceOriginal;
        row.destination_path = old.to_string_lossy().to_string();
        row.output_fingerprint = Some(fp);
        db.upsert_job(&row).unwrap();

        std::fs::rename(&old, &moved).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[moved.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(report.relinked_job_ids.contains(&row.id));
        assert!(report.preserved_missing_job_ids.is_empty());
        assert!(report.ambiguous_paths.is_empty());
        assert!(report.pruned_missing_job_ids.is_empty());
        let loaded = db.get_job(&row.id).unwrap().unwrap();
        let moved_norm = crate::catalog::normalize_display_path(&moved);
        assert_eq!(loaded.source_path, moved_norm);
        assert_eq!(loaded.destination_path, moved_norm);
    }

    #[test]
    fn moved_pending_job_recomputes_destination_path() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let sub_a = root.join("a");
        let sub_b = root.join("b");
        std::fs::create_dir_all(&sub_a).unwrap();
        std::fs::create_dir_all(&sub_b).unwrap();
        let old = sub_a.join("clip.mp4");
        let moved = sub_b.join("clip_renamed.mp4");
        std::fs::write(&old, b"pending clip bytes").unwrap();
        let fp = capture_file_identity_with_hash_cache(&db, &old, None, None).unwrap();

        let pending = job(&queue_id, &old, fp, JobStatus::Listed);
        db.upsert_job(&pending).unwrap();

        std::fs::rename(&old, &moved).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            &[root],
            &[moved.clone()],
            None,
            None,
        )
        .unwrap();
        assert!(report.relinked_job_ids.contains(&pending.id));
        let loaded = db.get_job(&pending.id).unwrap().unwrap();
        assert_eq!(loaded.source_path, crate::catalog::normalize_display_path(&moved));
        assert!(
            loaded.destination_path.contains("clip_renamed"),
            "expected destination_path to update for moved pending job, got: {}",
            loaded.destination_path
        );
    }

    #[test]
    fn partial_rescan_preserves_skipped_paths_even_with_duplicate_and_continues_healthy_work() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let unreadable_dir = root.join("unreadable");
        let healthy_dir = root.join("healthy");
        std::fs::create_dir_all(&unreadable_dir).unwrap();
        std::fs::create_dir_all(&healthy_dir).unwrap();

        // Job under skipped directory, plus a matching duplicate in the healthy directory.
        let skipped_source = unreadable_dir.join("locked.mp4");
        let duplicate_in_healthy = healthy_dir.join("dup.mp4");
        let shared_bytes = b"shared content across skipped and healthy dirs";
        std::fs::write(&skipped_source, shared_bytes).unwrap();
        let skipped_fp =
            capture_file_identity_with_hash_cache(&db, &skipped_source, None, None).unwrap();
        let skipped_job = job(&queue_id, &skipped_source, skipped_fp, JobStatus::Completed);
        db.upsert_job(&skipped_job).unwrap();
        // Simulate unreadable/unwalked state (even if metadata later reports NotFound).
        std::fs::remove_file(&skipped_source).unwrap();
        std::fs::write(&duplicate_in_healthy, shared_bytes).unwrap();

        // Healthy job whose source was moved inside the healthy directory.
        let healthy_old = healthy_dir.join("old.mp4");
        let healthy_moved = healthy_dir.join("moved.mp4");
        std::fs::write(&healthy_old, b"healthy movable clip bytes").unwrap();
        let healthy_fp =
            capture_file_identity_with_hash_cache(&db, &healthy_old, None, None).unwrap();
        let healthy_job = job(&queue_id, &healthy_old, healthy_fp, JobStatus::Completed);
        db.upsert_job(&healthy_job).unwrap();
        std::fs::rename(&healthy_old, &healthy_moved).unwrap();

        // A job whose source is in the healthy folder but whose destination is under the skipped folder.
        let dest_skipped_source = healthy_dir.join("keep_dest.mp4");
        std::fs::write(&dest_skipped_source, b"source with skipped output").unwrap();
        let dest_skipped_fp =
            capture_file_identity_with_hash_cache(&db, &dest_skipped_source, None, None).unwrap();
        let mut dest_skipped_job =
            job(&queue_id, &dest_skipped_source, dest_skipped_fp, JobStatus::Completed);
        dest_skipped_job.destination_path = unreadable_dir
            .join("keep_dest.mkv")
            .to_string_lossy()
            .to_string();
        db.upsert_job(&dest_skipped_job).unwrap();
        std::fs::remove_file(&dest_skipped_source).unwrap();

        // A missing path passed in discovered_paths triggers a metadata failure skip.
        let missing_meta = healthy_dir.join("vanished.mp4");
        // A directory passed as a discovered file triggers a read/hash failure skip.
        let unreadable_hash_dir = healthy_dir.join("not_a_file");
        std::fs::create_dir_all(&unreadable_hash_dir).unwrap();

        let report = reconcile_queue_rescan_identities_with_skips(
            &db,
            &queue_id,
            std::slice::from_ref(&root),
            &[
                duplicate_in_healthy.clone(),
                healthy_moved.clone(),
                missing_meta.clone(),
                unreadable_hash_dir.clone(),
            ],
            None,
            None,
            None,
            std::slice::from_ref(&unreadable_dir),
        )
        .unwrap();

        // Skipped folder job must not be pruned, treated missing, relinked, or changed.
        assert!(!report.pruned_missing_job_ids.contains(&skipped_job.id));
        assert!(!report.preserved_missing_job_ids.contains(&skipped_job.id));
        assert!(!report.relinked_job_ids.contains(&skipped_job.id));
        let loaded_skipped = db.get_job(&skipped_job.id).unwrap().unwrap();
        assert_eq!(loaded_skipped.source_path, skipped_job.source_path);
        assert_eq!(loaded_skipped.destination_path, skipped_job.destination_path);
        assert_eq!(loaded_skipped.status, JobStatus::Completed);

        // Job whose destination is under the skipped folder must also remain untouched.
        assert!(!report.pruned_missing_job_ids.contains(&dest_skipped_job.id));
        assert!(!report.preserved_missing_job_ids.contains(&dest_skipped_job.id));
        assert!(!report.relinked_job_ids.contains(&dest_skipped_job.id));
        let loaded_dest_skipped = db.get_job(&dest_skipped_job.id).unwrap().unwrap();
        assert_eq!(loaded_dest_skipped.source_path, dest_skipped_job.source_path);
        assert_eq!(
            loaded_dest_skipped.destination_path,
            dest_skipped_job.destination_path
        );

        // Healthy work continues and relinks the moved clip.
        assert!(report.relinked_job_ids.contains(&healthy_job.id));
        assert_eq!(
            db.get_job(&healthy_job.id).unwrap().unwrap().source_path,
            crate::catalog::normalize_display_path(&healthy_moved)
        );

        // All skipped locations are reported and failed discovered paths are suppressed from import.
        let reported_keys: HashSet<String> = report
            .skipped_paths
            .iter()
            .map(|p| crate::catalog::normalize_display_path(p))
            .collect();
        assert!(reported_keys.contains(&crate::catalog::normalize_display_path(&unreadable_dir)));
        assert!(reported_keys.contains(&crate::catalog::normalize_display_path(&missing_meta)));
        assert!(
            reported_keys.contains(&crate::catalog::normalize_display_path(&unreadable_hash_dir))
        );
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&missing_meta)));
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&unreadable_hash_dir)));
    }

    #[test]
    fn partial_rescan_with_skips_preserves_cancellation() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("media");
        let skipped = root.join("unreadable");
        std::fs::create_dir_all(&skipped).unwrap();
        let candidate = root.join("healthy.mp4");
        std::fs::write(&candidate, b"healthy bytes").unwrap();
        let cancel = AtomicBool::new(true);
        let result = reconcile_queue_rescan_identities_with_skips(
            &db,
            &queue_id,
            std::slice::from_ref(&root),
            std::slice::from_ref(&candidate),
            Some(&cancel),
            None,
            None,
            std::slice::from_ref(&skipped),
        );
        assert!(result.unwrap_err().contains("Canceled"));
    }

    #[test]
    fn remounted_volume_head_hash_only_preserves_and_refreshes_completed_job() {
        let (temp, db, queue_id) = db();
        let root = temp.path().join("encrypted");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("clip.mp4");
        let output = root.join("clip.encoded.mkv");
        std::fs::write(&source, b"source bytes on encrypted volume").unwrap();
        std::fs::write(&output, b"output bytes on encrypted volume").unwrap();

        let current_src_fp = capture_file_identity_with_hash_cache(&db, &source, None, None).unwrap();
        let current_out_fp = capture_file_identity_with_hash_cache(&db, &output, None, None).unwrap();

        // Simulate stored head_hash-only records with an unrelated different device AND inode
        // on the same path, keeping only size, mtime, and head_hash identical.
        let drift_dev_and_inode = |fp: &SourceFingerprint, tag: &str| SourceFingerprint {
            volume_id: format!("dev:999999-{tag}"),
            file_id: format!("dev:999999-{tag}:ino:888888-{tag}"),
            size_bytes: fp.size_bytes,
            mtime_ns: fp.mtime_ns,
            head_hash: fp.head_hash.clone(),
            link_count: fp.link_count,
            sampled_blake3: None,
            full_blake3: None,
        };

        let mut completed = job(
            &queue_id,
            &source,
            drift_dev_and_inode(&current_src_fp, "src"),
            JobStatus::Completed,
        );
        completed.destination_path = output.to_string_lossy().to_string();
        completed.output_fingerprint = Some(drift_dev_and_inode(&current_out_fp, "out"));
        db.upsert_job(&completed).unwrap();

        let report = reconcile_queue_rescan_identities(
            &db,
            &queue_id,
            std::slice::from_ref(&root),
            &[source.clone(), output.clone()],
            None,
            None,
        )
        .unwrap();

        assert!(report.pruned_missing_job_ids.is_empty());
        assert!(report.content_changed_paths.is_empty());
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&source)));
        assert!(report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&output)));

        let refreshed = db.get_job(&completed.id).unwrap().unwrap();
        assert_eq!(refreshed.status, JobStatus::Completed);
        assert_eq!(
            refreshed.source_fingerprint.as_ref().unwrap().volume_id,
            current_src_fp.volume_id
        );
        assert_eq!(
            refreshed.source_fingerprint.as_ref().unwrap().file_id,
            current_src_fp.file_id
        );
        assert_eq!(
            refreshed.output_fingerprint.as_ref().unwrap().volume_id,
            current_out_fp.volume_id
        );
        assert_eq!(
            refreshed.output_fingerprint.as_ref().unwrap().file_id,
            current_out_fp.file_id
        );
    }
}
