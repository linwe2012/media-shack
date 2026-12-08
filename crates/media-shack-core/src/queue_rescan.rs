use crate::db::{Database, RescanJobReferenceUpdate};
use crate::models::{JobRecord, JobStatus, SourceFingerprint};
use crate::platform::capture_file_identity;
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Default)]
pub struct QueueRescanIdentityReport {
    /// Complete fingerprints for discovered paths, keyed by normalized display path.
    pub fingerprints_by_path: HashMap<String, SourceFingerprint>,
    /// Paths already represented in this queue or safely claimed by an existing output.
    pub suppress_new_import_paths: HashSet<String>,
    /// Existing source rows at these paths have different bytes; keep their history and
    /// let the caller create one fresh Listed row for the current file.
    pub content_changed_paths: HashSet<String>,
    /// Old source path -> current path for groups safely rebound by content/native identity.
    pub relinked_paths: HashMap<String, String>,
    pub relinked_job_ids: HashSet<String>,
    /// Unmatched old references remain in the database and are reported to the caller.
    pub preserved_missing_job_ids: HashSet<String>,
    /// Discovered paths for which multiple old/new identities make automatic binding unsafe.
    pub ambiguous_paths: HashSet<String>,
    /// Existing jobs whose on-disk file matched by identity, but whose stored `probe` is missing
    /// or has a stale file size (e.g. after in-place replacement) and should be re-probed.
    pub stale_probe_job_ids: HashSet<String>,
    pub updated_count: usize,
}

/// Capture a full BLAKE3 fingerprint and refresh the shared path/size/mtime cache.
/// The file identity is checked again after hashing so a concurrent replacement cannot be
/// mistaken for the bytes that were read. The callback receives bytes processed and file size.
pub fn capture_file_identity_with_hash_cache(
    db: &Database,
    path: &Path,
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<SourceFingerprint, String> {
    if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err("Canceled while fingerprinting files.".to_string());
    }
    let before = capture_file_identity(path)?;
    let path_key = crate::catalog::normalize_display_path(path);
    // A cache row is keyed by path/size/mtime, which cannot prove that a new file at a
    // reused path is the same inode. Always refresh it here; reconciliation may reuse a
    // saved job hash only when native identity and all recorded stat fields still match.
    let mut file = open_nofollow(path)
        .map_err(|e| format!("Cannot open {} for fingerprinting: {e}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut read_bytes = 0u64;
    loop {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while fingerprinting files.".to_string());
        }
        let n = file
            .read(&mut buffer)
            .map_err(|e| format!("Failed reading {} for fingerprinting: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        read_bytes += n as u64;
        if let Some(on_progress) = progress {
            on_progress(read_bytes, before.size_bytes);
        }
    }
    let full_hash = hasher.finalize().to_hex().to_string();
    let mut after = capture_file_identity(path)?;
    if !native_and_metadata_match(&before, &after) {
        return Err(format!(
            "{} changed while its content identity was being captured.",
            path.display()
        ));
    }
    after.full_blake3 = Some(full_hash);
    db.upsert_cached_file_hash(
        &path_key,
        after.size_bytes,
        after.mtime_ns,
        after.full_blake3.as_deref().unwrap_or_default(),
        None,
        None,
    )?;
    Ok(after)
}

/// Safely reconnect queue source/output references after a folder rescan.
/// No missing job is deleted, and no job's recipe, status, result metrics, or history is reset.
pub fn reconcile_queue_rescan_identities(
    db: &Database,
    queue_id: &str,
    scanned_roots: &[PathBuf],
    discovered_paths: &[PathBuf],
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<QueueRescanIdentityReport, String> {
    let jobs = db.list_jobs_for_queue(queue_id)?;
    let all_jobs = db.list_all_jobs()?;
    let mut report = QueueRescanIdentityReport::default();

    let unique_paths: HashSet<String> = discovered_paths
        .iter()
        .map(|p| crate::catalog::normalize_display_path(p))
        .collect();
    let mut total_bytes = 0u64;
    for path in discovered_paths {
        if let Ok(meta) = std::fs::metadata(path) {
            total_bytes = total_bytes.saturating_add(meta.len());
        }
    }
    let mut processed = 0u64;
    for path in discovered_paths {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while fingerprinting rescan files.".to_string());
        }
        let path_key = crate::catalog::normalize_display_path(path);
        if report.fingerprints_by_path.contains_key(&path_key) {
            continue;
        }
        let before_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let cb = |amount: u64, _file_size: u64| {
            if let Some(on_progress) = progress {
                on_progress(processed.saturating_add(amount), total_bytes);
            }
        };
        let basic = match capture_file_identity(path) {
            Ok(fp) => fp,
            Err(_) => {
                report.suppress_new_import_paths.insert(path_key);
                continue;
            }
        };
        let expected_hashes: HashSet<String> = jobs
            .iter()
            .flat_map(|job| {
                let mut expected = Vec::with_capacity(2);
                if crate::catalog::normalize_display_path(Path::new(&job.source_path)) == path_key {
                    expected.extend(job.source_fingerprint.as_ref());
                }
                if crate::catalog::normalize_display_path(Path::new(&job.destination_path))
                    == path_key
                {
                    expected.extend(job.output_fingerprint.as_ref());
                }
                expected
            })
            .filter(|fp| fp.full_blake3.is_some() && native_and_metadata_match(fp, &basic))
            .filter_map(|fp| fp.full_blake3.clone())
            .collect();
        let expected_same_path = (expected_hashes.len() == 1)
            .then(|| expected_hashes.iter().next().cloned().unwrap_or_default());
        let capture = if let Some(hash) = expected_same_path {
            let mut fp = basic;
            fp.full_blake3 = Some(hash);
            Ok(fp)
        } else {
            capture_file_identity_with_hash_cache(db, path, cancel_flag, Some(&cb))
        };
        match capture {
            Ok(fp) => {
                processed = processed.saturating_add(before_size);
                report.fingerprints_by_path.insert(path_key.clone(), fp);
            }
            Err(error) if error.starts_with("Canceled") => return Err(error),
            Err(_) => {}
        }
    }
    if let Some(on_progress) = progress {
        on_progress(total_bytes, total_bytes);
    }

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

    // First handle identities at paths that are still present. A changed file never updates
    // the old row's expected fingerprint; that path is left available for a fresh Listed row.
    for (path_key, group) in &by_source_path {
        let Some(current) = report.fingerprints_by_path.get(path_key) else {
            continue;
        };
        if group.iter().any(|job| is_active(&job.status)) {
            report.suppress_new_import_paths.insert(path_key.clone());
            continue;
        }
        let source_groups = group_jobs_by_source_identity(group);
        let mut any_match = false;
        for source_group in source_groups {
            if identity_matches_expected(&source_group.fingerprint, current) {
                any_match = true;
                for job in &source_group.jobs {
                    if job_needs_reprobe(job, current) {
                        report.stale_probe_job_ids.insert(job.id.clone());
                    }
                }
                let updates: Vec<RescanJobReferenceUpdate> = source_group
                    .jobs
                    .iter()
                    .map(|job| {
                        let replaces_same_path = job.destination_path == job.source_path;
                        RescanJobReferenceUpdate {
                            job_id: job.id.clone(),
                            old_source_path: job.source_path.clone(),
                            expected_source_fingerprint: job.source_fingerprint.clone(),
                            new_source_path: Some(job.source_path.clone()),
                            new_source_rel_path: Some(job.source_rel_path.clone()),
                            new_source_root: job.source_root.clone(),
                            new_source_fingerprint: Some(current.clone()),
                            old_destination_path: job.destination_path.clone(),
                            expected_output_fingerprint: job.output_fingerprint.clone(),
                            new_destination_path: replaces_same_path
                                .then(|| job.destination_path.clone()),
                            new_output_fingerprint: replaces_same_path.then(|| current.clone()),
                        }
                    })
                    .collect();
                if db.relink_rescan_reference_group(&updates, current)? {
                    for update in updates {
                        report.relinked_job_ids.insert(update.job_id);
                        report.updated_count += 1;
                    }
                }
            }
        }
        // Backfill legacy rows imported before fingerprinting existed when their recorded size
        // matches the on-disk file, preventing duplicate Listed rows on every rescan.
        if !any_match {
            let legacy_same_size: Vec<&&JobRecord> = group
                .iter()
                .filter(|job| {
                    job.source_fingerprint.is_none() && job.input_bytes == current.size_bytes
                })
                .collect();
            if !legacy_same_size.is_empty() {
                any_match = true;
                for job in &legacy_same_size {
                    if job_needs_reprobe(job, current) {
                        report.stale_probe_job_ids.insert(job.id.clone());
                    }
                }
                let updates: Vec<RescanJobReferenceUpdate> = legacy_same_size
                    .iter()
                    .map(|job| {
                        let replaces_same_path = job.destination_path == job.source_path;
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
                            new_destination_path: replaces_same_path
                                .then(|| job.destination_path.clone()),
                            new_output_fingerprint: replaces_same_path.then(|| current.clone()),
                        }
                    })
                    .collect();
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
        } else {
            report.content_changed_paths.insert(path_key.clone());
        }
    }

    // Suppress already-known encoded variant outputs and staged files sitting inside scanned
    // folders so rescanning never imports encoded outputs as duplicate Listed rows.
    for job in &jobs {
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
    }

    // Build missing source groups by distinct old path and expected identity. Variants at one
    // source are a single group; two prior source paths with the same hash remain ambiguous.
    let mut missing_groups = Vec::new();
    for (path_key, group) in &by_source_path {
        if unique_paths.contains(path_key)
            || !path_is_within_roots(Path::new(path_key), scanned_roots)
            || !is_not_found(Path::new(path_key))
        {
            continue;
        }
        for source_group in group_jobs_by_source_identity(group) {
            missing_groups.push((path_key.clone(), source_group));
        }
    }
    let mut claimed_paths: HashSet<String> = report.suppress_new_import_paths.clone();
    for (old_path, source_group) in &missing_groups {
        if source_group.jobs.iter().any(|job| is_active(&job.status)) {
            for job in &source_group.jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            let active_matches: Vec<String> = report
                .fingerprints_by_path
                .iter()
                .filter(|(_, fp)| identity_matches_expected(&source_group.fingerprint, fp))
                .map(|(path, _)| path.clone())
                .collect();
            if active_matches.len() == 1 {
                report
                    .suppress_new_import_paths
                    .insert(active_matches[0].clone());
            } else if active_matches.len() > 1 {
                report.ambiguous_paths.extend(active_matches);
            }
            continue;
        }
        let token = identity_token(&source_group.fingerprint);
        let old_count = all_reference_path_count(&jobs, &token);
        let matches: Vec<String> = report
            .fingerprints_by_path
            .iter()
            .filter(|(_, fp)| identity_matches_expected(&source_group.fingerprint, fp))
            .map(|(path, _)| path.clone())
            .collect();
        if old_count != 1
            || matches.len() != 1
            || claimed_paths.contains(&matches.first().cloned().unwrap_or_default())
            || active_paths.contains(&matches.first().cloned().unwrap_or_default())
        {
            for job in &source_group.jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            if !matches.is_empty() {
                report.ambiguous_paths.extend(matches);
            }
            continue;
        }
        let new_path = matches[0].clone();
        let current = report
            .fingerprints_by_path
            .get(&new_path)
            .expect("candidate fingerprint exists");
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
                    new_destination_path: replaces_same_path.then(|| new_path.clone()),
                    new_output_fingerprint: replaces_same_path.then(|| current.clone()),
                }
            })
            .collect();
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
            for job in &source_group.jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            report.suppress_new_import_paths.insert(new_path.clone());
            claimed_paths.insert(new_path);
        }
    }

    // Completed outputs may be moved independently from their source. Relink only when the
    // output identity has a unique missing prior path and unique discovered candidate.
    let mut missing_outputs: HashMap<(String, String), Vec<&JobRecord>> = HashMap::new();
    for job in &jobs {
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
    for ((old_path, token), output_jobs) in missing_outputs {
        if !path_is_within_roots(Path::new(&old_path), scanned_roots)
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
        let old_count = all_reference_path_count(&jobs, &token);
        let candidates: Vec<String> = report
            .fingerprints_by_path
            .iter()
            .filter(|(_, fp)| identity_matches_expected(expected, fp))
            .map(|(path, _)| path.clone())
            .collect();
        if old_count != 1
            || candidates.len() != 1
            || claimed_paths.contains(&candidates.first().cloned().unwrap_or_default())
            || active_paths.contains(&candidates.first().cloned().unwrap_or_default())
        {
            for job in &output_jobs {
                report.preserved_missing_job_ids.insert(job.id.clone());
            }
            report.ambiguous_paths.extend(candidates);
            continue;
        }
        let new_path = candidates[0].clone();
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

    // Anything not accounted for stays as history. A discovered path that had competing
    // identities is deliberately suppressed from automatic import.
    for (old_path, group) in &by_source_path {
        if !unique_paths.contains(old_path)
            && path_is_within_roots(Path::new(old_path), scanned_roots)
            && is_not_found(Path::new(old_path))
        {
            for job in group {
                if !report.relinked_job_ids.contains(&job.id) {
                    report.preserved_missing_job_ids.insert(job.id.clone());
                }
            }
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

fn identity_token(fp: &SourceFingerprint) -> String {
    if let Some(hash) = fp.full_blake3.as_ref() {
        format!("hash:{hash}")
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

fn identity_matches_expected(expected: &SourceFingerprint, current: &SourceFingerprint) -> bool {
    if let Some(expected_hash) = expected.full_blake3.as_deref() {
        current.full_blake3.as_deref() == Some(expected_hash)
    } else {
        native_and_metadata_match(expected, current)
    }
}

fn native_and_metadata_match(a: &SourceFingerprint, b: &SourceFingerprint) -> bool {
    a.volume_id == b.volume_id
        && a.file_id == b.file_id
        && a.size_bytes == b.size_bytes
        && a.mtime_ns == b.mtime_ns
        && a.head_hash == b.head_hash
}

fn open_nofollow(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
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

fn is_not_found(path: &Path) -> bool {
    matches!(std::fs::metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

fn all_reference_path_count(jobs: &[JobRecord], token: &str) -> usize {
    let mut paths = HashSet::new();
    for job in jobs {
        if job
            .source_fingerprint
            .as_ref()
            .is_some_and(|fp| identity_token(fp) == token)
        {
            paths.insert(crate::catalog::normalize_display_path(Path::new(
                &job.source_path,
            )));
        }
        if job
            .output_fingerprint
            .as_ref()
            .is_some_and(|fp| identity_token(fp) == token)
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
        assert_ne!(first.full_blake3, second.full_blake3);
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
    fn changed_same_path_keeps_old_expected_identity_and_reports_new_row() {
        let (_temp, db, queue_id) = db();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("clip.mp4");
        std::fs::write(&path, b"old bytes").unwrap();
        let old_fp = capture_file_identity_with_hash_cache(&db, &path, None, None).unwrap();
        let old = job(&queue_id, &path, old_fp.clone(), JobStatus::Completed);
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
        let loaded = db.get_job(&old.id).unwrap().unwrap();
        assert_eq!(loaded.source_fingerprint, Some(old_fp));
        assert!(report
            .content_changed_paths
            .contains(&crate::catalog::normalize_display_path(&path)));
        assert!(!report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&path)));
    }

    #[test]
    fn duplicate_content_candidates_are_ambiguous_and_keep_history() {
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
        assert!(report.preserved_missing_job_ids.contains(&historical.id));
        assert!(report
            .ambiguous_paths
            .contains(&crate::catalog::normalize_display_path(&a)));
        assert!(report
            .ambiguous_paths
            .contains(&crate::catalog::normalize_display_path(&b)));
        assert_eq!(
            db.get_job(&historical.id).unwrap().unwrap().source_path,
            old.to_string_lossy()
        );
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
    fn changed_bytes_at_new_path_never_rebind_old_history() {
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
        assert!(report.preserved_missing_job_ids.contains(&historical.id));
        assert!(!report
            .suppress_new_import_paths
            .contains(&crate::catalog::normalize_display_path(&candidate)));
        assert_eq!(
            db.get_job(&historical.id).unwrap().unwrap().source_path,
            old.to_string_lossy()
        );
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
    fn multiple_prior_paths_with_same_hash_are_ambiguous() {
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
        assert!(report.preserved_missing_job_ids.contains(&a.id));
        assert!(report.preserved_missing_job_ids.contains(&b.id));
        assert!(report
            .ambiguous_paths
            .contains(&crate::catalog::normalize_display_path(&current)));
        assert_eq!(
            db.get_job(&a.id).unwrap().unwrap().source_path,
            old_a.to_string_lossy()
        );
        assert_eq!(
            db.get_job(&b.id).unwrap().unwrap().source_path,
            old_b.to_string_lossy()
        );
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
}
