use super::{build_mock_job, AppService};
use crate::models::*;
use crate::planner::{build_track_plan, probe_file, resolve_destination_path_with_config};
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

fn resolve_tab_rescan_roots(
    db: &crate::db::Database,
    queue_id: &str,
    existing_jobs: &[JobRecord],
    root_path: Option<&str>,
) -> Vec<PathBuf> {
    let scoped_root = root_path
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("mock://"));
    let mut dedup_roots: Vec<PathBuf> = Vec::new();
    if let Some(rp) = scoped_root {
        let p = PathBuf::from(rp);
        if p.is_dir() {
            dedup_roots.push(p);
        } else if let Some(parent) = p.parent().filter(|p| p.is_dir()) {
            dedup_roots.push(parent.to_path_buf());
        }
        return dedup_roots;
    }
    let mut root_set: HashSet<PathBuf> = HashSet::new();
    for j in existing_jobs {
        if let Some(sr) = &j.source_root {
            let p = PathBuf::from(sr);
            if !sr.starts_with("mock://") && p.is_dir() {
                root_set.insert(p);
                continue;
            }
        }
        if !j.source_path.starts_with("mock://") {
            if let Some(parent) = Path::new(&j.source_path).parent().filter(|p| p.is_dir()) {
                root_set.insert(parent.to_path_buf());
            }
        }
    }
    if root_set.is_empty() {
        if let Ok(meta_map) = db.get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta") {
            if let Some(src) = meta_map
                .get(queue_id)
                .and_then(|m| m.resource_source.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with("mock://"))
            {
                let p = PathBuf::from(src);
                if p.is_dir() {
                    root_set.insert(p);
                }
            }
        }
    }
    let mut roots: Vec<PathBuf> = root_set.into_iter().collect();
    roots.sort_by_key(|p| p.components().count());
    for r in roots {
        if !dedup_roots.iter().any(|anc| r.starts_with(anc)) {
            dedup_roots.push(r);
        }
    }
    dedup_roots
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPhase {
    ScanningFiles,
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
            let _ = sched.db.upsert_job(j);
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
            let queue_jobs = sched.db.list_jobs_for_queue(&qid).unwrap_or_default();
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
                        let _ = sched_ref.db.upsert_job(&job);
                        done_count.fetch_add(1, Ordering::Relaxed);
                        if let Ok(mut set) = active_probe_set().lock() {
                            set.remove(jid);
                        }
                        sched_ref.emit_event(
                            "job_stats_updated",
                            serde_json::json!({ "job": job }),
                        );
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
            let _ = self.scheduler.db.upsert_job(&j);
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
        let scan_cancel = Arc::new(AtomicBool::new(false));
        let temp_key = Uuid::new_v4().to_string();
        if let Ok(mut map) = self.active_scans.lock() {
            map.insert(temp_key.clone(), scan_cancel.clone());
        }

        let res = scan_import_paths_with_progress(
            ffprobe_path.as_deref(),
            &queue,
            &existing_jobs,
            paths,
            rec,
            destination_root_override,
            &scan_cancel,
            fast_defer,
            on_progress,
        );

        if let Ok(mut map) = self.active_scans.lock() {
            map.remove(&temp_key);
        }
        Ok(res)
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
        mut recipe: EncodeRecipe,
        items: Vec<CommitImportItem>,
    ) -> Result<Vec<JobRecord>, String> {
        if recipe.family == PresetFamily::Archive {
            let (min_crf, max_crf) = recipe.codec.crf_range();
            recipe.crf = recipe.crf.clamp(min_crf, max_crf);
        }
        let mut queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        if queue.destination_root.is_none() {
            queue.destination_root = Some(destination_root.to_string());
            self.scheduler.db.upsert_queue(&queue)?;
        }

        let all_jobs = self.scheduler.db.list_all_jobs()?;
        let mut reserved: HashSet<String> = all_jobs
            .iter()
            .map(|j| j.destination_path.to_ascii_lowercase())
            .collect();
        let mut next_pos = self.scheduler.db.next_job_position(queue_id)?;
        let batch_id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        let dest_root_path = PathBuf::from(destination_root);
        let mut added = Vec::new();

        for it in items {
            let src_path = PathBuf::from(&it.source_path);
            let fp = Some(crate::capture_file_identity_with_hash_cache(
                &self.scheduler.db,
                &src_path,
                None,
                None,
            )?);
            let final_dest = resolve_destination_path_with_config(
                &src_path,
                Path::new(&it.source_rel_path),
                &dest_root_path,
                &recipe,
                &queue.output_config,
                &mut reserved,
            )?;
            let dest_vol_id = disk_space_for_path(final_dest.parent().unwrap_or(&dest_root_path))
                .ok()
                .map(|v| v.volume_id);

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
            self.scheduler.db.upsert_job(&job)?;
            added.push(job);
        }

        if !added.is_empty() {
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
                let _ = self
                    .scheduler
                    .db
                    .set_workspace_json("ws_tab_meta", &meta_map);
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
                p.phase = ImportPhase::ProbingMetadata;
                p.dirs_scanned = scanned_dirs;
                p.files_found = total_candidates;
                p.skipped_existing = skipped_existing;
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
        let fingerprint_error = Arc::new(Mutex::new(None::<String>));
        let fingerprint_error_for_probe = fingerprint_error.clone();

        let probed_results: Vec<(JobRecord, bool)> = candidates
            .par_iter()
            .enumerate()
            .filter_map(|(idx, (path, root_opt, size_bytes))| {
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
                    .and_then(|fp| probe_file(fp, path).ok());
                let did_probe = probe.is_some();
                let plan = probe
                    .as_ref()
                    .map(|pr| build_track_plan(path, pr, &queue.recipe, &CompatOverrides::default()));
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
                let source_fingerprint = crate::capture_file_identity_with_hash_cache(
                    &self.scheduler.db,
                    path,
                    cancel_for_probe.as_deref(),
                    None,
                );
                let source_fingerprint = match source_fingerprint {
                    Ok(fingerprint) => fingerprint,
                    Err(error) => {
                        if let Ok(mut prior) = fingerprint_error_for_probe.lock() {
                            prior.get_or_insert(error);
                        }
                        return None;
                    }
                };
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
                    plan,
                    input_bytes: *size_bytes,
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
        if let Some(error) = fingerprint_error
            .lock()
            .ok()
            .and_then(|mut error| error.take())
        {
            return Err(error);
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
            let _ = self
                .scheduler
                .db
                .upsert_dir_scan_cache(queue_id, &dir_mtimes);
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
        let _ = self
            .scheduler
            .db
            .set_workspace_json("ws_tab_meta", &meta_map);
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
        let dedup_roots = resolve_tab_rescan_roots(db, queue_id, &existing_jobs, root_path);
        if dedup_roots.is_empty() {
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
            let mut stack = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                let dir_str = dir.to_string_lossy().to_string();
                if !visited_dirs.insert(dir_str.clone()) {
                    continue;
                }
                let dir_meta = match std::fs::metadata(&dir) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                let mtime_ns = dir_meta.modified().map(system_time_to_nanos).unwrap_or(0);
                next_dir_mtimes.insert(dir_str.clone(), mtime_ns);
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
                    Err(_) => continue,
                };
                for entry in entries.flatten() {
                    let ft = match entry.file_type() {
                        Ok(ft) => ft,
                        Err(_) => continue,
                    };
                    let path = entry.path();
                    if ft.is_dir() && !ft.is_symlink() {
                        if should_descend_rescan_dir(&path, queue.recursive_import) {
                            stack.push(path);
                        }
                    } else if ft.is_file() && crate::planner::is_video_hint_ext(&path) {
                        if entry.metadata().is_ok() {
                            discovered_paths.push(path);
                        }
                    }
                }
            }
        }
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
        let identity_report = crate::reconcile_queue_rescan_identities_with_status(
            db,
            queue_id,
            &dedup_roots,
            &discovered_paths,
            None,
            None,
            Some(&reconcile_status),
        )?;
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
                continue;
            };
            let meta = match std::fs::metadata(path) {
                Ok(m) => m,
                Err(_) => continue,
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
                            if let Ok(pr) = probe_file(fp, p) {
                                let pl = build_track_plan(p, &pr, &j.recipe, &j.compat_overrides);
                                if j.status != JobStatus::Completed {
                                    if let Ok(meta) = std::fs::metadata(p) {
                                        j.input_bytes = meta.len();
                                    }
                                }
                                j.probe = Some(pr);
                                j.plan = Some(pl);
                                j.updated_at = now;
                                refreshed.push(j);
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
                let _ = db.replace_tab_dir_mtimes(queue_id, &kept);
            }
        }
        if let Ok(mut meta_map) =
            db.get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta")
        {
            if let Some(m) = meta_map.get_mut(queue_id) {
                if m.resource_source.as_deref().map(str::trim) == Some(target) {
                    m.resource_source = remaining_roots.into_iter().next();
                    let _ = db.set_workspace_json("ws_tab_meta", &meta_map);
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

        let dedup_roots = if source_str.starts_with("mock://") {
            Vec::new()
        } else {
            resolve_tab_rescan_roots(&self.scheduler.db, queue_id, &existing_rows, target_source)
        };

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
                    let dir_mtime = std::fs::metadata(&dir)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos() as i64)
                        .unwrap_or(0);
                    if dir_cache.get(&dir_key).copied() == Some(dir_mtime) && dir_mtime > 0 {
                        unchanged_dirs += 1;
                    }
                    updated_dirs.push((dir_key, dir_mtime));

                    let entries = std::fs::read_dir(&dir)
                        .map_err(|e| format!("Could not scan {}: {e}", dir.display()))?;
                    for entry in entries {
                        let entry = entry.map_err(|e| {
                            format!("Could not read entries in {}: {e}", dir.display())
                        })?;
                        let path = entry.path();
                        let meta = std::fs::symlink_metadata(&path)
                            .map_err(|e| format!("Could not inspect {}: {e}", path.display()))?;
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
                }
            }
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
            let identity = crate::reconcile_queue_rescan_identities_with_status(
                &self.scheduler.db,
                queue_id,
                &dedup_roots,
                &discovered_paths,
                Some(cancel_flag),
                None,
                Some(&identity_progress),
            )?;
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
            let probed_entries: Vec<(&PathBuf, u64, Option<ProbeResult>, Option<TrackPlan>)> = {
                use rayon::prelude::*;
                new_or_mod_files
                    .par_iter()
                    .map(|(path, size_bytes)| {
                        if cancel_flag.load(Ordering::Relaxed) {
                            return (path, *size_bytes, None, None);
                        }
                        let probe = ffprobe_path.as_deref().and_then(|fp| {
                            probed_counter.fetch_add(1, Ordering::Relaxed);
                            probe_file(fp, path).ok()
                        });
                        let plan = probe.as_ref().map(|pr| {
                            build_track_plan(path, pr, &queue.recipe, &CompatOverrides::default())
                        });
                        (path, *size_bytes, probe, plan)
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

            for (next_pos, (path, size_bytes, probe, plan)) in (start_pos..).zip(probed_entries) {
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
                let source_fingerprint = identity
                    .fingerprints_by_path
                    .get(&path_key)
                    .cloned()
                    .ok_or_else(|| {
                        format!("Could not fingerprint {} during rescan", path.display())
                    })?;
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
                new_jobs.push(JobRecord {
                    id: job_id,
                    queue_id: queue_id.to_string(),
                    batch_id: batch_id.clone(),
                    position: next_pos,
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
                    status: JobStatus::Listed,
                    status_reason: None,
                    probe,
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
                });
            }
            if !new_jobs.is_empty() {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("Rescan canceled.".to_string());
                }
                self.scheduler.db.upsert_jobs_batch(&new_jobs)?;
            }
            let mut reprobed_stale = 0usize;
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
                            let p = Path::new(&j.source_path);
                            let pr = probe_file(fp, p).ok()?;
                            let pl = build_track_plan(p, &pr, &j.recipe, &j.compat_overrides);
                            if j.status != JobStatus::Completed {
                                if let Ok(meta) = std::fs::metadata(p) {
                                    j.input_bytes = meta.len();
                                }
                            }
                            j.probe = Some(pr);
                            j.plan = Some(pl);
                            j.updated_at = now;
                            Some(j)
                        })
                        .collect();
                    reprobed_stale = refreshed.len();
                    if !refreshed.is_empty() {
                        self.scheduler.db.upsert_jobs_batch(&refreshed)?;
                    }
                }
            }
            let _ = self
                .scheduler
                .db
                .upsert_dir_scan_cache(queue_id, &updated_dirs);
            self.scheduler.emit_snapshot_changed();

            let added_count = new_or_mod_files.len().saturating_sub(modified_count);
            let removed_count = identity.pruned_missing_job_ids.len();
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
        })
    }
}
