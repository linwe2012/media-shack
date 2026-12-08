use super::AppService;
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

impl AppService {
    pub fn get_tab_repair_items(&self) -> HashMap<String, TabRepairItemState> {
        self.scheduler
            .db
            .get_workspace_json("ws_tab_repair_items")
            .unwrap_or_default()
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
        if job.source_path.starts_with("mock://") {
            return Err("Cannot diagnose synthetic mock clip; add real local files.".to_string());
        }
        let mut repair_map: HashMap<String, TabRepairItemState> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_repair_items")?;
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
        repair_map.insert(job_id.to_string(), rec.clone());
        self.scheduler
            .db
            .set_workspace_json("ws_tab_repair_items", &repair_map)?;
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

        let mut repair_map: HashMap<String, TabRepairItemState> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_repair_items")?;
        let mut recovered = 0usize;
        for jid in job_ids {
            let Some(job) = self.scheduler.db.get_job(jid)? else {
                continue;
            };
            if job.source_path.starts_with("mock://") {
                continue;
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
            match recovery::recover_file(&opts, &ffmpeg, &ffprobe, None) {
                Ok(report) => {
                    cur.diagnosis = Some(report.diagnosis.clone());
                    cur.status = if report.overall_status == "unrecoverable" {
                        "failed".to_string()
                    } else {
                        recovered += 1;
                        report.overall_status.clone()
                    };
                    if let Some(ref sheet) = report.contact_sheet_path {
                        let preview_fname = format!("repair_{}.jpg", job.id);
                        let _ = std::fs::create_dir_all(&self.scheduler.previews.preview_dir);
                        let dst = self.scheduler.previews.preview_dir.join(&preview_fname);
                        if std::fs::copy(sheet, &dst).is_ok() {
                            cur.preview_sheet_filename = Some(preview_fname);
                        }
                    }
                    if let Some(ref out_file) = report.output_path {
                        cur.output_path = Some(out_file.clone());
                        cur.output_bytes = std::fs::metadata(out_file).ok().map(|m| m.len());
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
        }
        self.scheduler
            .db
            .set_workspace_json("ws_tab_repair_items", &repair_map)?;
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
            let mut ok_cnt = 0usize;
            let mut fail_cnt = 0usize;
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
                match verify_file_integrity(
                    &db,
                    ff_opt.as_deref(),
                    fp_opt.as_deref(),
                    fk,
                    full_decode,
                ) {
                    Ok(rec) if rec.status == "valid" => ok_cnt += 1,
                    _ => fail_cnt += 1,
                }
                let pct = ((idx + 1) as f64 / total as f64) * 100.0;
                let label = format!(
                    "{}/{total} verified ({ok_cnt} ok, {fail_cnt} flagged)",
                    idx + 1
                );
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
            let summary = format!("Verified {total} file(s): {ok_cnt} valid, {fail_cnt} flagged");
            let _ = tm.update_task_progress_for_attempt(
                &tid,
                attempt_gen,
                "completed",
                100.0,
                Some(&summary),
                None,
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
