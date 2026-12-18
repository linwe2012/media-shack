#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use super::{build_mock_job, AppService};
use crate::models::*;
use crate::planner::{
    build_track_plan, probe_file, probe_file_with_cancel, resolve_destination_path_with_config,
    resolve_destination_path_with_reserved_prefix,
};
use crate::platform::disk_space_for_path;
use crate::scanner::{scan_import_paths_with_progress, ImportScanProgress};
use crate::scheduler::Scheduler;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use uuid::Uuid;

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProbeStatsProgress {
    pub queue_id: String,
    pub done: usize,
    pub total: usize,
    pub current_file: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct CommitImportItem {
    pub source_path: String,
    pub source_rel_path: String,
    pub source_root: Option<String>,
    pub destination_path: String,
    pub input_bytes: u64,
    pub probe: Option<ProbeResult>,
    pub plan: Option<TrackPlan>,
    pub unreadable_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DeltaScanReport {
    pub scanned_dirs: usize,
    pub unchanged_dirs: usize,
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub unchanged_files: usize,
    pub probed_files: usize,
    pub elapsed_ms: f64,
    pub is_mock: bool,
    pub preserved_missing_job_ids: HashSet<String>,
    pub skipped_paths: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RescanProgressEvent {
    pub queue_id: String,
    pub root_path: Option<String>,
    pub dirs_checked: usize,
    pub percent: u8,
    pub current_dir: String,
    pub stage: String,
    pub detail: String,
    pub active: bool,
}

fn system_time_to_nanos(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn should_descend_rescan_dir(path: &Path, recursive_import: bool) -> bool {
    if !recursive_import {
        return false;
    }
    if crate::scanner::is_app_staging_or_partial(path) {
        return false;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    !name.starts_with('.') && name != "node_modules" && name != "$RECYCLE.BIN"
}

struct SkippedPaths {
    paths: Vec<PathBuf>,
    seen: HashSet<PathBuf>,
}

impl SkippedPaths {
    fn from_paths(initial: Vec<PathBuf>) -> Self {
        let mut out = Self {
            paths: Vec::with_capacity(initial.len()),
            seen: HashSet::with_capacity(initial.len()),
        };
        out.extend(initial);
        out
    }

    fn push(&mut self, path: &Path) {
        if !self.seen.contains(path) {
            let owned = path.to_path_buf();
            self.seen.insert(owned.clone());
            self.paths.push(owned);
        }
    }

    fn extend(&mut self, iter: impl IntoIterator<Item = PathBuf>) {
        for p in iter {
            if self.seen.insert(p.clone()) {
                self.paths.push(p);
            }
        }
    }

    fn extend_refs<'a>(&mut self, iter: impl IntoIterator<Item = &'a PathBuf>) {
        for p in iter {
            if !self.seen.contains(p) {
                let owned = p.clone();
                self.seen.insert(owned.clone());
                self.paths.push(owned);
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    fn as_slice(&self) -> &[PathBuf] {
        &self.paths
    }

    fn into_lossy_strings(self) -> Vec<String> {
        let mut seen: HashSet<String> = HashSet::with_capacity(self.paths.len());
        let mut out = Vec::with_capacity(self.paths.len());
        for p in self.paths {
            let s = p.to_string_lossy().to_string();
            if seen.insert(s.clone()) {
                out.push(s);
            }
        }
        out
    }
}

fn collect_unvisited_nested_unavailable_roots(
    nested_unavailable: &[PathBuf],
    visited_dirs: &HashSet<String>,
    recursive_import: bool,
    skipped_paths: &mut SkippedPaths,
) {
    for u in nested_unavailable {
        let was_checked = if recursive_import {
            let parent_visited_cleanly = u
                .parent()
                .map(|p| {
                    let ps = p.to_string_lossy();
                    visited_dirs.contains(ps.as_ref()) && !skipped_paths.seen.contains(p)
                })
                .unwrap_or(false);
            parent_visited_cleanly && should_descend_rescan_dir(u, true)
        } else {
            let us = u.to_string_lossy();
            visited_dirs.contains(us.as_ref())
        };
        if !was_checked {
            skipped_paths.push(u);
        }
    }
}

fn confirmed_missing_queue_root(path: &Path, jobs: &[JobRecord]) -> bool {
    let fs_path = crate::catalog::to_long_fs_path(path);
    if !std::fs::symlink_metadata(&fs_path)
        .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
    {
        return false;
    }
    let mut matching = jobs.iter().filter(|job| Path::new(&job.source_path).starts_with(path));
    let Some(volume) = matching.next().and_then(|job| job.source_fingerprint.as_ref())
        .map(|fp| fp.volume_id.as_str()) else { return false };
    matching.all(|job| job.source_fingerprint.as_ref().is_some_and(|fp| fp.volume_id == volume))
        && crate::catalog::missing_on_volume(&fs_path, volume)
}

fn queue_root_mount_online(path: &Path) -> bool {
    crate::platform::extract_external_mount_root(&crate::catalog::normalize_display_path(path))
        .is_none_or(|(mount, _)| crate::platform::is_mount_root_online(&mount))
}

fn resolve_tab_rescan_roots_with_unavailable(
    db: &crate::db::Database,
    queue_id: &str,
    existing_jobs: &[JobRecord],
    root_path: Option<&str>,
    recursive_import: bool,
) -> (Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>) {
    let scoped_root = root_path
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("mock://"));
    let mut dedup_roots: Vec<PathBuf> = Vec::new();
    let mut unavailable_roots: Vec<PathBuf> = Vec::new();
    let mut nested_unavailable: Vec<PathBuf> = Vec::new();
    if let Some(rp) = scoped_root {
        let p = PathBuf::from(rp);
        if queue_root_mount_online(&p) && p.is_dir() {
            dedup_roots.push(p);
        } else if queue_root_mount_online(&p) && p.is_file() {
            if let Some(parent) = p.parent().filter(|parent| parent.is_dir()) {
                dedup_roots.push(parent.to_path_buf());
            } else {
                unavailable_roots.push(p);
            }
        } else if confirmed_missing_queue_root(&p, existing_jobs) {
            dedup_roots.push(p);
        } else {
            unavailable_roots.push(p);
        }
        return (dedup_roots, unavailable_roots, nested_unavailable);
    }
    // Deduplicate candidate path slices before issuing any `is_dir()` syscalls.
    let mut candidate_roots: HashSet<&Path> = HashSet::new();
    for j in existing_jobs {
        if let Some(sr) = &j.source_root {
            if !sr.starts_with("mock://") {
                let sr_trimmed = sr.trim();
                if !sr_trimmed.is_empty() {
                    candidate_roots.insert(Path::new(sr_trimmed));
                    continue;
                }
            }
        }
        if !j.source_path.starts_with("mock://") {
            if let Some(parent) = Path::new(&j.source_path).parent() {
                if !parent.as_os_str().is_empty() {
                    candidate_roots.insert(parent);
                }
            }
        }
    }
    let mut fallback_source: Option<PathBuf> = None;
    if candidate_roots.is_empty() {
        if let Ok(meta_map) =
            db.get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta")
        {
            if let Some(src) = meta_map
                .get(queue_id)
                .and_then(|m| m.resource_source.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with("mock://"))
            {
                fallback_source = Some(PathBuf::from(src));
            }
        }
    }

    let mut roots: Vec<PathBuf> = Vec::new();
    let mut missing: Vec<PathBuf> = Vec::new();
    if let Some(p) = fallback_source {
        if queue_root_mount_online(&p) && p.is_dir() {
            roots.push(p);
        } else {
            missing.push(p);
        }
    } else {
        for p in candidate_roots {
            if queue_root_mount_online(&p) && p.is_dir() {
                roots.push(p.to_path_buf());
            } else {
                missing.push(p.to_path_buf());
            }
        }
    }

    roots.sort_by(|a, b| a.components().count().cmp(&b.components().count()).then_with(|| a.cmp(b)));
    if recursive_import {
        for r in roots {
            if !dedup_roots.iter().any(|anc| r.starts_with(anc)) {
                dedup_roots.push(r);
            }
        }
    } else {
        dedup_roots = roots;
    }

    missing.sort_by(|a, b| a.components().count().cmp(&b.components().count()).then_with(|| a.cmp(b)));
    for r in missing {
        if confirmed_missing_queue_root(&r, existing_jobs) {
            if !recursive_import || !dedup_roots.iter().any(|anc| r.starts_with(anc)) {
                dedup_roots.push(r);
            }
        } else if dedup_roots.iter().any(|anc| r.starts_with(anc)) {
            if !nested_unavailable.iter().any(|anc| r.starts_with(anc)) {
                nested_unavailable.push(r);
            }
        } else if !unavailable_roots.iter().any(|anc| r.starts_with(anc)) {
            unavailable_roots.push(r);
        }
    }
    (dedup_roots, unavailable_roots, nested_unavailable)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPhase {
    ScanningFiles,
    QuickHashing,
    ProbingMetadata,
    SavingCatalog,
}

#[derive(Debug, Clone)]
pub struct ImportProgressSnapshot {
    pub queue_id: String,
    pub source_label: String,
    pub phase: ImportPhase,
    pub dirs_scanned: usize,
    pub files_found: usize,
    pub skipped_existing: usize,
    pub hashed_done: usize,
    pub hashed_total: usize,
    pub probed_done: usize,
    pub probed_total: usize,
    pub current_item: String,
    pub canceled: bool,
}

#[derive(Debug, Clone)]
pub struct ImportRealReport {
    pub added: usize,
    pub skipped_existing: usize,
    pub probed: usize,
    pub scanned_dirs: usize,
    pub elapsed_ms: f64,
    pub source_label: String,
    pub canceled: bool,
}

static ACTIVE_PROBE_JOBS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn active_probe_set() -> &'static Mutex<HashSet<String>> {
    ACTIVE_PROBE_JOBS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Clears stale `ffprobe` errors on unprobed jobs once `ffprobe` is confirmed available on disk.
pub fn heal_stale_ffprobe_errors(sched: &Scheduler, jobs: &mut [JobRecord]) {
    let tools_ready = sched
        .tool_status
        .lock()
        .ok()
        .and_then(|t| {
            t.capabilities
                .as_ref()
                .map(|c| Path::new(&c.ffprobe_path).is_file())
        })
        .unwrap_or(false);
    if !tools_ready {
        return;
    }
    let now = Utc::now().timestamp();
    for j in jobs.iter_mut() {
        if j.probe.is_none()
            && j.status == JobStatus::NeedsAttention
            && matches!(j.error_stage.as_deref(), Some("probe" | "preflight"))
            && j.error_message
                .as_deref()
                .map(|m| {
                    m.contains("Failed to run ffprobe") || m.contains("ffprobe not configured")
                })
                .unwrap_or(false)
        {
            j.status = JobStatus::Listed;
            j.status_reason = Some("Computing media stats…".to_string());
            j.error_stage = None;
            j.error_message = None;
            j.updated_at = now;
            if let Err(e) = sched.db.upsert_job(j) {
                eprintln!("[import_probe] failed to heal stale ffprobe error for job {}: {e}", j.id);
            }
        }
    }
}

/// Schedules background `ffprobe` workers for unprobed candidate jobs, deduplicating concurrent
/// probe requests and emitting `probe_stats_progress` / `job_stats_updated` through `Scheduler`.
pub fn enqueue_background_probes(
    sched: Arc<Scheduler>,
    candidates: Vec<JobRecord>,
    initial_delay_ms: u64,
) -> usize {
    let mut by_queue: HashMap<String, Vec<String>> = HashMap::new();
    let mut newly_added_ids: Vec<String> = Vec::new();
    {
        let Ok(mut set) = active_probe_set().lock() else {
            return 0;
        };
        for j in candidates {
            if j.source_path.starts_with("mock://") {
                continue;
            }
            if j.probe.is_none()
                && j.error_message.is_none()
                && matches!(
                    j.status,
                    JobStatus::Listed | JobStatus::Ready | JobStatus::Queued | JobStatus::Probing
                )
                && set.insert(j.id.clone())
            {
                newly_added_ids.push(j.id.clone());
                by_queue.entry(j.queue_id.clone()).or_default().push(j.id);
            }
        }
    }

    let count = newly_added_ids.len();
    if count == 0 {
        return 0;
    }

    std::thread::spawn(move || {
        struct ProbeCleanupGuard(Vec<String>);
        impl Drop for ProbeCleanupGuard {
            fn drop(&mut self) {
                if let Ok(mut set) = active_probe_set().lock() {
                    for id in &self.0 {
                        set.remove(id);
                    }
                }
            }
        }
        let _cleanup = ProbeCleanupGuard(newly_added_ids);

        if initial_delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(initial_delay_ms));
        }

        let mut fp_opt = sched.tool_status.lock().ok().and_then(|t| {
            t.capabilities
                .as_ref()
                .map(|c| PathBuf::from(&c.ffprobe_path))
        });
        if fp_opt.as_ref().map(|p| !p.is_file()).unwrap_or(true) {
            let refreshed = sched.refresh_tools(false);
            fp_opt = refreshed
                .capabilities
                .as_ref()
                .map(|c| PathBuf::from(&c.ffprobe_path));
        }

        let workers_max = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 8);

        for (qid, ids) in by_queue {
            let queue_jobs = match sched.db.list_jobs_for_queue(&qid) {
                Ok(jobs) => jobs,
                Err(e) => {
                    eprintln!("[import_probe] failed to list jobs for queue {qid} during background probe: {e}");
                    Vec::new()
                }
            };
            let already_probed = queue_jobs
                .iter()
                .filter(|j| j.probe.is_some() || j.error_message.is_some())
                .count();
            let grand_total = already_probed + ids.len();
            let worker_count = workers_max.min(ids.len().max(1));
            let next_idx = AtomicUsize::new(0);
            let done_count = AtomicUsize::new(0);
            let last_prog_emit = Mutex::new(
                std::time::Instant::now()
                    .checked_sub(std::time::Duration::from_secs(1))
                    .unwrap_or_else(std::time::Instant::now),
            );
            let sched_ref = &sched;
            let fp_ref = &fp_opt;
            let qid_ref = &qid;
            let ids_ref = &ids;

            std::thread::scope(|scope| {
                for _ in 0..worker_count {
                    scope.spawn(|| loop {
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        if idx >= ids_ref.len() {
                            break;
                        }
                        let jid = &ids_ref[idx];
                        let Ok(Some(mut job)) = sched_ref.db.get_job(jid) else {
                            continue;
                        };
                        if job.probe.is_some() || job.error_message.is_some() {
                            if let Ok(mut set) = active_probe_set().lock() {
                                set.remove(jid);
                            }
                            continue;
                        }
                        let expected_status = job.status.clone();
                        let src = PathBuf::from(&job.source_path);
                        let fname = src
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| job.source_rel_path.clone());

                        let should_emit = if idx == 0 {
                            true
                        } else if let Ok(mut last) = last_prog_emit.lock() {
                            if last.elapsed() >= std::time::Duration::from_millis(120) {
                                *last = std::time::Instant::now();
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if should_emit {
                            let done_now = done_count.load(Ordering::Relaxed);
                            if let Ok(payload) = serde_json::to_value(ProbeStatsProgress {
                                queue_id: qid_ref.clone(),
                                done: already_probed + done_now,
                                total: grand_total,
                                current_file: fname.clone(),
                            }) {
                                sched_ref.emit_event("probe_stats_progress", payload);
                            }
                        }

                        if let Some(ref fp_bin) = fp_ref {
                            match probe_file(fp_bin, &src) {
                                Ok(pr) => {
                                    let pl = build_track_plan(
                                        &src,
                                        &pr,
                                        &job.recipe,
                                        &job.compat_overrides,
                                    );
                                    if !pl.is_ready {
                                        job.status = JobStatus::NeedsAttention;
                                        job.error_stage = Some("planning".to_string());
                                        job.error_message =
                                            pl.issues.first().map(|i| i.summary.clone());
                                    } else {
                                        if !matches!(
                                            job.status,
                                            JobStatus::Queued | JobStatus::Ready
                                        ) {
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
                        } else {
                            job.status = JobStatus::NeedsAttention;
                            job.status_reason = None;
                            job.error_stage = Some("probe".to_string());
                            job.error_message = Some("ffprobe not configured yet.".to_string());
                        }
                        job.updated_at = Utc::now().timestamp();
                        let saved = match sched_ref.db.write_background_probe(&job, expected_status) {
                            Ok(saved) => saved,
                            Err(e) => {
                                eprintln!(
                                    "[import_probe] failed to persist background probe for job {}: {e}",
                                    job.id
                                );
                                false
                            }
                        };
                        done_count.fetch_add(1, Ordering::Relaxed);
                        if let Ok(mut set) = active_probe_set().lock() {
                            set.remove(jid);
                        }
                        if saved {
                            sched_ref.emit_event(
                                "job_stats_updated",
                                serde_json::json!({ "job": job }),
                            );
                        }
                    });
                }
            });

            if let Ok(payload) = serde_json::to_value(ProbeStatsProgress {
                queue_id: qid,
                done: grand_total,
                total: grand_total,
                current_file: String::new(),
            }) {
                sched.emit_event("probe_stats_progress", payload);
            }
            sched.emit_snapshot_changed();
            sched.wake_scheduler();
        }
    });

    count
}

impl AppService {
    pub fn resume_pending_probes(&self, initial_delay_ms: u64) -> Result<usize, String> {
        let mut all_jobs = self.scheduler.db.list_all_jobs()?;
        heal_stale_ffprobe_errors(&self.scheduler, &mut all_jobs);
        Ok(enqueue_background_probes(
            self.scheduler.clone(),
            all_jobs,
            initial_delay_ms,
        ))
    }

    pub fn reload_ffprobe_data(
        &self,
        queue_id: Option<&str>,
        job_ids: Option<&[String]>,
    ) -> Result<usize, String> {
        let _ = self.scheduler.refresh_tools(true);
        let all_jobs = self.scheduler.db.list_all_jobs()?;
        let id_filter: Option<HashSet<&str>> = job_ids
            .filter(|v| !v.is_empty())
            .map(|v| v.iter().map(|s| s.as_str()).collect());
        let now = Utc::now().timestamp();
        let mut targets = Vec::new();

        for mut j in all_jobs {
            if let Some(ref ids) = id_filter {
                if !ids.contains(j.id.as_str()) {
                    continue;
                }
            } else if let Some(qid) = queue_id {
                if j.queue_id != qid {
                    continue;
                }
            }
            if matches!(
                j.status,
                JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
            ) {
                continue;
            }
            if j.source_path.starts_with("mock://") {
                continue;
            }
            j.probe = None;
            j.plan = None;
            if matches!(j.error_stage.as_deref(), Some("probe" | "preflight"))
                || matches!(j.status, JobStatus::NeedsAttention | JobStatus::Failed)
            {
                j.error_stage = None;
                j.error_message = None;
                j.status = JobStatus::Listed;
            }
            j.status_reason = Some("Computing media stats…".to_string());
            j.updated_at = now;
            self.scheduler.db.upsert_job(&j)?;
            targets.push(j);
        }

        if !targets.is_empty() {
            self.scheduler.emit_snapshot_changed();
        }
        Ok(enqueue_background_probes(
            self.scheduler.clone(),
            targets,
            0,
        ))
    }

    pub fn reload_ffprobe_for_job(&self, job_id: &str) -> Result<(), String> {
        let _ = self.scheduler.refresh_tools(true);
        let Some(mut job) = self.scheduler.db.get_job(job_id)? else {
            return Err("Job not found.".to_string());
        };
        if job.source_path.starts_with("mock://") {
            return Err("Cannot probe synthetic mock video.".to_string());
        }
        let (_, ffprobe_opt) = self.tool_paths();
        let ffprobe_bin = ffprobe_opt.ok_or_else(|| "ffprobe is not configured.".to_string())?;
        let probe = probe_file(&ffprobe_bin, Path::new(&job.source_path))?;
        job.probe = Some(probe);
        job.error_stage = None;
        job.error_message = None;
        job.updated_at = Utc::now().timestamp();
        self.scheduler.db.upsert_job(&job)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn reload_ffprobe_for_tab(&self, queue_id: &str) -> Result<(usize, usize), String> {
        use rayon::prelude::*;

        let _ = self.scheduler.refresh_tools(true);
        let (_, ffprobe_opt) = self.tool_paths();
        let ffprobe_bin = ffprobe_opt.ok_or_else(|| "ffprobe is not configured.".to_string())?;
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let real_jobs: Vec<JobRecord> = jobs
            .into_iter()
            .filter(|j| !j.source_path.starts_with("mock://"))
            .collect();
        if real_jobs.is_empty() {
            return Err(
                "No real local videos in this tab to probe (synthetic mock clips are skipped)."
                    .to_string(),
            );
        }
        let now = Utc::now().timestamp();
        let results: Vec<Result<JobRecord, ()>> = real_jobs
            .into_par_iter()
            .map(|mut job| match probe_file(&ffprobe_bin, Path::new(&job.source_path)) {
                Ok(probe) => {
                    job.plan = Some(build_track_plan(
                        Path::new(&job.source_path),
                        &probe,
                        &job.recipe,
                        &job.compat_overrides,
                    ));
                    job.probe = Some(probe);
                    job.error_stage = None;
                    job.error_message = None;
                    job.updated_at = now;
                    Ok(job)
                }
                Err(_) => Err(()),
            })
            .collect();
        let mut updated = Vec::new();
        let mut failed = 0usize;
        for r in results {
            match r {
                Ok(j) => updated.push(j),
                Err(()) => failed += 1,
            }
        }
        let ok_count = updated.len();
        if !updated.is_empty() {
            self.scheduler.db.upsert_jobs_batch(&updated)?;
            self.scheduler.emit_snapshot_changed();
        }
        Ok((ok_count, failed))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_import_scan_sync<F>(
        &self,
        queue_id: &str,
        paths: &[PathBuf],
        recursive: Option<bool>,
        destination_root_override: Option<&str>,
        defer_probe: Option<bool>,
        on_progress: F,
    ) -> Result<ImportScanResult, String>
    where
        F: FnMut(ImportScanProgress),
    {
        let queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let existing_jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (_, ffprobe_path) = self.tool_paths();
        let rec = recursive.unwrap_or(queue.recursive_import);
        let fast_defer = defer_probe.unwrap_or(queue.tab_type != TabType::Encode);
        self.with_import_control(queue_id, |cancel| {
            Ok(scan_import_paths_with_progress(
                ffprobe_path.as_deref(),
                &queue,
                &existing_jobs,
                paths,
                rec,
                destination_root_override,
                cancel,
                fast_defer,
                on_progress,
            ))
        })
    }

    fn with_import_control<T>(
        &self,
        queue_id: &str,
        run: impl FnOnce(&Arc<AtomicBool>) -> Result<T, String>,
    ) -> Result<T, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut scans = self.active_scans.lock().map_err(|e| e.to_string())?;
            if scans.contains_key(queue_id) {
                return Err("This tab is already importing files.".into());
            }
            scans.insert(queue_id.into(), cancel.clone());
        }
        let result = run(&cancel);
        self.active_scans.lock().map_err(|e| e.to_string())?.remove(queue_id);
        result
    }

    /// Stop only the import belonging to this tab. Stop All uses cancel_import_scan.
    pub fn cancel_tab_import(&self, queue_id: &str) -> bool {
        if let Ok(scans) = self.active_scans.lock() {
            if let Some(cancel) = scans.get(queue_id) {
                cancel.store(true, Ordering::Relaxed);
                return true;
            }
        }
        false
    }

    pub fn cancel_import_scan(&self) {
        if let Ok(map) = self.active_scans.lock() {
            for flag in map.values() {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Commits a staged import list into SQLite as `Listed` jobs and kicks off background probing
    /// for any deferred items.
    pub fn commit_staged_import(
        &self,
        queue_id: &str,
        destination_root: &str,
        recipe: EncodeRecipe,
        items: Vec<CommitImportItem>,
    ) -> Result<Vec<JobRecord>, String> {
        self.commit_staged_import_with_progress(queue_id, destination_root, recipe, items, |_| {})
    }

    pub fn commit_staged_import_with_progress<F>(
        &self,
        queue_id: &str,
        destination_root: &str,
        recipe: EncodeRecipe,
        items: Vec<CommitImportItem>,
        mut on_progress: F,
    ) -> Result<Vec<JobRecord>, String>
    where
        F: FnMut(ImportScanProgress),
    {
        self.with_import_control(queue_id, |cancel| {
            self.prepare_staged_import_with_progress(
                queue_id,
                destination_root,
                recipe,
                items,
                cancel,
                &mut on_progress,
            )
        })
    }

    #[allow(dead_code)]
    fn prepare_staged_import(
        &self,
        queue_id: &str,
        destination_root: &str,
        recipe: EncodeRecipe,
        items: Vec<CommitImportItem>,
        cancel: &AtomicBool,
    ) -> Result<Vec<JobRecord>, String> {
        self.prepare_staged_import_with_progress(
            queue_id,
            destination_root,
            recipe,
            items,
            cancel,
            &mut |_| {},
        )
    }

    fn prepare_staged_import_with_progress<F>(
        &self,
        queue_id: &str,
        destination_root: &str,
        mut recipe: EncodeRecipe,
        items: Vec<CommitImportItem>,
        cancel: &AtomicBool,
        on_progress: &mut F,
    ) -> Result<Vec<JobRecord>, String>
    where
        F: FnMut(ImportScanProgress),
    {
        if recipe.family == PresetFamily::Archive {
            let (min_crf, max_crf) = recipe.codec.crf_range();
            recipe.crf = recipe.crf.clamp(min_crf, max_crf);
        }
        let queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;

        let mut reserved = self.scheduler.db.list_all_destination_paths()?;
        let mut reserved_prefixes = HashMap::new();
        let mut dest_vol_cache: HashMap<PathBuf, Option<String>> = HashMap::new();
        let mut next_pos = self.scheduler.db.next_job_position(queue_id)?;
        let batch_id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        let dest_root_path = PathBuf::from(destination_root);
        let total = items.len();
        let mut added = Vec::with_capacity(total);
        let mut last_emit = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_millis(200))
            .unwrap_or_else(std::time::Instant::now);

        for (idx, it) in items.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err("Import canceled.".into());
            }
            let src_path = PathBuf::from(&it.source_path);
            if idx == 0 || last_emit.elapsed() >= std::time::Duration::from_millis(100) {
                let fname = src_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&it.source_path)
                    .to_string();
                on_progress(ImportScanProgress {
                    phase: "fingerprinting".to_string(),
                    discovered: total,
                    probed: idx + 1,
                    total,
                    current_file: fname,
                });
                last_emit = std::time::Instant::now();
            }
            let fp = Some(crate::capture_file_identity_with_hash_cache(
                &self.scheduler.db,
                &src_path,
                Some(cancel),
                None,
            )?);
            let final_dest = resolve_destination_path_with_reserved_prefix(
                &src_path,
                Path::new(&it.source_rel_path),
                &dest_root_path,
                &recipe,
                &queue.output_config,
                &mut reserved,
                Some(&mut reserved_prefixes),
            )?;
            let dest_parent = final_dest.parent().unwrap_or(&dest_root_path).to_path_buf();
            let dest_vol_id = dest_vol_cache
                .entry(dest_parent)
                .or_insert_with_key(|dir| disk_space_for_path(dir).ok().map(|v| v.volume_id))
                .clone();

            let recomputed_plan = it
                .probe
                .as_ref()
                .map(|pr| build_track_plan(&src_path, pr, &recipe, &CompatOverrides::default()))
                .or(it.plan);

            let (status, status_reason, error_stage, error_message) =
                if let Some(err) = it.unreadable_error {
                    (
                        JobStatus::NeedsAttention,
                        None,
                        Some("probe".to_string()),
                        Some(err),
                    )
                } else if let Some(ref pl) = recomputed_plan {
                    if pl.is_ready {
                        (JobStatus::Listed, None, None, None)
                    } else {
                        (
                            JobStatus::NeedsAttention,
                            None,
                            Some("planning".to_string()),
                            pl.issues.first().map(|i| i.summary.clone()),
                        )
                    }
                } else {
                    (
                        JobStatus::Listed,
                        Some("Computing media stats…".to_string()),
                        None,
                        None,
                    )
                };

            let job = JobRecord {
                id: Uuid::new_v4().to_string(),
                queue_id: queue_id.to_string(),
                batch_id: batch_id.clone(),
                position: next_pos,
                source_path: it.source_path,
                source_rel_path: it.source_rel_path,
                source_root: it.source_root,
                source_fingerprint: fp,
                destination_path: final_dest.to_string_lossy().to_string(),
                dest_volume_id: dest_vol_id,
                output_mode: queue.output_config.mode,
                replace_behavior: queue.output_config.replace_behavior,
                staged_path: None,
                staged_bytes: None,
                recipe: recipe.clone(),
                compat_overrides: CompatOverrides::default(),
                status,
                status_reason,
                probe: it.probe,
                original_probe: None,
                original_source_path: None,
                plan: recomputed_plan,
                input_bytes: it.input_bytes,
                output_bytes: None,
                output_fingerprint: None,
                error_stage,
                error_message,
                diagnostics: None,
                cleanup_policy: queue.cleanup_policy,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: queue.min_savings_enabled,
                min_savings_pct: queue.min_savings_pct,
                min_savings_mb: queue.min_savings_mb,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: now,
                updated_at: now,
                completed_at: None,
            };
            next_pos += 1;
            added.push(job);
        }

        // A failed identity check on the last file must not leave an invisible
        // committed prefix. Publish the prepared rows in one SQLite transaction.
        if cancel.load(Ordering::Relaxed) {
            return Err("Import canceled.".into());
        }
        if !added.is_empty() {
            on_progress(ImportScanProgress {
                phase: "saving".to_string(),
                discovered: total,
                probed: total,
                total,
                current_file: String::new(),
            });
            let mut current = self.scheduler.db.get_queue(queue_id)?
                .ok_or_else(|| "The destination tab was closed.".to_string())?;
            if current.destination_root.is_none() {
                current.destination_root = Some(destination_root.to_string());
                self.scheduler.db.upsert_queue(&current)?;
            }
            self.scheduler.db.upsert_jobs_batch(&added)?;
            let mut meta_map: HashMap<String, TabWorkspaceMeta> = self
                .scheduler
                .db
                .get_workspace_json("ws_tab_meta")
                .unwrap_or_default();
            let entry = meta_map.entry(queue_id.to_string()).or_default();
            if entry.resource_source.is_none() {
                let inferred_src = added
                    .first()
                    .and_then(|j| j.source_root.clone())
                    .or_else(|| {
                        added.first().and_then(|j| {
                            Path::new(&j.source_path)
                                .parent()
                                .map(|p| p.to_string_lossy().to_string())
                        })
                    });
                entry.resource_source = inferred_src;
                if let Err(e) = self
                    .scheduler
                    .db
                    .set_workspace_json("ws_tab_meta", &meta_map)
                {
                    eprintln!("[import_probe] failed to save ws_tab_meta after inferring resource source: {e}");
                }
            }
        }

        self.scheduler.wake_scheduler();
        self.scheduler.emit_snapshot_changed();

        enqueue_background_probes(self.scheduler.clone(), added.clone(), 0);
        Ok(added)
    }

    pub fn import_real_paths_to_tab(
        &self,
        queue_id: &str,
        paths: &[PathBuf],
    ) -> Result<ImportRealReport, String> {
        self.import_real_paths_to_tab_with_progress(queue_id, paths, None, None)
    }

    pub fn import_real_paths_to_tab_with_progress(
        &self,
        queue_id: &str,
        paths: &[PathBuf],
        progress: Option<Arc<Mutex<ImportProgressSnapshot>>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<ImportRealReport, String> {
        use rayon::prelude::*;

        let is_canceled = || {
            cancel
                .as_ref()
                .map(|c| c.load(Ordering::Relaxed))
                .unwrap_or(false)
        };

        let started = std::time::Instant::now();
        let queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Tab not found".to_string())?;
        if paths.is_empty() {
            return Err("No files or folders selected.".to_string());
        }

        let existing_rows = self.scheduler.db.list_job_rows_for_queue(queue_id)?;
        let mut existing_paths: HashSet<String> = existing_rows
            .iter()
            .map(|r| r.source_path.to_ascii_lowercase())
            .collect();

        let single_root_dir = if paths.len() == 1 && paths[0].is_dir() {
            Some(paths[0].clone())
        } else {
            None
        };

        let source_label = if let Some(ref dir) = single_root_dir {
            dir.to_string_lossy().to_string()
        } else if paths.len() == 1 {
            paths[0].to_string_lossy().to_string()
        } else {
            format!("{} local files", paths.len())
        };

        if let Some(ref prog) = progress {
            if let Ok(mut p) = prog.lock() {
                p.queue_id = queue_id.to_string();
                p.source_label = source_label.clone();
                p.phase = ImportPhase::ScanningFiles;
                p.dirs_scanned = 0;
                p.files_found = 0;
                p.skipped_existing = 0;
                p.hashed_done = 0;
                p.hashed_total = 0;
                p.probed_done = 0;
                p.probed_total = 0;
                p.current_item = source_label.clone();
                p.canceled = false;
            }
        }

        let mut dir_mtimes: Vec<(String, i64)> = Vec::new();
        let mut candidates: Vec<(PathBuf, Option<PathBuf>, u64)> = Vec::new();
        let mut skipped_existing = 0usize;
        let mut scanned_dirs = 0usize;

        'walk: for input in paths {
            if is_canceled() {
                break 'walk;
            }
            if input.is_dir() {
                let root = input.clone();
                let mut stack = vec![root.clone()];
                while let Some(dir) = stack.pop() {
                    if is_canceled() {
                        break 'walk;
                    }
                    scanned_dirs += 1;
                    let dir_key = dir.to_string_lossy().to_string();
                    let dir_rel = dir
                        .strip_prefix(&root)
                        .ok()
                        .map(|p| p.to_string_lossy().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            dir.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&dir_key)
                                .to_string()
                        });
                    if let Some(ref prog) = progress {
                        if let Ok(mut p) = prog.lock() {
                            p.dirs_scanned = scanned_dirs;
                            p.files_found = candidates.len();
                            p.skipped_existing = skipped_existing;
                            p.current_item = dir_rel;
                        }
                    }
                    let dir_mtime = std::fs::metadata(&dir)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos() as i64)
                        .unwrap_or(0);
                    dir_mtimes.push((dir_key, dir_mtime));

                    let Ok(entries) = std::fs::read_dir(&dir) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        if is_canceled() {
                            break 'walk;
                        }
                        let p = entry.path();
                        let Ok(meta) = std::fs::symlink_metadata(&p) else {
                            continue;
                        };
                        if meta.file_type().is_symlink() {
                            continue;
                        }
                        if meta.is_dir() {
                            if queue.recursive_import
                                && !crate::scanner::is_app_staging_or_partial(&p)
                            {
                                stack.push(p);
                            }
                        } else if meta.is_file() && crate::planner::is_video_hint_ext(&p) {
                            let key = p.to_string_lossy().to_ascii_lowercase();
                            if existing_paths.insert(key) {
                                candidates.push((p, Some(root.clone()), meta.len()));
                                if candidates.len().is_multiple_of(16) {
                                    if let Some(ref prog) = progress {
                                        if let Ok(mut pr) = prog.lock() {
                                            pr.files_found = candidates.len();
                                            pr.skipped_existing = skipped_existing;
                                        }
                                    }
                                }
                            } else {
                                skipped_existing += 1;
                            }
                        }
                    }
                }
            } else if input.is_file() {
                if let Ok(meta) = std::fs::metadata(input) {
                    let key = input.to_string_lossy().to_ascii_lowercase();
                    if existing_paths.insert(key) {
                        candidates.push((
                            input.clone(),
                            input.parent().map(Path::to_path_buf),
                            meta.len(),
                        ));
                    } else {
                        skipped_existing += 1;
                    }
                }
            }
        }

        if is_canceled() {
            if let Some(ref prog) = progress {
                if let Ok(mut p) = prog.lock() {
                    p.canceled = true;
                }
            }
            return Ok(ImportRealReport {
                added: 0,
                skipped_existing,
                probed: 0,
                scanned_dirs,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                source_label,
                canceled: true,
            });
        }

        candidates.sort_by(|a, b| a.0.cmp(&b.0));
        let total_candidates = candidates.len();

        if let Some(ref prog) = progress {
            if let Ok(mut p) = prog.lock() {
                p.phase = ImportPhase::QuickHashing;
                p.dirs_scanned = scanned_dirs;
                p.files_found = total_candidates;
                p.skipped_existing = skipped_existing;
                p.hashed_done = 0;
                p.hashed_total = total_candidates;
                p.probed_done = 0;
                p.probed_total = total_candidates;
                p.current_item = if total_candidates > 0 {
                    "Starting quick hashing…".to_string()
                } else {
                    "No new videos found".to_string()
                };
            }
        }

        let hashed_done_counter = Arc::new(AtomicUsize::new(0));
        let progress_for_hash = progress.clone();
        let cancel_for_hash = cancel.clone();
        let fingerprint_error = Arc::new(Mutex::new(None::<String>));
        let fingerprint_error_for_hash = fingerprint_error.clone();

        let hashed_candidates: Vec<(usize, PathBuf, Option<PathBuf>, u64, SourceFingerprint)> =
            candidates
                .into_par_iter()
                .enumerate()
                .filter_map(|(idx, (path, root_opt, size_bytes))| {
                    if cancel_for_hash
                        .as_ref()
                        .map(|c| c.load(Ordering::Relaxed))
                        .unwrap_or(false)
                    {
                        return None;
                    }
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("video")
                        .to_string();
                    let source_fingerprint = match crate::capture_file_identity_with_hash_cache(
                        &self.scheduler.db,
                        &path,
                        cancel_for_hash.as_deref(),
                        None,
                    ) {
                        Ok(fingerprint) => fingerprint,
                        Err(error) => {
                            if let Ok(mut prior) = fingerprint_error_for_hash.lock() {
                                prior.get_or_insert(error);
                            }
                            return None;
                        }
                    };
                    let done = hashed_done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(ref prog) = progress_for_hash {
                        if let Ok(mut p) = prog.lock() {
                            p.hashed_done = done;
                            p.current_item = fname;
                        }
                    }
                    Some((idx, path, root_opt, size_bytes, source_fingerprint))
                })
                .collect();
        if is_canceled() {
            if let Some(ref prog) = progress {
                if let Ok(mut p) = prog.lock() {
                    p.canceled = true;
                }
            }
            return Ok(ImportRealReport {
                added: 0,
                skipped_existing,
                probed: 0,
                scanned_dirs,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                source_label,
                canceled: true,
            });
        }
        if let Some(error) = fingerprint_error
            .lock()
            .ok()
            .and_then(|mut error| error.take())
        {
            return Err(error);
        }

        if let Some(ref prog) = progress {
            if let Ok(mut p) = prog.lock() {
                p.phase = ImportPhase::ProbingMetadata;
                p.hashed_done = total_candidates;
                p.probed_done = 0;
                p.probed_total = total_candidates;
                p.current_item = if total_candidates > 0 {
                    "Starting ffprobe workers…".to_string()
                } else {
                    "No new videos found".to_string()
                };
            }
        }

        let (_, ffprobe_path) = self.tool_paths();
        let base_pos = self.scheduler.db.next_job_position(queue_id)?;
        let now = Utc::now().timestamp();
        let batch_id = Uuid::new_v4().to_string();
        let probed_done_counter = Arc::new(AtomicUsize::new(0));
        let progress_for_probe = progress.clone();
        let cancel_for_probe = cancel.clone();

        let probed_results: Vec<(JobRecord, bool)> = hashed_candidates
            .into_par_iter()
            .filter_map(|(idx, path, root_opt, size_bytes, source_fingerprint)| {
                if cancel_for_probe
                    .as_ref()
                    .map(|c| c.load(Ordering::Relaxed))
                    .unwrap_or(false)
                {
                    return None;
                }
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("video")
                    .to_string();
                let rel = root_opt
                    .as_deref()
                    .and_then(|r| path.strip_prefix(r).ok())
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| fname.clone());
                let probe = ffprobe_path
                    .as_deref()
                    .and_then(|fp| probe_file(fp, &path).ok());
                let did_probe = probe.is_some();
                let plan = probe.as_ref().map(|pr| {
                    build_track_plan(&path, pr, &queue.recipe, &CompatOverrides::default())
                });
                let done = probed_done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(ref prog) = progress_for_probe {
                    if let Ok(mut p) = prog.lock() {
                        p.probed_done = done;
                        p.current_item = fname;
                    }
                }
                let dest_root = queue
                    .destination_root
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        path.parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf()
                    });
                let mut local_reserved = HashSet::new();
                let computed_dest = resolve_destination_path_with_config(
                    &path,
                    Path::new(&rel),
                    &dest_root,
                    &queue.recipe,
                    &queue.output_config,
                    &mut local_reserved,
                )
                .unwrap_or_else(|_| {
                    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
                    dest_root.join(format!(
                        "{stem}.{}.{}",
                        queue.recipe.filename_tag(),
                        queue.recipe.container.ext()
                    ))
                });
                let job = JobRecord {
                    id: Uuid::new_v4().to_string(),
                    queue_id: queue_id.to_string(),
                    batch_id: batch_id.clone(),
                    position: base_pos + idx as i64,
                    source_path: path.to_string_lossy().to_string(),
                    source_rel_path: rel,
                    source_root: root_opt.as_ref().map(|r| r.to_string_lossy().to_string()),
                    source_fingerprint: Some(source_fingerprint),
                    destination_path: computed_dest.to_string_lossy().to_string(),
                    dest_volume_id: None,
                    output_mode: queue.output_config.mode,
                    replace_behavior: queue.output_config.replace_behavior,
                    staged_path: None,
                    staged_bytes: None,
                    recipe: queue.recipe.clone(),
                    compat_overrides: CompatOverrides::default(),
                    status: JobStatus::Listed,
                    status_reason: None,
                    probe,
                    original_probe: None,
                    original_source_path: None,
                    plan,
                    input_bytes: size_bytes,
                    output_bytes: None,
                    output_fingerprint: None,
                    error_stage: None,
                    error_message: None,
                    diagnostics: None,
                    cleanup_policy: queue.cleanup_policy,
                    cleanup_outcome: CleanupOutcome::None,
                    cleanup_error: None,
                    consent_id: None,
                    full_decode_verified: false,
                    min_savings_enabled: queue.min_savings_enabled,
                    min_savings_pct: queue.min_savings_pct,
                    min_savings_mb: queue.min_savings_mb,
                    tool_versions: None,
                    current_attempt_id: None,
                    encode_elapsed_secs: None,
                    created_at: now,
                    updated_at: now,
                    completed_at: None,
                };
                Some((job, did_probe))
            })
            .collect();
        if is_canceled() {
            if let Some(ref prog) = progress {
                if let Ok(mut p) = prog.lock() {
                    p.canceled = true;
                }
            }
            return Ok(ImportRealReport {
                added: 0,
                skipped_existing,
                probed: 0,
                scanned_dirs,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                source_label,
                canceled: true,
            });
        }

        let probed_count = probed_results.iter().filter(|(_, ok)| *ok).count();
        let new_jobs: Vec<JobRecord> = probed_results.into_iter().map(|(j, _)| j).collect();
        let added_count = new_jobs.len();

        if let Some(ref prog) = progress {
            if let Ok(mut p) = prog.lock() {
                p.phase = ImportPhase::SavingCatalog;
                p.probed_done = total_candidates;
                p.current_item = format!("Saving {} video(s) to catalog…", added_count);
            }
        }

        if !new_jobs.is_empty() {
            self.scheduler.db.upsert_jobs_batch(&new_jobs)?;
        }
        if !dir_mtimes.is_empty() {
            if let Err(e) = self
                .scheduler
                .db
                .upsert_dir_scan_cache(queue_id, &dir_mtimes)
            {
                eprintln!("[import_probe] failed to update dir scan cache for queue {queue_id}: {e}");
            }
        }

        let mut meta_map: HashMap<String, TabWorkspaceMeta> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_meta")
            .unwrap_or_default();
        let entry = meta_map.entry(queue_id.to_string()).or_default();
        if single_root_dir.is_some()
            || entry.resource_source.is_none()
            || entry
                .resource_source
                .as_deref()
                .map(|s| s.starts_with("mock://"))
                .unwrap_or(false)
        {
            entry.resource_source = Some(source_label.clone());
        }
        if let Err(e) = self
            .scheduler
            .db
            .set_workspace_json("ws_tab_meta", &meta_map)
        {
            eprintln!("[import_probe] failed to save ws_tab_meta for queue {queue_id}: {e}");
        }
        self.scheduler.emit_snapshot_changed();

        Ok(ImportRealReport {
            added: added_count,
            skipped_existing,
            probed: probed_count,
            scanned_dirs,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            source_label,
            canceled: false,
        })
    }

    pub fn delta_rescan_tab(&self, queue_id: &str) -> Result<DeltaScanReport, String> {
        self.delta_rescan_tab_source(queue_id, None)
    }

    /// Unified folder rescan with live progress reporting, identity-based reconciliation,
    /// stale probe refresh, and background probe enqueueing for newly discovered items.
    pub fn rescan_tab_folders_with_progress(
        &self,
        queue_id: &str,
        root_path: Option<&str>,
        on_progress: impl Fn(&RescanProgressEvent) + Send + Sync,
    ) -> Result<RescanDeltaReport, String> {
        let db = &self.scheduler.db;
        let (_, ffprobe_path) = self.tool_paths();
        let t0 = std::time::Instant::now();
        let queue = db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let existing_jobs = db.list_jobs_for_queue(queue_id)?;
        let prev_dir_mtimes = db.get_tab_dir_mtimes(queue_id)?;
        let root_for_emit = root_path.map(str::to_string);
        let scoped_root = root_path
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("mock://"));
        let (dedup_roots, unavailable_roots, nested_unavailable) =
            resolve_tab_rescan_roots_with_unavailable(
                db,
                queue_id,
                &existing_jobs,
                root_path,
                queue.recursive_import,
            );
        let mut skipped_paths = SkippedPaths::from_paths(unavailable_roots);
        if dedup_roots.is_empty() {
            skipped_paths.extend(nested_unavailable);
            on_progress(&RescanProgressEvent {
                queue_id: queue_id.to_string(),
                root_path: root_for_emit,
                dirs_checked: 0,
                percent: 100,
                current_dir: String::new(),
                stage: String::new(),
                detail: String::new(),
                active: false,
            });
            return Ok(RescanDeltaReport {
                queue_id: queue_id.to_string(),
                roots_scanned: 0,
                dirs_checked: 0,
                dirs_skipped_unchanged: 0,
                added_count: 0,
                updated_count: 0,
                removed_count: 0,
                unchanged_count: existing_jobs.len(),
                elapsed_ms: t0.elapsed().as_millis() as u64,
                skipped_paths: skipped_paths.into_lossy_strings(),
            });
        }

        let mut reserved_dests: HashSet<String> = HashSet::new();
        let dest_root = queue
            .destination_root
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| dedup_roots[0].clone());
        let recipe = queue.recipe.clone();
        let mut next_pos = db.next_job_position(queue_id)?;
        let batch_id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        let mut next_dir_mtimes: HashMap<String, i64> = HashMap::new();
        if scoped_root.is_some() {
            for (dir, mtime) in &prev_dir_mtimes {
                if !dedup_roots.iter().any(|r| Path::new(dir).starts_with(r)) {
                    next_dir_mtimes.insert(dir.clone(), *mtime);
                }
            }
        }
        let mut visited_dirs = HashSet::new();
        let mut discovered_paths: Vec<PathBuf> = Vec::new();
        let mut dirs_checked = 0usize;
        let mut last_emit = std::time::Instant::now();
        let total_roots = dedup_roots.len();
        on_progress(&RescanProgressEvent {
            queue_id: queue_id.to_string(),
            root_path: root_for_emit.clone(),
            dirs_checked: 0,
            percent: 5,
            current_dir: dedup_roots[0].to_string_lossy().to_string(),
            stage: "Scanning folders".to_string(),
            detail: format!("Walking folders under {}", dedup_roots[0].to_string_lossy()),
            active: true,
        });
        for (root_idx, root) in dedup_roots.iter().enumerate() {
            if confirmed_missing_queue_root(root, &existing_jobs) {
                continue;
            }
            let mut stack = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                let dir_str = dir.to_string_lossy().to_string();
                if !visited_dirs.insert(dir_str.clone()) {
                    continue;
                }
                let dir_meta = match std::fs::metadata(&dir) {
                    Ok(m) => m,
                    Err(_) => {
                        skipped_paths.push(&dir);
                        continue;
                    }
                };
                let mtime_ns = dir_meta.modified().map(system_time_to_nanos).unwrap_or(0);
                dirs_checked += 1;
                if last_emit.elapsed().as_millis() >= 100 {
                    last_emit = std::time::Instant::now();
                    let pct = ((dirs_checked * 40)
                        / (dirs_checked + stack.len() + total_roots.saturating_sub(root_idx + 1))
                            .max(1)
                        + 5)
                        .clamp(5, 45) as u8;
                    on_progress(&RescanProgressEvent {
                        queue_id: queue_id.to_string(),
                        root_path: root_for_emit.clone(),
                        dirs_checked,
                        percent: pct,
                        current_dir: dir_str.clone(),
                        stage: "Scanning folders".to_string(),
                        detail: format!(
                            "{dirs_checked} folders · {} videos found — {dir_str}",
                            discovered_paths.len()
                        ),
                        active: true,
                    });
                }
                let entries = match std::fs::read_dir(&dir) {
                    Ok(rd) => rd,
                    Err(_) => {
                        skipped_paths.push(&dir);
                        continue;
                    }
                };
                let mut dir_had_error = false;
                for entry_res in entries {
                    let entry = match entry_res {
                        Ok(e) => e,
                        Err(_) => {
                            dir_had_error = true;
                            skipped_paths.push(&dir);
                            continue;
                        }
                    };
                    let path = entry.path();
                    let ft = match entry.file_type() {
                        Ok(ft) => ft,
                        Err(_) => {
                            dir_had_error = true;
                            skipped_paths.push(&path);
                            continue;
                        }
                    };
                    if ft.is_dir() && !ft.is_symlink() {
                        if should_descend_rescan_dir(&path, queue.recursive_import) {
                            stack.push(path);
                        }
                    } else if ft.is_file() && crate::planner::is_video_hint_ext(&path) {
                        if entry.metadata().is_ok() {
                            discovered_paths.push(path);
                        } else {
                            dir_had_error = true;
                            skipped_paths.push(&path);
                        }
                    }
                }
                if !dir_had_error {
                    next_dir_mtimes.insert(dir_str.clone(), mtime_ns);
                }
            }
        }
        collect_unvisited_nested_unavailable_roots(
            &nested_unavailable,
            &visited_dirs,
            queue.recursive_import,
            &mut skipped_paths,
        );
        discovered_paths.sort();
        discovered_paths.dedup();

        let reconcile_last_emit = Mutex::new((std::time::Instant::now(), String::new()));
        let reconcile_status = |st: &crate::RescanIdentityProgress| {
            let should_emit = reconcile_last_emit
                .lock()
                .map(|mut state| {
                    let stage_changed = state.1 != st.stage;
                    if stage_changed
                        || state.0.elapsed().as_millis() >= 100
                        || st.files_done >= st.files_total
                    {
                        state.0 = std::time::Instant::now();
                        state.1 = st.stage.to_string();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if should_emit {
                let frac_pct = if st.bytes_total > 0 {
                    (st.bytes_done.saturating_mul(47)) / st.bytes_total
                } else {
                    (st.files_done as u64).saturating_mul(47) / (st.files_total.max(1) as u64)
                };
                let pct = (45 + frac_pct).clamp(45, 92) as u8;
                on_progress(&RescanProgressEvent {
                    queue_id: queue_id.to_string(),
                    root_path: root_for_emit.clone(),
                    dirs_checked,
                    percent: pct,
                    current_dir: st.detail.clone(),
                    stage: st.stage.to_string(),
                    detail: st.detail.clone(),
                    active: true,
                });
            }
        };
        let identity_report = crate::queue_rescan::reconcile_queue_rescan_identities_with_skips(
            db,
            queue_id,
            &dedup_roots,
            &discovered_paths,
            None,
            None,
            Some(&reconcile_status),
            skipped_paths.as_slice(),
        )?;
        skipped_paths.extend_refs(identity_report.skipped_paths.iter());
        reserved_dests.extend(
            existing_jobs
                .iter()
                .filter(|j| !identity_report.pruned_missing_job_ids.contains(&j.id))
                .map(|j| j.destination_path.to_ascii_lowercase()),
        );
        let mut to_upsert = Vec::new();
        for path in &discovered_paths {
            let path_str = path.to_string_lossy().to_string();
            let identity_key = crate::catalog::normalize_display_path(path);
            if identity_report.suppress_new_import_paths.contains(&identity_key)
                || identity_report.ambiguous_paths.contains(&identity_key)
            {
                continue;
            }
            let Some(fingerprint) = identity_report
                .fingerprints_by_path
                .get(&identity_key)
                .cloned()
            else {
                skipped_paths.push(path);
                continue;
            };
            let meta = match std::fs::metadata(path) {
                Ok(m) => m,
                Err(_) => {
                    skipped_paths.push(path);
                    continue;
                }
            };
            let file_size = meta.len();
            let root = dedup_roots
                .iter()
                .filter(|r| path.starts_with(r))
                .max_by_key(|r| r.components().count())
                .unwrap_or(&dedup_roots[0]);
            let rel = path
                .strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .to_string();
            let final_dest = resolve_destination_path_with_config(
                path,
                Path::new(&rel),
                &dest_root,
                &recipe,
                &queue.output_config,
                &mut reserved_dests,
            )
            .unwrap_or_else(|_| dest_root.join(&rel));
            let dest_vol_id = disk_space_for_path(final_dest.parent().unwrap_or(&dest_root))
                .ok()
                .map(|v| v.volume_id);
            let pos = next_pos;
            next_pos += 1;
            let job_id = Uuid::new_v4().to_string();
            to_upsert.push(JobRecord {
                id: job_id,
                queue_id: queue_id.to_string(),
                batch_id: batch_id.clone(),
                position: pos,
                source_path: path_str,
                source_rel_path: rel,
                source_root: Some(root.to_string_lossy().to_string()),
                source_fingerprint: Some(fingerprint),
                output_fingerprint: None,
                destination_path: final_dest.to_string_lossy().to_string(),
                dest_volume_id: dest_vol_id,
                output_mode: queue.output_config.mode,
                replace_behavior: queue.output_config.replace_behavior,
                staged_path: None,
                staged_bytes: None,
                recipe: recipe.clone(),
                compat_overrides: CompatOverrides::default(),
                status: JobStatus::Listed,
                status_reason: Some("Computing media stats…".to_string()),
                probe: None,
                original_probe: None,
                original_source_path: None,
                plan: None,
                input_bytes: file_size,
                output_bytes: None,
                error_stage: None,
                error_message: None,
                diagnostics: None,
                cleanup_policy: queue.cleanup_policy,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: queue.min_savings_enabled,
                min_savings_pct: queue.min_savings_pct,
                min_savings_mb: queue.min_savings_mb,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: now,
                updated_at: now,
                completed_at: None,
            });
        }
        if !to_upsert.is_empty() {
            on_progress(&RescanProgressEvent {
                queue_id: queue_id.to_string(),
                root_path: root_for_emit.clone(),
                dirs_checked,
                percent: 94,
                current_dir: format!("Saving {} new or changed video(s)…", to_upsert.len()),
                stage: "Updating library".to_string(),
                detail: format!("Saving {} new or changed video(s) to queue…", to_upsert.len()),
                active: true,
            });
            db.upsert_jobs_batch(&to_upsert)?;
        }
        let mut reprobed_stale = 0usize;
        if !identity_report.stale_probe_job_ids.is_empty() {
            if let Some(fp) = ffprobe_path.as_deref() {
                let mut refreshed = Vec::new();
                let stale_total = identity_report.stale_probe_job_ids.len();
                for (stale_idx, jid) in identity_report.stale_probe_job_ids.iter().enumerate() {
                    if let Ok(Some(mut j)) = db.get_job(jid) {
                        let p = Path::new(&j.source_path);
                        if !j.source_path.starts_with("mock://") && p.is_file() {
                            let fname = p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&j.source_path);
                            let pct =
                                (95 + ((stale_idx * 4) / stale_total.max(1))).clamp(95, 99) as u8;
                            on_progress(&RescanProgressEvent {
                                queue_id: queue_id.to_string(),
                                root_path: root_for_emit.clone(),
                                dirs_checked,
                                percent: pct,
                                current_dir: format!(
                                    "Probing {fname} ({}/{stale_total})",
                                    stale_idx + 1
                                ),
                                stage: "Probing video metadata".to_string(),
                                detail: format!(
                                    "Running ffprobe ({}/{stale_total}) · {fname}",
                                    stale_idx + 1
                                ),
                                active: true,
                            });
                            match probe_file_with_cancel(fp, p, None) {
                                Ok(pr) => {
                                    let pl = build_track_plan(p, &pr, &j.recipe, &j.compat_overrides);
                                    if j.status != JobStatus::Completed {
                                        if let Ok(meta) = std::fs::metadata(p) {
                                            j.input_bytes = meta.len();
                                        }
                                    }
                                    j.probe = Some(pr);
                                    j.plan = Some(pl);
                                    j.error_stage = None;
                                    j.error_message = None;
                                    j.updated_at = now;
                                    refreshed.push(j);
                                }
                                Err(err) => {
                                    if j.status != JobStatus::Completed {
                                        j.status = JobStatus::NeedsAttention;
                                        j.error_stage = Some("probe".to_string());
                                        j.error_message = Some(err);
                                        j.updated_at = now;
                                        refreshed.push(j);
                                    }
                                }
                            }
                        }
                    }
                }
                reprobed_stale = refreshed.len();
                if !refreshed.is_empty() {
                    db.upsert_jobs_batch(&refreshed)?;
                }
            }
        }
        db.replace_tab_dir_mtimes(queue_id, &next_dir_mtimes)?;
        on_progress(&RescanProgressEvent {
            queue_id: queue_id.to_string(),
            root_path: root_for_emit,
            dirs_checked,
            percent: 100,
            current_dir: String::new(),
            stage: String::new(),
            detail: String::new(),
            active: false,
        });
        let added_count = to_upsert.len();
        let updated_count = identity_report.updated_count + reprobed_stale;
        let removed_count = identity_report.pruned_missing_job_ids.len();
        let unchanged_count = discovered_paths
            .len()
            .saturating_sub(added_count)
            .saturating_add(identity_report.preserved_missing_job_ids.len());
        let report = RescanDeltaReport {
            queue_id: queue_id.to_string(),
            roots_scanned: dedup_roots.len(),
            dirs_checked,
            dirs_skipped_unchanged: 0,
            added_count,
            updated_count,
            removed_count,
            unchanged_count,
            elapsed_ms: t0.elapsed().as_millis() as u64,
            skipped_paths: skipped_paths.into_lossy_strings(),
        };
        if report.added_count > 0 || report.updated_count > 0 {
            if let Ok(queue_jobs) = db.list_jobs_for_queue(queue_id) {
                enqueue_background_probes(self.scheduler.clone(), queue_jobs, 0);
            }
        }
        if report.added_count > 0 || report.updated_count > 0 || report.removed_count > 0 {
            self.scheduler.emit_snapshot_changed();
        }
        Ok(report)
    }

    pub fn remove_tab_source(
        &self,
        queue_id: &str,
        source_path: &str,
        kind: &str,
    ) -> Result<usize, String> {
        let target = source_path.trim();
        let is_folder = kind == "folder";
        if target.is_empty() {
            return Ok(0);
        }
        let db = &self.scheduler.db;
        let existing_jobs = db.list_jobs_for_queue(queue_id)?;
        let target_p = Path::new(target);
        let mut to_remove_ids: Vec<String> = Vec::new();
        let mut remaining_roots: Vec<String> = Vec::new();
        for j in &existing_jobs {
            let matches_target = if is_folder {
                j.source_root.as_deref().map(str::trim) == Some(target)
                    || Path::new(&j.source_path).starts_with(target_p)
            } else {
                j.source_path == target
            };
            let is_busy = matches!(
                j.status,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            );
            if matches_target && !is_busy {
                to_remove_ids.push(j.id.clone());
            } else if let Some(ref sr) = j.source_root {
                let s = sr.trim();
                if !s.is_empty() && !remaining_roots.iter().any(|r| r == s) {
                    remaining_roots.push(s.to_string());
                }
            }
        }
        if to_remove_ids.is_empty() {
            return Ok(0);
        }
        db.delete_jobs_batch(&to_remove_ids)?;
        if is_folder {
            if let Ok(prev_mtimes) = db.get_tab_dir_mtimes(queue_id) {
                let kept: HashMap<String, i64> = prev_mtimes
                    .into_iter()
                    .filter(|(dir_str, _)| !Path::new(dir_str).starts_with(target_p))
                    .collect();
                if let Err(e) = db.replace_tab_dir_mtimes(queue_id, &kept) {
                    eprintln!("[import_probe] failed to update dir mtimes after removing source from queue {queue_id}: {e}");
                }
            }
        }
        if let Ok(mut meta_map) =
            db.get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta")
        {
            if let Some(m) = meta_map.get_mut(queue_id) {
                if m.resource_source.as_deref().map(str::trim) == Some(target) {
                    m.resource_source = remaining_roots.into_iter().next();
                    if let Err(e) = db.set_workspace_json("ws_tab_meta", &meta_map) {
                        eprintln!("[import_probe] failed to save ws_tab_meta after removing source from queue {queue_id}: {e}");
                    }
                }
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok(to_remove_ids.len())
    }

    pub fn delta_rescan_tab_source(
        &self,
        queue_id: &str,
        target_source: Option<&str>,
    ) -> Result<DeltaScanReport, String> {
        let cancel = AtomicBool::new(false);
        self.delta_rescan_tab_source_with_control(queue_id, target_source, &cancel, |_| {})
    }

    pub fn delta_rescan_tab_source_with_control(
        &self,
        queue_id: &str,
        target_source: Option<&str>,
        cancel_flag: &AtomicBool,
        on_progress: impl Fn(&RescanProgressEvent) + Send + Sync,
    ) -> Result<DeltaScanReport, String> {
        let started = std::time::Instant::now();
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Rescan canceled.".to_string());
        }
        let queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Tab not found".to_string())?;
        let existing_rows = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let meta_map: HashMap<String, TabWorkspaceMeta> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_meta")
            .unwrap_or_default();
        let source_str = target_source.map(str::to_string).unwrap_or_else(|| {
            meta_map
                .get(queue_id)
                .and_then(|m| m.resource_source.clone())
                .unwrap_or_default()
        });

        let (dedup_roots, unavailable_roots, nested_unavailable) =
            if source_str.starts_with("mock://") {
                (Vec::new(), Vec::new(), Vec::new())
            } else {
                resolve_tab_rescan_roots_with_unavailable(
                    &self.scheduler.db,
                    queue_id,
                    &existing_rows,
                    target_source,
                    queue.recursive_import,
                )
            };
        let mut skipped_paths = SkippedPaths::from_paths(unavailable_roots);

        if dedup_roots.is_empty() && !skipped_paths.is_empty() {
            skipped_paths.extend(nested_unavailable);
            return Ok(DeltaScanReport {
                scanned_dirs: 0,
                unchanged_dirs: 0,
                added: 0,
                modified: 0,
                removed: 0,
                unchanged_files: existing_rows.len(),
                probed_files: 0,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                is_mock: false,
                preserved_missing_job_ids: existing_rows.iter().map(|j| j.id.clone()).collect(),
                skipped_paths: skipped_paths.into_lossy_strings(),
            });
        }

        if !dedup_roots.is_empty() {
            let dir_cache = self.scheduler.db.get_dir_scan_cache(queue_id)?;
            let mut existing_by_path: HashMap<String, (String, u64)> =
                HashMap::with_capacity(existing_rows.len());
            for r in &existing_rows {
                if target_source.is_some()
                    && !dedup_roots
                        .iter()
                        .any(|root| Path::new(&r.source_path).starts_with(root))
                {
                    continue;
                }
                let norm = crate::catalog::normalize_display_path(Path::new(&r.source_path));
                existing_by_path.insert(norm, (r.id.clone(), r.input_bytes));
            }

            let mut updated_dirs: Vec<(String, i64)> = Vec::new();
            let mut new_or_mod_files: Vec<(PathBuf, u64)> = Vec::new();
            let mut visited_dirs: HashSet<String> = HashSet::new();
            let mut scanned_dirs = 0usize;
            let mut unchanged_dirs = 0usize;

            for root_dir in &dedup_roots {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("Rescan canceled.".to_string());
                }
                if confirmed_missing_queue_root(root_dir, &existing_rows) {
                    scanned_dirs += 1; // The attached folder was checked and is gone.
                    continue;
                }
                let mut stack = vec![root_dir.clone()];
                while let Some(dir) = stack.pop() {
                    if cancel_flag.load(Ordering::Relaxed) {
                        return Err("Rescan canceled.".to_string());
                    }
                    let dir_key = dir.to_string_lossy().to_string();
                    if !visited_dirs.insert(dir_key.clone()) {
                        continue;
                    }
                    scanned_dirs += 1;
                    if scanned_dirs == 1 || scanned_dirs % 64 == 0 {
                        on_progress(&RescanProgressEvent {
                            queue_id: queue_id.to_string(),
                            root_path: Some(root_dir.to_string_lossy().to_string()),
                            dirs_checked: scanned_dirs,
                            percent: 10,
                            current_dir: dir.to_string_lossy().to_string(),
                            stage: "Scanning folders".to_string(),
                            detail: format!("{scanned_dirs} folders scanned"),
                            active: true,
                        });
                    }
                    let dir_meta = match std::fs::metadata(&dir) {
                        Ok(m) => m,
                        Err(_) => {
                            skipped_paths.push(&dir);
                            continue;
                        }
                    };
                    let dir_mtime = dir_meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos() as i64)
                        .unwrap_or(0);

                    let entries = match std::fs::read_dir(&dir) {
                        Ok(rd) => rd,
                        Err(_) => {
                            skipped_paths.push(&dir);
                            continue;
                        }
                    };
                    let mut dir_had_error = false;
                    for entry_res in entries {
                        if cancel_flag.load(Ordering::Relaxed) {
                            return Err("Rescan canceled.".to_string());
                        }
                        let entry = match entry_res {
                            Ok(e) => e,
                            Err(_) => {
                                dir_had_error = true;
                                skipped_paths.push(&dir);
                                continue;
                            }
                        };
                        let path = entry.path();
                        let meta = match std::fs::symlink_metadata(&path) {
                            Ok(m) => m,
                            Err(_) => {
                                dir_had_error = true;
                                skipped_paths.push(&path);
                                continue;
                            }
                        };
                        if meta.file_type().is_symlink() {
                            continue;
                        }
                        if meta.is_dir() {
                            if should_descend_rescan_dir(&path, queue.recursive_import) {
                                stack.push(path);
                            }
                        } else if meta.is_file() && crate::planner::is_video_hint_ext(&path) {
                            let size_bytes = meta.len();
                            new_or_mod_files.push((path, size_bytes));
                        }
                    }
                    if !dir_had_error {
                        if dir_cache.get(&dir_key).copied() == Some(dir_mtime) && dir_mtime > 0 {
                            unchanged_dirs += 1;
                        }
                        updated_dirs.push((dir_key, dir_mtime));
                    }
                }
            }
            collect_unvisited_nested_unavailable_roots(
                &nested_unavailable,
                &visited_dirs,
                queue.recursive_import,
                &mut skipped_paths,
            );
            new_or_mod_files.sort_by(|a, b| a.0.cmp(&b.0));
            new_or_mod_files.dedup_by(|a, b| a.0 == b.0);

            let discovered_paths: Vec<PathBuf> = new_or_mod_files
                .iter()
                .map(|(path, _)| path.clone())
                .collect();
            let identity_progress = |progress: &crate::queue_rescan::RescanIdentityProgress| {
                let percent = if progress.bytes_total == 0 {
                    20
                } else {
                    (15 + progress.bytes_done.saturating_mul(50) / progress.bytes_total)
                        .min(65) as u8
                };
                on_progress(&RescanProgressEvent {
                    queue_id: queue_id.to_string(),
                    root_path: dedup_roots.first().map(|p| p.to_string_lossy().to_string()),
                    dirs_checked: scanned_dirs,
                    percent,
                    current_dir: String::new(),
                    stage: progress.stage.to_string(),
                    detail: progress.detail.clone(),
                    active: true,
                });
            };
            let mut identity = crate::queue_rescan::reconcile_queue_rescan(
                &self.scheduler.db,
                queue_id,
                &dedup_roots,
                &discovered_paths,
                Some(cancel_flag),
                None,
                Some(&identity_progress),
                skipped_paths.as_slice(),
                true,
            )?;
            skipped_paths.extend_refs(identity.skipped_paths.iter());
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Rescan canceled.".to_string());
            }
            let modified_count = identity.content_changed_paths.len();
            let unchanged_files = identity.suppress_new_import_paths.len();
            new_or_mod_files.retain(|(path, _)| {
                !identity
                    .suppress_new_import_paths
                    .contains(&crate::catalog::normalize_display_path(path))
            });

            let (_, ffprobe_path) = self.tool_paths();
            on_progress(&RescanProgressEvent {
                queue_id: queue_id.to_string(),
                root_path: dedup_roots.first().map(|p| p.to_string_lossy().to_string()),
                dirs_checked: scanned_dirs,
                percent: 70,
                current_dir: String::new(),
                stage: "Probing changed videos".to_string(),
                detail: format!("{} changed videos", new_or_mod_files.len()),
                active: true,
            });
            let probed_counter = AtomicUsize::new(0);
            let probed_entries: Vec<(&PathBuf, u64, Option<ProbeResult>, Option<TrackPlan>, Option<String>)> = {
                use rayon::prelude::*;
                new_or_mod_files
                    .par_iter()
                    .map(|(path, size_bytes)| {
                        if cancel_flag.load(Ordering::Relaxed) {
                            return (path, *size_bytes, None, None, None);
                        }
                        let (probe, probe_err) = match ffprobe_path.as_deref() {
                            Some(fp) => {
                                probed_counter.fetch_add(1, Ordering::Relaxed);
                                match probe_file_with_cancel(fp, path, Some(cancel_flag)) {
                                    Ok(pr) => (Some(pr), None),
                                    Err(err) => {
                                        if cancel_flag.load(Ordering::Relaxed) {
                                            (None, None)
                                        } else {
                                            (None, Some(err))
                                        }
                                    }
                                }
                            }
                            None => (None, None),
                        };
                        let plan = probe.as_ref().map(|pr| {
                            build_track_plan(path, pr, &queue.recipe, &CompatOverrides::default())
                        });
                        (path, *size_bytes, probe, plan, probe_err)
                    })
                    .collect()
            };
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Rescan canceled.".to_string());
            }
            let probed_files = probed_counter.load(Ordering::Relaxed);
            let start_pos = self.scheduler.db.next_job_position(queue_id)?;
            let now = Utc::now().timestamp();
            let batch_id = Uuid::new_v4().to_string();
            let mut new_jobs = Vec::with_capacity(probed_entries.len());
            let mut local_reserved: HashSet<String> = existing_rows
                .iter()
                .filter(|r| !identity.pruned_missing_job_ids.contains(&r.id))
                .map(|r| r.destination_path.to_ascii_lowercase())
                .collect();

            let mut next_pos = start_pos;
            for (path, size_bytes, probe, plan, probe_err) in probed_entries {
                let root_dir = dedup_roots
                    .iter()
                    .filter(|r| path.starts_with(r))
                    .max_by_key(|r| r.components().count())
                    .unwrap_or(&dedup_roots[0]);
                let rel = path
                    .strip_prefix(root_dir)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .to_string();
                let path_key = crate::catalog::normalize_display_path(path);
                let Some(source_fingerprint) = identity
                    .fingerprints_by_path
                    .get(&path_key)
                    .cloned()
                else {
                    skipped_paths.push(path);
                    continue;
                };
                let pos = next_pos;
                next_pos += 1;
                let job_id = if identity.content_changed_paths.contains(&path_key) {
                    Uuid::new_v4().to_string()
                } else {
                    existing_by_path
                        .get(&path_key)
                        .filter(|(id, _)| !identity.pruned_missing_job_ids.contains(id))
                        .map(|(id, _)| id.clone())
                        .unwrap_or_else(|| Uuid::new_v4().to_string())
                };
                let dest_root = queue
                    .destination_root
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        path.parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf()
                    });
                let computed_dest = resolve_destination_path_with_config(
                    path,
                    Path::new(&rel),
                    &dest_root,
                    &queue.recipe,
                    &queue.output_config,
                    &mut local_reserved,
                )
                .unwrap_or_else(|_| {
                    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
                    dest_root.join(format!(
                        "{stem}.{}.{}",
                        queue.recipe.filename_tag(),
                        queue.recipe.container.ext()
                    ))
                });
                let (status, error_stage, error_message) = if let Some(err) = probe_err {
                    (JobStatus::NeedsAttention, Some("probe".to_string()), Some(err))
                } else if let Some(ref pl) = plan {
                    if pl.is_ready {
                        (JobStatus::Listed, None, None)
                    } else {
                        (
                            JobStatus::NeedsAttention,
                            Some("planning".to_string()),
                            pl.issues.first().map(|i| i.summary.clone()),
                        )
                    }
                } else {
                    (JobStatus::Listed, None, None)
                };
                new_jobs.push(JobRecord {
                    id: job_id,
                    queue_id: queue_id.to_string(),
                    batch_id: batch_id.clone(),
                    position: pos,
                    source_path: path_key.clone(),
                    source_rel_path: rel,
                    source_root: Some(crate::catalog::normalize_display_path(root_dir)),
                    source_fingerprint: Some(source_fingerprint),
                    destination_path: computed_dest.to_string_lossy().to_string(),
                    dest_volume_id: None,
                    output_mode: queue.output_config.mode,
                    replace_behavior: queue.output_config.replace_behavior,
                    staged_path: None,
                    staged_bytes: None,
                    recipe: queue.recipe.clone(),
                    compat_overrides: CompatOverrides::default(),
                    status,
                    status_reason: None,
                    probe,
                    original_probe: None,
                    original_source_path: None,
                    plan,
                    input_bytes: size_bytes,
                    output_bytes: None,
                    output_fingerprint: None,
                    error_stage,
                    error_message,
                    diagnostics: None,
                    cleanup_policy: queue.cleanup_policy,
                    cleanup_outcome: CleanupOutcome::None,
                    cleanup_error: None,
                    consent_id: None,
                    full_decode_verified: false,
                    min_savings_enabled: queue.min_savings_enabled,
                    min_savings_pct: queue.min_savings_pct,
                    min_savings_mb: queue.min_savings_mb,
                    tool_versions: None,
                    current_attempt_id: None,
                    encode_elapsed_secs: None,
                    created_at: now,
                    updated_at: now,
                    completed_at: None,
                });
            }
            let added_count = new_jobs.len().saturating_sub(modified_count);
            let mut refreshed_jobs = Vec::new();
            if !identity.stale_probe_job_ids.is_empty() {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("Rescan canceled.".to_string());
                }
                on_progress(&RescanProgressEvent {
                    queue_id: queue_id.to_string(),
                    root_path: dedup_roots.first().map(|p| p.to_string_lossy().to_string()),
                    dirs_checked: scanned_dirs,
                    percent: 85,
                    current_dir: String::new(),
                    stage: "Refreshing stale video details".to_string(),
                    detail: format!("{} existing jobs", identity.stale_probe_job_ids.len()),
                    active: true,
                });
                if let Some(fp) = ffprobe_path.as_deref() {
                    let stale_jobs: Vec<JobRecord> = identity
                        .stale_probe_job_ids
                        .iter()
                        .filter_map(|jid| self.scheduler.db.get_job(jid).ok().flatten())
                        .filter(|j| {
                            !j.source_path.starts_with("mock://")
                                && Path::new(&j.source_path).is_file()
                        })
                        .collect();
                    use rayon::prelude::*;
                    let refreshed: Vec<JobRecord> = stale_jobs
                        .into_par_iter()
                        .filter_map(|mut j| {
                            if cancel_flag.load(Ordering::Relaxed) {
                                return None;
                            }
                            let p = Path::new(&j.source_path);
                            match probe_file_with_cancel(fp, p, Some(cancel_flag)) {
                                Ok(pr) => {
                                    let pl = build_track_plan(p, &pr, &j.recipe, &j.compat_overrides);
                                    if j.status != JobStatus::Completed {
                                        if let Ok(meta) = std::fs::metadata(p) {
                                            j.input_bytes = meta.len();
                                        }
                                    }
                                    j.probe = Some(pr);
                                    j.plan = Some(pl);
                                    j.error_stage = None;
                                    j.error_message = None;
                                    j.updated_at = now;
                                    Some(j)
                                }
                                Err(err) => {
                                    if cancel_flag.load(Ordering::Relaxed) || j.status == JobStatus::Completed {
                                        return None;
                                    }
                                    j.status = JobStatus::NeedsAttention;
                                    j.error_stage = Some("probe".to_string());
                                    j.error_message = Some(err);
                                    j.updated_at = now;
                                    Some(j)
                                }
                            }
                        })
                        .collect();
                    refreshed_jobs = refreshed;
                }
            }
            let reprobed_stale = refreshed_jobs.len();
            new_jobs.extend(refreshed_jobs);
            let removed = self.scheduler.db.commit_rescan_rows(
                &existing_rows, &identity.pruned_missing_job_ids, &new_jobs, cancel_flag,
            )?;
            identity.preserved_missing_job_ids.extend(
                identity.pruned_missing_job_ids.difference(&removed).cloned(),
            );
            if let Err(e) = self
                .scheduler
                .db
                .upsert_dir_scan_cache(queue_id, &updated_dirs)
            {
                eprintln!("[import_probe] failed to update dir scan cache during delta rescan for queue {queue_id}: {e}");
            }
            self.scheduler.emit_snapshot_changed();

            let removed_count = removed.len();
            on_progress(&RescanProgressEvent {
                queue_id: queue_id.to_string(),
                root_path: dedup_roots.first().map(|p| p.to_string_lossy().to_string()),
                dirs_checked: scanned_dirs,
                percent: 100,
                current_dir: String::new(),
                stage: "Rescan complete".to_string(),
                detail: format!("{added_count} added, {modified_count} changed, {removed_count} removed"),
                active: false,
            });
            return Ok(DeltaScanReport {
                scanned_dirs,
                unchanged_dirs,
                added: added_count,
                modified: modified_count + reprobed_stale,
                removed: removed_count,
                unchanged_files,
                probed_files: probed_files + reprobed_stale,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                is_mock: false,
                preserved_missing_job_ids: identity.preserved_missing_job_ids,
                skipped_paths: skipped_paths.into_lossy_strings(),
            });
        }

        if !source_str.starts_with("mock://") {
            return Err("No folder is attached to this tab to rescan.".to_string());
        }

        let unchanged_files = existing_rows.len();
        let next_pos = self.scheduler.db.next_job_position(queue_id)?;
        let now = Utc::now().timestamp();
        let batch_id = Uuid::new_v4().to_string();
        let delta_specs = [
            (
                "h264",
                3840u32,
                2160u32,
                248.0,
                44_200_000u64,
                1_370_200_000u64,
            ),
            ("prores", 2560, 1440, 95.0, 92_000_000, 1_092_500_000),
            ("hevc", 1920, 1080, 412.0, 8_400_000, 432_600_000),
        ];
        let mut new_jobs = Vec::with_capacity(delta_specs.len());
        for (offset, (codec, w, h, dur, br, bytes)) in delta_specs.into_iter().enumerate() {
            let pos = next_pos + offset as i64;
            let rel = format!("2026/New_Delta/DELTA_{:06}.mp4", pos);
            new_jobs.push(build_mock_job(
                queue_id,
                &batch_id,
                pos.max(0) as usize,
                &rel,
                codec,
                w,
                h,
                dur,
                br,
                bytes,
                JobStatus::Ready,
                &queue.recipe,
                now,
            ));
        }
        self.scheduler.db.upsert_jobs_batch(&new_jobs)?;
        self.scheduler.emit_snapshot_changed();

        Ok(DeltaScanReport {
            scanned_dirs: 24,
            unchanged_dirs: 23,
            added: new_jobs.len(),
            modified: 0,
            removed: 0,
            unchanged_files,
            probed_files: new_jobs.len(),
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            is_mock: true,
            preserved_missing_job_ids: HashSet::new(),
            skipped_paths: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_import_cancel_is_scoped_and_failed_preparation_leaves_no_prefix() {
        let root = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(root.path().join("app_data")).unwrap();
        let q = crate::app_service::new_default_tab(
            "stage".into(), "Import".into(), 0, TabType::Encode,
        );
        svc.scheduler.db.upsert_queue(&q).unwrap();
        let item = |name: &str| CommitImportItem {
            source_path: root.path().join(name).to_string_lossy().into_owned(),
            source_rel_path: name.into(),
            source_root: None,
            destination_path: String::new(),
            input_bytes: 5,
            probe: None,
            plan: None,
            unreadable_error: Some("Synthetic fixture".into()),
        };
        let out = root.path().join("out").to_string_lossy().into_owned();
        std::fs::write(root.path().join("first.mp4"), b"first").unwrap();

        svc.with_import_control(&q.id, |cancel| {
            assert!(svc.with_import_control(&q.id, |_| Ok(())).is_err());
            svc.with_import_control("other", |other| {
                assert!(svc.cancel_tab_import(&q.id));
                assert!(!other.load(Ordering::Relaxed));
                assert!(cancel.load(Ordering::Relaxed));
                assert!(svc.prepare_staged_import(&q.id, &out, q.recipe.clone(), vec![item("first.mp4")], cancel).is_err());
                Ok(())
            })
        }).unwrap();
        assert!(!svc.cancel_tab_import(&q.id));
        let run = || svc.commit_staged_import(&q.id, &out, q.recipe.clone(),
            vec![item("first.mp4"), item("last.mp4")]);
        assert!(run().is_err());
        assert!(svc.scheduler.db.list_jobs_for_queue(&q.id).unwrap().is_empty());
        std::fs::write(root.path().join("last.mp4"), b"last!").unwrap();
        let added = run().unwrap();
        assert_eq!(added.len(), 2);
        assert!(added.iter().all(|j| j.source_fingerprint.is_some()));
        assert_eq!(svc.scheduler.db.list_jobs_for_queue(&q.id).unwrap().len(), 2);
    }

    #[test]
    fn partial_rescan_skips_offline_root_and_preserves_jobs() {
        let tmp_root = std::env::temp_dir()
            .join(format!("media_shack_partial_rescan_{}", Uuid::new_v4()));
        let app_data = tmp_root.join("app_data");
        let reachable_dir = tmp_root.join("reachable");
        let offline_dir = tmp_root.join("offline");
        std::fs::create_dir_all(&reachable_dir).unwrap();

        let keep_path = reachable_dir.join("keep.mp4");
        let added_path = reachable_dir.join("added.mp4");
        std::fs::write(&keep_path, b"keep-video-bytes-0001").unwrap();
        std::fs::write(&added_path, b"added-video-bytes-0002").unwrap();

        let service = AppService::new_for_test(app_data).unwrap();
        let queue = crate::app_service::new_default_tab(
            "q-partial".to_string(),
            "Partial Rescan".to_string(),
            0,
            TabType::Encode,
        );
        service.scheduler.db.upsert_queue(&queue).unwrap();

        let now = Utc::now().timestamp();
        let keep_fp = crate::capture_file_identity_with_hash_cache(
            &service.scheduler.db,
            &keep_path,
            None,
            None,
        )
        .unwrap();
        let offline_path = offline_dir.join("offline.mp4");
        let offline_job_id = "job-offline".to_string();
        let keep_job_id = "job-keep".to_string();

        let make_job = |id: &str,
                        pos: i64,
                        root: &Path,
                        src: &Path,
                        rel: &str,
                        fp: Option<SourceFingerprint>,
                        bytes: u64| JobRecord {
            id: id.to_string(),
            queue_id: queue.id.clone(),
            batch_id: "batch-init".to_string(),
            position: pos,
            source_path: crate::catalog::normalize_display_path(src),
            source_rel_path: rel.to_string(),
            source_root: Some(crate::catalog::normalize_display_path(root)),
            source_fingerprint: fp,
            destination_path: reachable_dir.join(format!("{id}.out.mp4")).to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: queue.output_config.mode,
            replace_behavior: queue.output_config.replace_behavior,
            staged_path: None,
            staged_bytes: None,
            recipe: queue.recipe.clone(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Listed,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: bytes,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: queue.cleanup_policy,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: queue.min_savings_enabled,
            min_savings_pct: queue.min_savings_pct,
            min_savings_mb: queue.min_savings_mb,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        };

        let offline_job = make_job(
            &offline_job_id,
            0,
            &offline_dir,
            &offline_path,
            "offline.mp4",
            None,
            1024,
        );
        let keep_job = make_job(
            &keep_job_id,
            1,
            &reachable_dir,
            &keep_path,
            "keep.mp4",
            Some(keep_fp),
            21,
        );
        service
            .scheduler
            .db
            .upsert_jobs_batch(&[offline_job, keep_job])
            .unwrap();

        let offline_str = offline_dir.to_string_lossy().to_string();

        let report = service
            .rescan_tab_folders_with_progress(&queue.id, None, |_| {})
            .unwrap();
        assert_eq!(report.added_count, 1);
        assert_eq!(report.removed_count, 0);
        assert!(report.skipped_paths.contains(&offline_str));

        let after_first = service.scheduler.db.list_jobs_for_queue(&queue.id).unwrap();
        assert_eq!(after_first.len(), 3);
        assert!(after_first.iter().any(|j| j.id == offline_job_id));
        assert!(after_first.iter().any(|j| j.id == keep_job_id));

        let added2_path = reachable_dir.join("added2.mp4");
        std::fs::write(&added2_path, b"added-video-bytes-0003").unwrap();
        let cancel = AtomicBool::new(false);
        let delta = service
            .delta_rescan_tab_source_with_control(&queue.id, None, &cancel, |_| {})
            .unwrap();
        assert_eq!(delta.added, 1);
        assert_eq!(delta.removed, 0);
        assert!(delta.skipped_paths.contains(&offline_str));

        let after_second = service.scheduler.db.list_jobs_for_queue(&queue.id).unwrap();
        assert_eq!(after_second.len(), 4);
        assert!(after_second.iter().any(|j| j.id == offline_job_id));
        assert!(after_second.iter().any(|j| j.id == keep_job_id));

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[test]
    fn all_unavailable_roots_return_skipped_without_error() {
        let tmp_root = std::env::temp_dir()
            .join(format!("media_shack_all_offline_{}", Uuid::new_v4()));
        let app_data = tmp_root.join("app_data");
        let offline_dir = tmp_root.join("offline_only");

        let service = AppService::new_for_test(app_data).unwrap();
        let queue = crate::app_service::new_default_tab(
            "q-offline".to_string(),
            "All Offline".to_string(),
            0,
            TabType::Encode,
        );
        service.scheduler.db.upsert_queue(&queue).unwrap();

        let now = Utc::now().timestamp();
        let offline_path = offline_dir.join("missing.mp4");
        let offline_job = JobRecord {
            id: "job-only-offline".to_string(),
            queue_id: queue.id.clone(),
            batch_id: "batch-init".to_string(),
            position: 0,
            source_path: crate::catalog::normalize_display_path(&offline_path),
            source_rel_path: "missing.mp4".to_string(),
            source_root: Some(crate::catalog::normalize_display_path(&offline_dir)),
            source_fingerprint: None,
            destination_path: offline_dir.join("missing.out.mp4").to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: queue.output_config.mode,
            replace_behavior: queue.output_config.replace_behavior,
            staged_path: None,
            staged_bytes: None,
            recipe: queue.recipe.clone(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Listed,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: 2048,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: queue.cleanup_policy,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: queue.min_savings_enabled,
            min_savings_pct: queue.min_savings_pct,
            min_savings_mb: queue.min_savings_mb,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        };
        service.scheduler.db.upsert_job(&offline_job).unwrap();

        let offline_str = offline_dir.to_string_lossy().to_string();

        let report = service
            .rescan_tab_folders_with_progress(&queue.id, None, |_| {})
            .unwrap();
        assert_eq!(report.added_count, 0);
        assert_eq!(report.removed_count, 0);
        assert!(report.skipped_paths.contains(&offline_str));

        let cancel = AtomicBool::new(false);
        let delta = service
            .delta_rescan_tab_source_with_control(&queue.id, None, &cancel, |_| {})
            .unwrap();
        assert_eq!(delta.added, 0);
        assert_eq!(delta.removed, 0);
        assert!(delta.skipped_paths.contains(&offline_str));
        assert!(delta.preserved_missing_job_ids.contains("job-only-offline"));

        let jobs = service.scheduler.db.list_jobs_for_queue(&queue.id).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].id, "job-only-offline");

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[test]
    fn nonrecursive_rescan_skips_unvisited_nested_unavailable_root() {
        let tmp_root = std::env::temp_dir()
            .join(format!("media_shack_nonrec_nested_{}", Uuid::new_v4()));
        let app_data = tmp_root.join("app_data");
        let root_dir = tmp_root.join("root");
        let nested_missing = root_dir.join("nested_missing");
        std::fs::create_dir_all(&root_dir).unwrap();

        let keep_path = root_dir.join("keep.mp4");
        let added_path = root_dir.join("added.mp4");
        std::fs::write(&keep_path, b"nonrec-keep-bytes").unwrap();
        std::fs::write(&added_path, b"nonrec-added-bytes").unwrap();

        let service = AppService::new_for_test(app_data).unwrap();
        let mut queue = crate::app_service::new_default_tab(
            "q-nonrec".to_string(),
            "Nonrecursive Rescan".to_string(),
            0,
            TabType::Encode,
        );
        queue.recursive_import = false;
        service.scheduler.db.upsert_queue(&queue).unwrap();

        let now = Utc::now().timestamp();
        let keep_fp = crate::capture_file_identity_with_hash_cache(
            &service.scheduler.db,
            &keep_path,
            None,
            None,
        )
        .unwrap();
        let nested_path = nested_missing.join("video.mp4");
        let make_job = |id: &str, pos: i64, root: &Path, src: &Path, fp: Option<SourceFingerprint>| {
            JobRecord {
                id: id.to_string(),
                queue_id: queue.id.clone(),
                batch_id: "batch-init".to_string(),
                position: pos,
                source_path: crate::catalog::normalize_display_path(src),
                source_rel_path: "video.mp4".to_string(),
                source_root: Some(crate::catalog::normalize_display_path(root)),
                source_fingerprint: fp,
                destination_path: root_dir.join(format!("{id}.out.mp4")).to_string_lossy().to_string(),
                dest_volume_id: None,
                output_mode: queue.output_config.mode,
                replace_behavior: queue.output_config.replace_behavior,
                staged_path: None,
                staged_bytes: None,
                recipe: queue.recipe.clone(),
                compat_overrides: CompatOverrides::default(),
                status: JobStatus::Listed,
                status_reason: None,
                probe: None,
                original_probe: None,
                original_source_path: None,
                plan: None,
                input_bytes: 17,
                output_bytes: None,
                output_fingerprint: None,
                error_stage: None,
                error_message: None,
                diagnostics: None,
                cleanup_policy: queue.cleanup_policy,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: queue.min_savings_enabled,
                min_savings_pct: queue.min_savings_pct,
                min_savings_mb: queue.min_savings_mb,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: now,
                updated_at: now,
                completed_at: None,
            }
        };
        service
            .scheduler
            .db
            .upsert_jobs_batch(&[
                make_job("job-keep", 0, &root_dir, &keep_path, Some(keep_fp)),
                make_job("job-nested", 1, &nested_missing, &nested_path, None),
            ])
            .unwrap();

        let nested_str = nested_missing.to_string_lossy().to_string();

        let report = service
            .rescan_tab_folders_with_progress(&queue.id, None, |_| {})
            .unwrap();
        assert_eq!(report.added_count, 1);
        assert_eq!(report.removed_count, 0);
        assert!(report.skipped_paths.contains(&nested_str));

        let added2_path = root_dir.join("added2.mp4");
        std::fs::write(&added2_path, b"nonrec-added-bytes-2").unwrap();
        let cancel = AtomicBool::new(false);
        let delta = service
            .delta_rescan_tab_source_with_control(&queue.id, None, &cancel, |_| {})
            .unwrap();
        assert_eq!(delta.added, 1);
        assert_eq!(delta.removed, 0);
        assert!(delta.skipped_paths.contains(&nested_str));

        let jobs = service.scheduler.db.list_jobs_for_queue(&queue.id).unwrap();
        assert!(jobs.iter().any(|j| j.id == "job-nested"));
        assert!(jobs.iter().any(|j| j.id == "job-keep"));

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[cfg(unix)]
    #[test]
    fn unix_unreadable_child_dir_is_skipped_and_sibling_processed() {
        use std::os::unix::fs::PermissionsExt;

        struct RestoreDirPerms {
            path: PathBuf,
            mode: u32,
        }

        impl Drop for RestoreDirPerms {
            fn drop(&mut self) {
                let perms = std::fs::Permissions::from_mode(self.mode);
                let _ = std::fs::set_permissions(&self.path, perms);
            }
        }

        let tmp_root = std::env::temp_dir()
            .join(format!("media_shack_unix_unreadable_{}", Uuid::new_v4()));
        let app_data = tmp_root.join("app_data");
        let root_dir = tmp_root.join("library");
        let healthy_dir = root_dir.join("healthy");
        let unreadable_dir = root_dir.join("unreadable");
        let nested_under_unreadable = unreadable_dir.join("nested_offline");
        std::fs::create_dir_all(&healthy_dir).unwrap();
        std::fs::create_dir_all(&unreadable_dir).unwrap();

        let healthy_path = healthy_dir.join("healthy.mp4");
        let locked_path = unreadable_dir.join("locked.mp4");
        let added_path = healthy_dir.join("added.mp4");
        std::fs::write(&healthy_path, b"healthy-bytes-0001").unwrap();
        std::fs::write(&locked_path, b"locked-bytes-0002").unwrap();
        std::fs::write(&added_path, b"added-bytes-0003").unwrap();

        let service = AppService::new_for_test(app_data).unwrap();
        let queue = crate::app_service::new_default_tab(
            "q-unix-skip".to_string(),
            "Unix Unreadable".to_string(),
            0,
            TabType::Encode,
        );
        service.scheduler.db.upsert_queue(&queue).unwrap();

        let now = Utc::now().timestamp();
        let healthy_fp = crate::capture_file_identity_with_hash_cache(
            &service.scheduler.db,
            &healthy_path,
            None,
            None,
        )
        .unwrap();
        let locked_fp = crate::capture_file_identity_with_hash_cache(
            &service.scheduler.db,
            &locked_path,
            None,
            None,
        )
        .unwrap();
        let nested_path = nested_under_unreadable.join("deep.mp4");

        let make_job = |id: &str,
                        pos: i64,
                        root: &Path,
                        src: &Path,
                        rel: &str,
                        fp: Option<SourceFingerprint>| JobRecord {
            id: id.to_string(),
            queue_id: queue.id.clone(),
            batch_id: "batch-init".to_string(),
            position: pos,
            source_path: crate::catalog::normalize_display_path(src),
            source_rel_path: rel.to_string(),
            source_root: Some(crate::catalog::normalize_display_path(root)),
            source_fingerprint: fp,
            destination_path: healthy_dir.join(format!("{id}.out.mp4")).to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: queue.output_config.mode,
            replace_behavior: queue.output_config.replace_behavior,
            staged_path: None,
            staged_bytes: None,
            recipe: queue.recipe.clone(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Listed,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: 18,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: queue.cleanup_policy,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: queue.min_savings_enabled,
            min_savings_pct: queue.min_savings_pct,
            min_savings_mb: queue.min_savings_mb,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        };
        service
            .scheduler
            .db
            .upsert_jobs_batch(&[
                make_job("job-healthy", 0, &root_dir, &healthy_path, "healthy/healthy.mp4", Some(healthy_fp)),
                make_job("job-locked", 1, &root_dir, &locked_path, "unreadable/locked.mp4", Some(locked_fp)),
                make_job("job-nested-locked", 2, &nested_under_unreadable, &nested_path, "deep.mp4", None),
            ])
            .unwrap();

        let original_mode = std::fs::metadata(&unreadable_dir)
            .unwrap()
            .permissions()
            .mode();
        std::fs::set_permissions(&unreadable_dir, std::fs::Permissions::from_mode(0o000))
            .unwrap();
        let restore_guard = RestoreDirPerms {
            path: unreadable_dir.clone(),
            mode: original_mode,
        };

        // Running as root bypasses chmod 000; skip assertions if directory remains readable.
        if std::fs::read_dir(&unreadable_dir).is_ok() {
            drop(restore_guard);
            let _ = std::fs::remove_dir_all(&tmp_root);
            return;
        }

        let unreadable_str = unreadable_dir.to_string_lossy().to_string();
        let nested_str = nested_under_unreadable.to_string_lossy().to_string();

        let report = service
            .rescan_tab_folders_with_progress(&queue.id, None, |_| {})
            .unwrap();
        assert_eq!(report.added_count, 1);
        assert_eq!(report.removed_count, 0);
        assert!(report.skipped_paths.contains(&unreadable_str));
        assert!(report.skipped_paths.contains(&nested_str));

        let tab_mtimes = service.scheduler.db.get_tab_dir_mtimes(&queue.id).unwrap();
        assert!(!tab_mtimes.contains_key(&unreadable_str));

        let after_first = service.scheduler.db.list_jobs_for_queue(&queue.id).unwrap();
        assert!(after_first.iter().any(|j| j.id == "job-healthy"));
        assert!(after_first.iter().any(|j| j.id == "job-locked"));
        assert!(after_first.iter().any(|j| j.id == "job-nested-locked"));

        let added2_path = healthy_dir.join("added2.mp4");
        std::fs::write(&added2_path, b"added-bytes-0004").unwrap();
        let cancel = AtomicBool::new(false);
        let delta = service
            .delta_rescan_tab_source_with_control(&queue.id, None, &cancel, |_| {})
            .unwrap();
        assert_eq!(delta.added, 1);
        assert_eq!(delta.removed, 0);
        assert!(delta.skipped_paths.contains(&unreadable_str));

        let dir_cache = service.scheduler.db.get_dir_scan_cache(&queue.id).unwrap();
        assert!(!dir_cache.contains_key(&unreadable_str));

        let after_second = service.scheduler.db.list_jobs_for_queue(&queue.id).unwrap();
        assert!(after_second.iter().any(|j| j.id == "job-healthy"));
        assert!(after_second.iter().any(|j| j.id == "job-locked"));
        assert!(after_second.iter().any(|j| j.id == "job-nested-locked"));

        drop(restore_guard);
        let _ = std::fs::remove_dir_all(&tmp_root);
    }
}
