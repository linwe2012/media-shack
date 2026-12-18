use super::AppService;
use crate::db::Database;
use crate::integrity::{
    create_par2_parity_if_available, export_checksum_manifest_file, list_integrity_history,
    verify_file_integrity, IntegrityCheckRecord,
};
use crate::models::{TabRepairItemState, TabWorkspaceMeta};
use crate::recovery::{self, DiagnosisReport, RecoveryOptions, RecoveryReport};
use crate::tasks::TaskRecord;
use chrono::Utc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn update_repair_items_locked<F, R>(
    lock: &Mutex<()>,
    db: &Database,
    mutate: F,
) -> Result<R, String>
where
    F: FnOnce(&mut HashMap<String, TabRepairItemState>) -> R,
{
    let _guard = lock
        .lock()
        .map_err(|_| "Repair items lock poisoned".to_string())?;
    let mut repair_map: HashMap<String, TabRepairItemState> = db
        .get_workspace_json("ws_tab_repair_items")
        .unwrap_or_default();
    let out = mutate(&mut repair_map);
    db.set_workspace_json("ws_tab_repair_items", &repair_map)?;
    Ok(out)
}

impl AppService {
    pub fn get_tab_repair_items(&self) -> HashMap<String, TabRepairItemState> {
        let _guard = self.repair_items_lock.lock().ok();
        self.scheduler
            .db
            .get_workspace_json("ws_tab_repair_items")
            .unwrap_or_default()
    }

    pub fn update_tab_repair_items<F, R>(&self, mutate: F) -> Result<R, String>
    where
        F: FnOnce(&mut HashMap<String, TabRepairItemState>) -> R,
    {
        update_repair_items_locked(&self.repair_items_lock, &self.scheduler.db, mutate)
    }

    pub fn update_repair_tab_meta(
        &self,
        queue_id: &str,
        refs: Vec<String>,
        video_only: bool,
        deep_scan: bool,
        timeout_secs: u64,
    ) -> Result<(), String> {
        let mut meta_map: HashMap<String, TabWorkspaceMeta> =
            self.scheduler.db.get_workspace_json("ws_tab_meta")?;
        let entry = meta_map.entry(queue_id.to_string()).or_default();
        entry.repair_refs = refs;
        entry.repair_video_only = video_only;
        entry.repair_deep_scan = deep_scan;
        entry.repair_timeout_secs = timeout_secs.max(30);
        self.scheduler
            .db
            .set_workspace_json("ws_tab_meta", &meta_map)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    /// Starts asynchronous background repair diagnosis for `job_id`, serializing all
    /// `ws_tab_repair_items` read-modify-writes behind `self.repair_items_lock`.
    pub fn start_tab_repair_diagnosis(&self, queue_id: &str, job_id: &str) -> Result<(), String> {
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| "Resource not found".to_string())?;
        let rec = TabRepairItemState {
            job_id: job_id.to_string(),
            queue_id: queue_id.to_string(),
            status: "diagnosing".to_string(),
            diagnosis: None,
            report: None,
            error: None,
            output_path: None,
            output_bytes: None,
            preview_sheet_filename: None,
            updated_at: Utc::now().timestamp(),
        };
        let rec_clone = rec.clone();
        let jid_owned = job_id.to_string();
        self.update_tab_repair_items(|repair_map| {
            repair_map.insert(jid_owned.clone(), rec_clone);
        })?;
        self.scheduler.emit_snapshot_changed();

        let sched = self.scheduler.clone();
        let repair_lock = self.repair_items_lock.clone();
        let qid_owned = queue_id.to_string();
        std::thread::spawn(move || {
            let sched_ev = sched.clone();
            let qid_ev = qid_owned.clone();
            let jid_ev = jid_owned.clone();
            let cb: recovery::ProgressCallback = Arc::new(move |p| {
                sched_ev.emit_event(
                    "repair_progress",
                    serde_json::json!({ "queue_id": qid_ev, "job_id": jid_ev, "progress": p }),
                );
            });
            let res = recovery::diagnose_file(Path::new(&job.source_path), Some(&cb));
            if let Err(e) = update_repair_items_locked(&repair_lock, &sched.db, |repair_map| {
                let cur = repair_map.entry(jid_owned.clone()).or_insert_with(|| rec);
                match res {
                    Ok(diag) => {
                        cur.diagnosis = Some(diag);
                        cur.status = "diagnosed".to_string();
                        cur.error = None;
                    }
                    Err(e) => {
                        cur.status = "failed".to_string();
                        cur.error = Some(e);
                    }
                }
                cur.updated_at = Utc::now().timestamp();
            }) {
                eprintln!("[media-shack] start_tab_repair_diagnosis failed to persist state for {}: {e}", jid_owned);
            }
            sched.emit_snapshot_changed();
        });
        Ok(())
    }

    /// Starts asynchronous background repair execution for `job_ids`, serializing all
    /// `ws_tab_repair_items` read-modify-writes behind `self.repair_items_lock`.
    pub fn start_tab_repair_execute(
        &self,
        queue_id: &str,
        job_ids: &[String],
    ) -> Result<(), String> {
        let ts = self.scheduler.refresh_tools(false);
        let caps = ts.capabilities.ok_or_else(|| {
            "FFmpeg and ffprobe are required before running recovery.".to_string()
        })?;
        let ffmpeg = PathBuf::from(&caps.ffmpeg_path);
        let ffprobe = PathBuf::from(&caps.ffprobe_path);

        let meta_map: HashMap<String, TabWorkspaceMeta> =
            self.scheduler.db.get_workspace_json("ws_tab_meta")?;
        let tab_meta = meta_map.get(queue_id).cloned().unwrap_or_default();

        let mut jobs_to_run = Vec::new();
        for jid in job_ids {
            if let Some(job) = self.scheduler.db.get_job(jid)? {
                jobs_to_run.push(job);
            }
        }
        let qid_owned = queue_id.to_string();
        self.update_tab_repair_items(|repair_map| {
            let now = Utc::now().timestamp();
            for job in &jobs_to_run {
                let state_rec = repair_map
                    .entry(job.id.clone())
                    .or_insert_with(|| TabRepairItemState {
                        job_id: job.id.clone(),
                        queue_id: qid_owned.clone(),
                        status: "recovering".to_string(),
                        diagnosis: None,
                        report: None,
                        error: None,
                        output_path: None,
                        output_bytes: None,
                        preview_sheet_filename: None,
                        updated_at: now,
                    });
                state_rec.status = "recovering".to_string();
                state_rec.error = None;
                state_rec.updated_at = now;
            }
        })?;
        self.scheduler.emit_snapshot_changed();

        let sched = self.scheduler.clone();
        let repair_lock = self.repair_items_lock.clone();
        std::thread::spawn(move || {
            for job in jobs_to_run {
                let in_p = PathBuf::from(&job.source_path);
                let out_p = recovery::reserve_collision_safe_recovery_output(&in_p, None);

                let opts = RecoveryOptions {
                    input_path: in_p,
                    reference_paths: tab_meta.repair_refs.iter().map(PathBuf::from).collect(),
                    output_path: out_p,
                    video_only: tab_meta.repair_video_only,
                    deep_scan: tab_meta.repair_deep_scan,
                    timeout_secs: tab_meta.repair_timeout_secs.max(30),
                    generate_contact_sheet: true,
                };

                let sched_ev = sched.clone();
                let qid_ev = qid_owned.clone();
                let jid_ev = job.id.clone();
                let cb: recovery::ProgressCallback = Arc::new(move |p| {
                    sched_ev.emit_event(
                        "repair_progress",
                        serde_json::json!({ "queue_id": qid_ev, "job_id": jid_ev, "progress": p }),
                    );
                });

                let res = recovery::recover_file(&opts, &ffmpeg, &ffprobe, Some(&cb));
                let updated = update_repair_items_locked(&repair_lock, &sched.db, |rmap| {
                    let Some(cur) = rmap.get_mut(&job.id) else {
                        return false;
                    };
                    match res {
                        Ok(report) => {
                            cur.diagnosis = Some(report.diagnosis.clone());
                            cur.status = if report.overall_status == "unrecoverable" {
                                "failed".to_string()
                            } else {
                                report.overall_status.clone()
                            };
                            if let Some(ref sheet) = report.contact_sheet_path {
                                let preview_fname = format!("repair_{}.jpg", job.id);
                                if let Err(e) = std::fs::create_dir_all(&sched.previews.preview_dir) {
                                    eprintln!("[media-shack] failed to create preview dir for repair contact sheet: {e}");
                                } else {
                                    let dst = sched.previews.preview_dir.join(&preview_fname);
                                    if let Err(e) = std::fs::copy(sheet, &dst) {
                                        eprintln!("[media-shack] failed to copy repair contact sheet for {}: {e}", job.id);
                                    } else {
                                        cur.preview_sheet_filename = Some(preview_fname);
                                    }
                                }
                            }
                            if let Some(ref out_file) = report.output_path {
                                cur.output_path = Some(out_file.clone());
                                cur.output_bytes =
                                    std::fs::metadata(out_file).ok().map(|m| m.len());
                            }
                            cur.report = Some(report);
                            cur.error = None;
                        }
                        Err(e) => {
                            cur.status = "failed".to_string();
                            cur.error = Some(e);
                        }
                    }
                    cur.updated_at = Utc::now().timestamp();
                    true
                });
                if matches!(updated, Ok(true)) {
                    sched.emit_snapshot_changed();
                }
            }
        });
        Ok(())
    }

    pub fn run_tab_repair_diagnosis(
        &self,
        queue_id: &str,
        job_id: &str,
    ) -> Result<TabRepairItemState, String> {
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| "Resource not found".to_string())?;
        if job.queue_id != queue_id {
            return Err("That video belongs to a different tab.".into());
        }
        if job.source_path.starts_with("mock://") {
            return Err("Cannot diagnose synthetic mock clip; add real local files.".to_string());
        }
        let res = recovery::diagnose_file(Path::new(&job.source_path), None);
        let rec = match res {
            Ok(diag) => TabRepairItemState {
                job_id: job_id.to_string(),
                queue_id: queue_id.to_string(),
                status: "diagnosed".to_string(),
                diagnosis: Some(diag),
                report: None,
                error: None,
                output_path: None,
                output_bytes: None,
                preview_sheet_filename: None,
                updated_at: Utc::now().timestamp(),
            },
            Err(e) => TabRepairItemState {
                job_id: job_id.to_string(),
                queue_id: queue_id.to_string(),
                status: "failed".to_string(),
                diagnosis: None,
                report: None,
                error: Some(e),
                output_path: None,
                output_bytes: None,
                preview_sheet_filename: None,
                updated_at: Utc::now().timestamp(),
            },
        };
        // A diagnosis reads the input; it must not destroy a previous
        // recovery report, output or export path for this same clip.
        let rec = self.update_tab_repair_items(|repair_map| {
            if let Some(saved) = repair_map.get_mut(job_id).filter(|item| {
                item.queue_id == queue_id && item.output_path.is_some()
                    && matches!(item.status.as_str(), "recovered" | "partial" | "partial_recovery")
            }) {
                if rec.diagnosis.is_some() {
                    saved.diagnosis = rec.diagnosis;
                }
                saved.error = rec.error;
                saved.updated_at = rec.updated_at;
                return saved.clone();
            }
            repair_map.insert(job_id.to_string(), rec.clone());
            rec
        })?;
        self.scheduler.emit_snapshot_changed();
        Ok(rec)
    }

    pub fn run_tab_repair_execute(
        &self,
        queue_id: &str,
        job_ids: &[String],
    ) -> Result<usize, String> {
        let ts = self.scheduler.refresh_tools(false);
        let caps = ts.capabilities.ok_or_else(|| {
            "FFmpeg and ffprobe are required before running recovery.".to_string()
        })?;
        let ffmpeg = PathBuf::from(&caps.ffmpeg_path);
        let ffprobe = PathBuf::from(&caps.ffprobe_path);
        let meta_map: HashMap<String, TabWorkspaceMeta> =
            self.scheduler.db.get_workspace_json("ws_tab_meta")?;
        let tab_meta = meta_map.get(queue_id).cloned().unwrap_or_default();

        let mut recovered = 0usize;
        for jid in job_ids {
            let job = self.scheduler.db.get_job(jid)?
                .ok_or_else(|| "The selected video is no longer available.".to_string())?;
            if job.queue_id != queue_id {
                return Err("That video belongs to a different tab.".into());
            }
            if job.source_path.starts_with("mock://") {
                return Err("Choose a local file to run recovery.".into());
            }
            let in_p = PathBuf::from(&job.source_path);
            let out_p = recovery::reserve_collision_safe_recovery_output(&in_p, None);
            let opts = RecoveryOptions {
                input_path: in_p,
                reference_paths: tab_meta.repair_refs.iter().map(PathBuf::from).collect(),
                output_path: out_p,
                video_only: tab_meta.repair_video_only,
                deep_scan: tab_meta.repair_deep_scan,
                timeout_secs: tab_meta.repair_timeout_secs.max(30),
                generate_contact_sheet: true,
            };
            let scheduler = self.scheduler.clone();
            let qid = queue_id.to_owned();
            let id = jid.clone();
            let progress: recovery::ProgressCallback = Arc::new(move |event| {
                scheduler.emit_event(
                    "repair_progress",
                    serde_json::json!({ "queue_id": qid, "job_id": id, "progress": event }),
                );
            });
            let res = recovery::recover_file(&opts, &ffmpeg, &ffprobe, Some(&progress));
            let did_recover = self.update_tab_repair_items(|repair_map| {
                let cur = repair_map
                    .entry(jid.clone())
                    .or_insert_with(|| TabRepairItemState {
                        job_id: jid.clone(),
                        queue_id: queue_id.to_string(),
                        status: "recovering".to_string(),
                        diagnosis: None,
                        report: None,
                        error: None,
                        output_path: None,
                        output_bytes: None,
                        preview_sheet_filename: None,
                        updated_at: Utc::now().timestamp(),
                    });
                let mut item_recovered = false;
                match res {
                    Ok(report) => {
                        cur.diagnosis = Some(report.diagnosis.clone());
                        item_recovered = report.output_path.is_some()
                            && matches!(report.overall_status.as_str(), "recovered" | "partial" | "partial_recovery");
                        cur.status = if item_recovered {
                            report.overall_status.clone()
                        } else {
                            "failed".to_string()
                        };
                        if let Some(ref sheet) = report.contact_sheet_path {
                            let preview_fname = format!("repair_{}.jpg", job.id);
                            if let Err(e) = std::fs::create_dir_all(&self.scheduler.previews.preview_dir) {
                                eprintln!("[media-shack] failed to create preview dir for repair contact sheet: {e}");
                            } else {
                                let dst = self.scheduler.previews.preview_dir.join(&preview_fname);
                                if let Err(e) = std::fs::copy(sheet, &dst) {
                                    eprintln!("[media-shack] failed to copy repair contact sheet for {}: {e}", job.id);
                                } else {
                                    cur.preview_sheet_filename = Some(preview_fname);
                                }
                            }
                        }
                        if let Some(ref out_file) = report.output_path {
                            cur.output_path = Some(out_file.clone());
                            cur.output_bytes = std::fs::metadata(out_file).ok().map(|m| m.len());
                        }
                        cur.error = (!item_recovered).then(|| report.honest_summary.clone());
                        cur.report = Some(report);
                    }
                    Err(e) => {
                        cur.status = "failed".to_string();
                        cur.error = Some(e);
                    }
                }
                cur.updated_at = Utc::now().timestamp();
                item_recovered
            })?;
            if did_recover {
                recovered += 1;
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok(recovered)
    }

    pub fn export_tab_repair_report(
        &self,
        job_id: &str,
        dest_path: &str,
        format: &str,
    ) -> Result<(), String> {
        let rmap: HashMap<String, TabRepairItemState> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_repair_items")?;
        let rec = rmap
            .get(job_id)
            .ok_or_else(|| "No repair record found for this item.".to_string())?;
        let report = rec
            .report
            .as_ref()
            .ok_or_else(|| "Run repair before exporting a recovery report.".to_string())?;
        recovery::validate_report_destination(Path::new(&report.input_path), Path::new(dest_path))?;
        let content = if format == "json" {
            serde_json::to_string_pretty(report).map_err(|e| e.to_string())?
        } else {
            recovery::format_recovery_human(report)
        };
        std::fs::write(dest_path, content).map_err(|e| format!("Failed writing report: {e}"))
    }

    pub fn run_standalone_repair_diagnosis(
        &self,
        input_path: &str,
    ) -> Result<DiagnosisReport, String> {
        recovery::diagnose_file(Path::new(input_path), None)
    }

    pub fn run_standalone_repair_execute(
        &self,
        input_path: &str,
        reference_paths: &[String],
        video_only: bool,
        deep_scan: bool,
        timeout_secs: u64,
    ) -> Result<RecoveryReport, String> {
        let ts = self.scheduler.refresh_tools(false);
        let caps = ts.capabilities.ok_or_else(|| {
            "FFmpeg and ffprobe are required before running recovery.".to_string()
        })?;
        let ffmpeg = PathBuf::from(&caps.ffmpeg_path);
        let ffprobe = PathBuf::from(&caps.ffprobe_path);
        let in_p = PathBuf::from(input_path);
        let out_p = recovery::reserve_collision_safe_recovery_output(&in_p, None);
        let opts = RecoveryOptions {
            input_path: in_p,
            reference_paths: reference_paths.iter().map(PathBuf::from).collect(),
            output_path: out_p,
            video_only,
            deep_scan,
            timeout_secs: timeout_secs.max(30),
            generate_contact_sheet: true,
        };
        recovery::recover_file(&opts, &ffmpeg, &ffprobe, None)
    }

    pub fn verify_file_integrity(
        &self,
        file_key: &str,
        full_decode: bool,
    ) -> Result<IntegrityCheckRecord, String> {
        let (ff, fp) = self.tool_paths();
        verify_file_integrity(
            &self.scheduler.db,
            ff.as_deref(),
            fp.as_deref(),
            file_key,
            full_decode,
        )
    }

    pub fn verify_files_integrity_batch(
        &self,
        file_keys: &[String],
        full_decode: bool,
    ) -> Result<TaskRecord, String> {
        if file_keys.is_empty() {
            return Err("Select at least one file to verify.".to_string());
        }
        let task = self.task_manager.enqueue_task(
            "verify_integrity_batch",
            "integrity",
            file_keys.to_vec(),
            3,
            "disk_io",
            serde_json::json!({ "count": file_keys.len(), "full_decode": full_decode }),
        )?;
        let (cancel, pause) = self.task_manager.register_control_flags(&task.id);
        let db = self.scheduler.db.clone();
        let tm = self.task_manager.clone();
        let (ff_opt, fp_opt) = self.tool_paths();
        let keys = file_keys.to_vec();
        let tid = task.id.clone();
        let attempt_gen = task.attempt_generation;
        let sched = self.scheduler.clone();
        sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        std::thread::spawn(move || {
            let Some(_permit) = tm.acquire_resource_permit("disk_io", Some(&cancel)) else {
                let _ = tm.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    "canceled",
                    0.0,
                    Some("Canceled before start"),
                    None,
                );
                sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                return;
            };
            let total = keys.len().max(1);
            let mut result = crate::integrity::IntegrityBatchOutcome::default();
            for (idx, fk) in keys.iter().enumerate() {
                while pause.load(std::sync::atomic::Ordering::Relaxed)
                    && !cancel.load(std::sync::atomic::Ordering::Relaxed)
                {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = tm.update_task_progress_for_attempt(
                        &tid,
                        attempt_gen,
                        "canceled",
                        (idx as f64 / total as f64) * 100.0,
                        Some("Canceled"),
                        None,
                    );
                    sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                    return;
                }
                match crate::integrity::verify_file_integrity_with_cancel(
                    &db,
                    ff_opt.as_deref(),
                    fp_opt.as_deref(),
                    fk,
                    full_decode,
                    None,
                    None,
                    Some(&cancel),
                ) {
                    Ok(rec) => result.observe(Ok(&rec.status)),
                    Err(_) if cancel.load(std::sync::atomic::Ordering::Relaxed) => {
                        let _ = tm.update_task_progress_for_attempt(
                            &tid,
                            attempt_gen,
                            "canceled",
                            (idx as f64 / total as f64) * 100.0,
                            Some("Canceled"),
                            None,
                        );
                        sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                        return;
                    }
                    Err(err) => result.observe(Err(&err)),
                }
                let pct = ((idx + 1) as f64 / total as f64) * 100.0;
                let label = format!("{}/{total} checked", idx + 1);
                let _ = tm.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    "running",
                    pct,
                    Some(&label),
                    None,
                );
                sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
            }
            let (state, summary) = result.result();
            let _ = tm.update_task_progress_for_attempt(
                &tid,
                attempt_gen,
                state,
                100.0,
                Some(&summary),
                (state != "completed").then_some(summary.as_str()),
            );
            sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
            sched.emit_snapshot_changed();
        });
        Ok(task)
    }

    pub fn export_checksum_manifest(
        &self,
        dest_path: &str,
        format: &str,
        file_keys: Option<&[String]>,
    ) -> Result<usize, String> {
        export_checksum_manifest_file(&self.scheduler.db, Path::new(dest_path), format, file_keys)
    }

    pub fn list_integrity_history(
        &self,
        limit: usize,
    ) -> Result<Vec<IntegrityCheckRecord>, String> {
        list_integrity_history(&self.scheduler.db, limit)
    }

    pub fn create_par2_parity(
        &self,
        target_path: &str,
        redundancy_pct: u32,
    ) -> Result<String, String> {
        create_par2_parity_if_available(Path::new(target_path), redundancy_pct)
    }
}

#[cfg(test)]
mod repair_concurrency_tests {
    use super::*;
    use crate::models::{JobStatus, TabType};
    use std::sync::Barrier;
    use uuid::Uuid;

    #[test]
    fn diagnosis_is_tab_scoped_and_preserves_partial_recovery() {
        let tmp = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(tmp.path().join("db")).unwrap();
        let q = svc.create_queue_tab(Some("Repair".into()), Some(TabType::Repair)).unwrap();
        let mut job = crate::app_service::build_mock_job(
            &q.id, "fixture", 0, "damaged.mp4", "h264", 64, 64, 2.0, 5000, 100,
            JobStatus::Listed, &q.recipe, 0,
        );
        job.source_path = tmp.path().join("damaged.mp4").to_string_lossy().into_owned();
        std::fs::write(&job.source_path, b"damaged container").unwrap();
        svc.scheduler.db.upsert_job(&job).unwrap();
        let path = tmp.path().join("recovered.mp4").to_string_lossy().into_owned();
        svc.update_tab_repair_items(|items| {
            items.insert(job.id.clone(), TabRepairItemState {
                job_id: job.id.clone(), queue_id: q.id.clone(), status: "partial".into(),
                diagnosis: None, report: None, error: None, output_path: Some(path.clone()),
                output_bytes: Some(120), preview_sheet_filename: None, updated_at: 0,
            });
        }).unwrap();
        assert!(svc.run_tab_repair_diagnosis("foreign", &job.id).is_err());
        let item = svc.run_tab_repair_diagnosis(&q.id, &job.id).unwrap();
        assert_eq!(item.status, "partial");
        assert_eq!(item.output_path, Some(path));
        assert_eq!(item.output_bytes, Some(120));
    }

    #[test]
    fn concurrent_ws_tab_repair_items_updates_preserve_all_entries() {
        let dir = std::env::temp_dir().join(format!("ms-repair-race-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let svc = Arc::new(AppService::new_for_test(dir.clone()).expect("svc"));

        let worker_count = 8usize;
        let updates_per_worker = 4usize;
        let barrier = Arc::new(Barrier::new(worker_count));
        let mut handles = Vec::with_capacity(worker_count);

        for worker in 0..worker_count {
            let svc_c = svc.clone();
            let barrier_c = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier_c.wait();
                for step in 0..updates_per_worker {
                    let jid = format!("job-{worker}-{step}");
                    svc_c
                        .update_tab_repair_items(|map| {
                            map.insert(
                                jid.clone(),
                                TabRepairItemState {
                                    job_id: jid.clone(),
                                    queue_id: "q-repair".to_string(),
                                    status: "diagnosed".to_string(),
                                    diagnosis: None,
                                    report: None,
                                    error: None,
                                    output_path: None,
                                    output_bytes: None,
                                    preview_sheet_filename: None,
                                    updated_at: Utc::now().timestamp(),
                                },
                            );
                        })
                        .expect("serialized update");
                }
            }));
        }

        for h in handles {
            h.join().expect("worker thread panicked");
        }

        let items = svc.get_tab_repair_items();
        assert_eq!(items.len(), worker_count * updates_per_worker);
        for worker in 0..worker_count {
            for step in 0..updates_per_worker {
                let jid = format!("job-{worker}-{step}");
                assert_eq!(items.get(&jid).map(|s| s.status.as_str()), Some("diagnosed"));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
