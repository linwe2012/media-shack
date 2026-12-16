use crate::models::*;
use crate::planner::{
    build_track_plan, probe_file, resolve_destination_path_with_config,
};
use crate::platform::{capture_file_identity, disk_space_for_path};
pub use crate::queue_ops::{
    enqueue_jobs_in_db, replace_original_with_completed_output_in_db, BatchResolveItemResult,
    BatchResolveResult, PendingJobPatch, StartQueueResponse,
};
use crate::scheduler::Scheduler;
use chrono::Utc;
pub use media_shack_core::app_service::{
    CommitImportItem, DevSandboxState, JobComparisonAvailability, QueueSettingsPatch,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{ipc::Response, Emitter, State};
use uuid::Uuid;

#[tauri::command]
pub fn resume_pending_probes(state: State<'_, AppState>) -> Result<usize, String> {
    state.service.resume_pending_probes(0)
}

#[tauri::command]
pub fn reload_ffprobe_data(
    state: State<'_, AppState>,
    queue_id: Option<String>,
    job_ids: Option<Vec<String>>,
) -> Result<usize, String> {
    state
        .service
        .reload_ffprobe_data(queue_id.as_deref(), job_ids.as_deref())
}

static TAB_REPAIR_ITEMS_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static ACTIVE_REPAIR_DIAG_QUEUES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static ACTIVE_REPAIR_EXEC_QUEUES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static ACTIVE_TAB_REPAIR_DIAG_JOBS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static ACTIVE_TAB_REPAIR_EXEC_JOBS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static ACTIVE_TAB_WATERMARK_QUEUES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn tab_repair_items_lock() -> &'static Mutex<()> {
    TAB_REPAIR_ITEMS_LOCK.get_or_init(|| Mutex::new(()))
}

struct ActiveKeyGuard {
    set: &'static OnceLock<Mutex<HashSet<String>>>,
    keys: Vec<String>,
}

impl ActiveKeyGuard {
    fn try_acquire(set: &'static OnceLock<Mutex<HashSet<String>>>, key: String) -> Option<Self> {
        let mut guard = set.get_or_init(|| Mutex::new(HashSet::new())).lock().ok()?;
        if !guard.insert(key.clone()) {
            return None;
        }
        Some(Self { set, keys: vec![key] })
    }

    fn try_acquire_many(
        set: &'static OnceLock<Mutex<HashSet<String>>>,
        keys: &[String],
    ) -> Option<Self> {
        let mut guard = set.get_or_init(|| Mutex::new(HashSet::new())).lock().ok()?;
        let mut acquired = Vec::new();
        for k in keys {
            if guard.insert(k.clone()) {
                acquired.push(k.clone());
            }
        }
        if acquired.is_empty() {
            return None;
        }
        Some(Self { set, keys: acquired })
    }
}

impl Drop for ActiveKeyGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.get_or_init(|| Mutex::new(HashSet::new())).lock() {
            for k in &self.keys {
                guard.remove(k);
            }
        }
    }
}

pub struct AppState {
    pub service: Arc<media_shack_core::AppService>,
    pub scheduler: Arc<Scheduler>,
    pub comparison_decoder: Arc<media_shack_core::mpv_decoder::MpvFramePairDecoder>,
    pub comparison_decoder_users: Mutex<usize>,
    pub task_manager: Arc<crate::tasks::TaskManager>,
    pub active_scans: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub _instance_lock: Arc<Mutex<Option<crate::platform::InstanceLock>>>,
}

#[tauri::command]
pub async fn get_snapshot(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.snapshot())
        .await
        .map_err(|e| format!("get_snapshot task failed: {e}"))?
}

#[tauri::command]
pub fn get_ui_filters(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    state.service.get_ui_filters()
}

#[tauri::command]
pub fn save_ui_filters(
    state: State<'_, AppState>,
    section: String,
    value: serde_json::Value,
) -> Result<(), String> {
    state.service.save_ui_filters(&section, value)
}

#[tauri::command]
pub async fn locate_ffmpeg_tools(
    state: State<'_, AppState>,
    ffmpeg_path: Option<String>,
    ffprobe_path: Option<String>,
    tools_dir: Option<String>,
    reset_to_auto: Option<bool>,
) -> Result<ToolStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.locate_ffmpeg_tools(
            ffmpeg_path.as_deref(),
            ffprobe_path.as_deref(),
            tools_dir.as_deref(),
            reset_to_auto.unwrap_or(false),
        )
    })
    .await
    .map_err(|e| format!("locate_ffmpeg_tools task failed: {e}"))?
}

#[tauri::command]
pub async fn recheck_tools(state: State<'_, AppState>) -> Result<ToolStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || Ok(svc.recheck_tools()))
        .await
        .map_err(|e| format!("recheck_tools task failed: {e}"))?
}

#[tauri::command]
pub fn get_ffmpeg_source_mode(state: State<'_, AppState>) -> String {
    state.service.ffmpeg_source_mode().to_string()
}

#[tauri::command]
pub async fn use_managed_ffmpeg_tools(state: State<'_, AppState>) -> Result<ToolStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.use_managed_ffmpeg_tools())
        .await
        .map_err(|e| format!("use_managed_ffmpeg_tools task failed: {e}"))?
}

#[tauri::command]
pub fn get_system_cpu_times() -> Option<media_shack_core::platform::SystemCpuTimes> {
    media_shack_core::platform::sample_system_cpu_times()
}

#[tauri::command]
pub async fn get_resource_catalog(
    state: State<'_, AppState>,
) -> Result<media_shack_core::resources::ResourceCatalogStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.get_resource_catalog())
        .await
        .map_err(|e| format!("get_resource_catalog task failed: {e}"))
}

#[tauri::command]
pub async fn download_resource(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    resource_id: String,
    force: Option<bool>,
) -> Result<media_shack_core::resources::ResourceDownloadOutcome, String> {
    let svc = state.service.clone();
    let force_dl = force.unwrap_or(false);
    tokio::task::spawn_blocking(move || {
        let cb = |p: &media_shack_core::intelligence::ModelDownloadProgress| {
            let _ = app.emit("model-download-progress", p);
        };
        svc.download_resource_with_progress(&resource_id, force_dl, Some(&cb))
    })
    .await
    .map_err(|e| format!("download_resource task failed: {e}"))?
}

#[tauri::command]
pub fn create_queue_tab(
    state: State<'_, AppState>,
    name: Option<String>,
    tab_type: Option<TabType>,
) -> Result<QueueTab, String> {
    state.service.create_queue_tab(name, tab_type)
}

#[cfg(feature = "stress-tools")]
pub use crate::stress_tools::create_mock_organize_stress_tab;

#[cfg(not(feature = "stress-tools"))]
#[tauri::command]
pub async fn create_mock_organize_stress_tab(
    _state: State<'_, AppState>,
    _count: Option<usize>,
) -> Result<QueueTab, String> {
    Err("Mock stress tools are disabled in this build (rebuild with --features stress-tools)."
        .to_string())
}

#[tauri::command]
pub fn rename_queue_tab(
    state: State<'_, AppState>,
    queue_id: String,
    name: String,
) -> Result<(), String> {
    state.service.rename_queue_tab(&queue_id, &name)
}

#[tauri::command]
pub fn delete_queue_tab(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state.service.delete_queue_tab(&queue_id)
}

#[tauri::command]
pub fn select_queue_tab(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state.service.select_queue_tab(&queue_id)?;
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub async fn set_queue_tab_type(
    state: State<'_, AppState>,
    queue_id: String,
    tab_type: TabType,
) -> Result<QueueTab, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.set_queue_tab_type(&queue_id, tab_type))
        .await
        .map_err(|e| format!("set_queue_tab_type task failed: {e}"))?
}

#[tauri::command]
pub fn update_repair_session(
    state: State<'_, AppState>,
    queue_id: String,
    input_path: String,
    reference_paths: Vec<String>,
    output_path: Option<String>,
    video_only: bool,
    deep_scan: bool,
    timeout_secs: u64,
) -> Result<RepairJobRecord, String> {
    let existing = state.scheduler.db.get_repair_session(&queue_id)?;
    let input_changed = existing
        .as_ref()
        .map(|e| e.input_path != input_path)
        .unwrap_or(true);
    let rec = RepairJobRecord {
        queue_id,
        input_path,
        reference_paths,
        output_path,
        video_only,
        deep_scan,
        timeout_secs: timeout_secs.clamp(10, 3600),
        status: if input_changed {
            "idle".to_string()
        } else {
            existing
                .as_ref()
                .map(|e| e.status.clone())
                .unwrap_or_else(|| "idle".to_string())
        },
        diagnosis: if input_changed {
            None
        } else {
            existing.as_ref().and_then(|e| e.diagnosis.clone())
        },
        report: if input_changed {
            None
        } else {
            existing.as_ref().and_then(|e| e.report.clone())
        },
        progress: None,
        error: None,
        preview_sheet_filename: if input_changed {
            None
        } else {
            existing.and_then(|e| e.preview_sheet_filename)
        },
        updated_at: Utc::now().timestamp(),
    };
    state.scheduler.db.upsert_repair_session(&rec)?;
    state.scheduler.emit_snapshot_changed();
    Ok(rec)
}

#[tauri::command]
pub fn run_repair_diagnosis(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    let Some(run_guard) = ActiveKeyGuard::try_acquire(&ACTIVE_REPAIR_DIAG_QUEUES, queue_id.clone())
    else {
        return Ok(());
    };
    let mut rec = state
        .scheduler
        .db
        .get_repair_session(&queue_id)?
        .ok_or_else(|| "Select a damaged video file first.".to_string())?;
    if rec.input_path.trim().is_empty() {
        return Err("Select a damaged video file first.".to_string());
    }
    rec.status = "diagnosing".to_string();
    rec.error = None;
    rec.updated_at = Utc::now().timestamp();
    state.scheduler.db.upsert_repair_session(&rec)?;
    state.scheduler.emit_snapshot_changed();

    let sched = state.scheduler.clone();
    std::thread::spawn(move || {
        let _run_guard = run_guard;
        let sched_ev = sched.clone();
        let qid_ev = queue_id.clone();
        let cb: crate::recovery::ProgressCallback = Arc::new(move |p| {
            sched_ev.emit_event(
                "repair_progress",
                serde_json::json!({ "queue_id": qid_ev, "progress": p }),
            );
        });
        let res = crate::recovery::diagnose_file(Path::new(&rec.input_path), Some(&cb));
        match res {
            Ok(diag) => {
                rec.diagnosis = Some(diag);
                rec.status = "diagnosed".to_string();
                rec.error = None;
            }
            Err(err) => {
                rec.status = "failed".to_string();
                rec.error = Some(err);
            }
        }
        rec.progress = None;
        rec.updated_at = Utc::now().timestamp();
        let _ = sched.db.upsert_repair_session(&rec);
        sched.emit_snapshot_changed();
    });
    Ok(())
}

#[tauri::command]
pub fn start_video_repair(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    let Some(run_guard) = ActiveKeyGuard::try_acquire(&ACTIVE_REPAIR_EXEC_QUEUES, queue_id.clone())
    else {
        return Ok(());
    };
    let mut rec = state
        .scheduler
        .db
        .get_repair_session(&queue_id)?
        .ok_or_else(|| "Select a damaged video file first.".to_string())?;
    if rec.input_path.trim().is_empty() {
        return Err("Select a damaged video file first.".to_string());
    }
    let ts = state.scheduler.refresh_tools(false);
    let caps = ts
        .capabilities
        .ok_or_else(|| "FFmpeg and ffprobe are required before running recovery.".to_string())?;
    let ffmpeg = PathBuf::from(&caps.ffmpeg_path);
    let ffprobe = PathBuf::from(&caps.ffprobe_path);

    let in_p = PathBuf::from(&rec.input_path);
    let out_p = rec
        .output_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::recovery::reserve_collision_safe_recovery_output(&in_p, None));
    crate::recovery::validate_recovery_output_path(&in_p, &out_p)?;
    rec.output_path = Some(out_p.to_string_lossy().to_string());
    rec.status = "recovering".to_string();
    rec.error = None;
    rec.updated_at = Utc::now().timestamp();
    state.scheduler.db.upsert_repair_session(&rec)?;
    state.scheduler.emit_snapshot_changed();

    let opts = crate::recovery::RecoveryOptions {
        input_path: in_p,
        reference_paths: rec.reference_paths.iter().map(PathBuf::from).collect(),
        output_path: out_p,
        video_only: rec.video_only,
        deep_scan: rec.deep_scan,
        timeout_secs: rec.timeout_secs.max(30),
        generate_contact_sheet: true,
    };

    let sched = state.scheduler.clone();
    std::thread::spawn(move || {
        let _run_guard = run_guard;
        let sched_ev = sched.clone();
        let qid_ev = queue_id.clone();
        let cb: crate::recovery::ProgressCallback = Arc::new(move |p| {
            sched_ev.emit_event(
                "repair_progress",
                serde_json::json!({ "queue_id": qid_ev, "progress": p }),
            );
        });
        match crate::recovery::recover_file(&opts, &ffmpeg, &ffprobe, Some(&cb)) {
            Ok(report) => {
                rec.diagnosis = Some(report.diagnosis.clone());
                rec.status = if report.overall_status == "unrecoverable" {
                    "failed".to_string()
                } else {
                    report.overall_status.clone()
                };
                if let Some(ref sheet) = report.contact_sheet_path {
                    let preview_fname = format!("repair_{queue_id}.jpg");
                    let _ = std::fs::create_dir_all(&sched.previews.preview_dir);
                    let dst = sched.previews.preview_dir.join(&preview_fname);
                    if std::fs::copy(sheet, &dst).is_ok() {
                        rec.preview_sheet_filename = Some(preview_fname);
                    }
                }
                if report.overall_status != "unrecoverable" {
                    if let Some(ref recovered_out) = report.output_path {
                        let details = serde_json::json!({
                            "strategy": report.selected_strategy,
                            "overall_status": report.overall_status,
                            "segments": report.segments.len(),
                        });
                        let _ = crate::catalog::register_derived_file(
                            &sched.db,
                            &report.input_path,
                            Path::new(recovered_out),
                            "recovered_from",
                            details,
                            true,
                            Some(&ffprobe),
                        );
                    }
                }
                rec.report = Some(report);
                rec.error = None;
            }
            Err(err) => {
                rec.status = "failed".to_string();
                rec.error = Some(err);
            }
        }
        rec.progress = None;
        rec.updated_at = Utc::now().timestamp();
        let _ = sched.db.upsert_repair_session(&rec);
        sched.emit_snapshot_changed();
    });
    Ok(())
}

#[tauri::command]
pub async fn export_repair_report(
    state: State<'_, AppState>,
    queue_id: String,
    dest_path: String,
    format: String,
) -> Result<(), String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let rec = db
            .get_repair_session(&queue_id)?
            .ok_or_else(|| "No repair session found for tab.".to_string())?;
        let report = rec
            .report
            .ok_or_else(|| "Run repair before exporting a full recovery report.".to_string())?;
        crate::recovery::validate_report_destination(
            Path::new(&report.input_path),
            Path::new(&dest_path),
        )?;
        let content = if format == "json" {
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        } else {
            crate::recovery::format_recovery_human(&report)
        };
        std::fs::write(&dest_path, content).map_err(|e| format!("Failed writing report: {e}"))?;
        Ok(())
    })
    .await
    .map_err(|e| format!("export_repair_report task failed: {e}"))?
}

#[tauri::command]
pub async fn update_queue_settings(
    state: State<'_, AppState>,
    queue_id: String,
    patch: QueueSettingsPatch,
) -> Result<QueueTab, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.update_queue_settings(&queue_id, patch))
        .await
        .map_err(|e| format!("update_queue_settings task failed: {e}"))?
}

#[tauri::command]
pub async fn preview_ffmpeg_command(
    state: State<'_, AppState>,
    queue_id: String,
    job_id: Option<String>,
) -> Result<String, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.preview_ffmpeg_command(&queue_id, job_id.as_deref()))
        .await
        .map_err(|e| format!("preview_ffmpeg_command task failed: {e}"))?
}

#[tauri::command]
pub fn preview_listed_job(
    state: State<'_, AppState>,
    queue_id: String,
    job_id: String,
) -> Result<LiveJobPreview, String> {
    state.service.preview_listed_job(&queue_id, &job_id)
}

#[tauri::command]
pub async fn apply_queue_settings_to_waiting(
    state: State<'_, AppState>,
    queue_id: String,
    job_ids: Option<Vec<String>>,
) -> Result<usize, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.apply_queue_settings_to_waiting(&queue_id, job_ids.as_deref())
    })
    .await
    .map_err(|e| format!("apply_queue_settings_to_waiting task failed: {e}"))?
}

#[tauri::command]
pub fn save_named_preset(
    state: State<'_, AppState>,
    name: String,
    recipe: EncodeRecipe,
    id: Option<String>,
    playground_only: Option<bool>,
) -> Result<NamedPreset, String> {
    if id.is_none() && playground_only.is_none() {
        state.service.save_named_preset(&name, &recipe)
    } else {
        state.service.save_named_preset_with_options(
            id.as_deref(),
            &name,
            &recipe,
            playground_only.unwrap_or(false),
        )
    }
}

#[tauri::command]
pub fn set_named_preset_playground_only(
    state: State<'_, AppState>,
    id: String,
    playground_only: bool,
) -> Result<NamedPreset, String> {
    state
        .service
        .set_named_preset_playground_only(&id, playground_only)
}

#[tauri::command]
pub fn delete_named_preset(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.service.delete_named_preset(&id)
}

#[tauri::command]
pub fn save_profile_from_queue(
    state: State<'_, AppState>,
    queue_id: String,
    name: String,
    existing_profile_id: Option<String>,
) -> Result<Profile, String> {
    state
        .service
        .save_profile_from_queue(&queue_id, &name, existing_profile_id.as_deref())
}

#[tauri::command]
pub fn delete_profile(state: State<'_, AppState>, profile_id: String) -> Result<(), String> {
    state.service.delete_profile(&profile_id)
}

#[tauri::command]
pub fn select_profile_for_queue(
    state: State<'_, AppState>,
    queue_id: String,
    profile_id: Option<String>,
) -> Result<QueueTab, String> {
    let pid = profile_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    state.service.apply_profile_to_queue(&queue_id, pid)
}

#[tauri::command]
pub async fn start_import_scan(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    paths: Vec<String>,
    recursive: Option<bool>,
    destination_root_override: Option<String>,
    defer_probe: Option<bool>,
) -> Result<ImportScanResult, String> {
    let svc = state.service.clone();
    let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let app_handle = app.clone();
    let progress_queue = queue_id.clone();
    tokio::task::spawn_blocking(move || {
        svc.start_import_scan_sync(
            &queue_id,
            &path_bufs,
            recursive,
            destination_root_override.as_deref(),
            defer_probe,
            move |prog| {
                let _ = app_handle.emit("import_scan_progress", serde_json::json!({
                    "queue_id": progress_queue, "phase": prog.phase, "discovered": prog.discovered,
                    "probed": prog.probed, "total": prog.total, "current_file": prog.current_file
                }));
            },
        )
    })
    .await
    .map_err(|e| format!("Scan task failed: {e}"))?
}

#[tauri::command]
pub fn cancel_import_scan(state: State<'_, AppState>, queue_id: String) -> bool {
    state.service.cancel_tab_import(&queue_id)
}

#[tauri::command]
pub async fn commit_staged_import(
    state: State<'_, AppState>,
    queue_id: String,
    destination_root: String,
    recipe: EncodeRecipe,
    items: Vec<CommitImportItem>,
) -> Result<Vec<JobRecord>, String> {
    let service = state.service.clone();
    tokio::task::spawn_blocking(move || {
        service.commit_staged_import(&queue_id, &destination_root, recipe, items)
    })
    .await
    .map_err(|e| format!("Import task failed: {e}"))?
}

#[tauri::command]
pub fn update_pending_job(
    state: State<'_, AppState>,
    job_id: String,
    patch: PendingJobPatch,
) -> Result<JobRecord, String> {
    state.service.update_pending_job(&job_id, patch)
}

#[tauri::command]
pub fn reorder_jobs(
    state: State<'_, AppState>,
    queue_id: String,
    ordered_job_ids: Vec<String>,
) -> Result<(), String> {
    state.service.reorder_jobs(&queue_id, &ordered_job_ids)
}

#[tauri::command]
pub async fn remove_pending_jobs(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
) -> Result<usize, String> {
    let service = state.service.clone();
    tokio::task::spawn_blocking(move || service.remove_pending_jobs(&job_ids))
        .await
        .map_err(|e| format!("remove_pending_jobs task failed: {e}"))?
}

#[tauri::command]
pub async fn start_queue(
    state: State<'_, AppState>,
    queue_id: String,
    consent_confirmed: Option<bool>,
    consent_batch_id: Option<String>,
    selected_job_ids: Option<Vec<String>>,
) -> Result<crate::queue_ops::StartQueueResponse, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        let reviewed = if consent_confirmed == Some(true) {
            Some(consent_batch_id.as_deref().ok_or("Cleanup approval expired. Review the queue again.")?)
        } else {
            None
        };
        svc.start_queue(&queue_id, reviewed, selected_job_ids)
    })
    .await
    .map_err(|e| format!("start_queue task failed: {e}"))?
}

/// Enqueue only the explicitly checked items from the tab's Video List using the tab's active Queue Setup.
/// Unselected items stay untouched in the Video List (`JobStatus::Listed`).
#[tauri::command]
pub async fn enqueue_jobs(
    state: State<'_, AppState>,
    queue_id: String,
    job_ids: Vec<String>,
    start_now: Option<bool>,
    consent_confirmed: Option<bool>,
    consent_batch_id: Option<String>,
) -> Result<StartQueueResponse, String> {
    let _ = start_now; // Adding items starts processing automatically.
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        let reviewed = if consent_confirmed == Some(true) {
            Some(consent_batch_id.as_deref().ok_or("Cleanup approval expired. Review the queue again.")?)
        } else {
            None
        };
        svc.enqueue_jobs(&queue_id, &job_ids, reviewed)
    })
    .await
    .map_err(|e| format!("enqueue_jobs task failed: {e}"))?
}

/// Remove items from the Encode Queue back to their tab's Video List (`JobStatus::Listed`),
/// optionally moving unused encoded outputs / canceled partials to Trash (`Some(true)`)
/// or deleting them permanently (`Some(false)`).
#[tauri::command]
pub async fn dequeue_jobs(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    delete_outputs: Option<bool>,
    progress_request_id: Option<String>,
) -> Result<usize, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        if let Some(request_id) = progress_request_id {
            svc.dequeue_jobs_with_progress(&job_ids, delete_outputs, |progress| {
                let _ = app.emit("output_removal_progress", (request_id.as_str(), progress));
            })
        } else {
            svc.dequeue_jobs_with_cleanup(&job_ids, delete_outputs)
        }
    })
    .await
    .map_err(|e| format!("dequeue_jobs task failed: {e}"))?
}

/// Resume processing for tabs that are paused with waiting/interrupted items in the Encode Queue.
#[tauri::command]
pub fn start_all_ready_queues(
    state: State<'_, AppState>,
    consent_confirmed: Option<bool>,
) -> Result<StartQueueResponse, String> {
    state.service.start_all_ready_queues(consent_confirmed)
}

#[tauri::command]
pub fn pause_after_current(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state.service.pause_after_current(&queue_id)
}

#[tauri::command]
pub fn cancel_current_file(
    state: State<'_, AppState>,
    job_id: Option<String>,
) -> Result<(), String> {
    if let Some(id) = job_id.as_deref() {
        state.service.cancel_job_file(id)
    } else {
        state.service.cancel_current_file()
    }
}

#[tauri::command]
pub fn stop_job(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    state.service.cancel_job_file(&job_id)
}

#[tauri::command]
pub fn stop_all_queue_jobs(state: State<'_, AppState>, queue_id: String) -> Result<usize, String> {
    state.service.stop_all_queue_jobs(&queue_id)
}

#[tauri::command]
pub fn get_parallel_encode_limit(state: State<'_, AppState>) -> usize {
    state.service.get_parallel_encode_limit()
}

#[tauri::command]
pub fn set_parallel_encode_limit(
    state: State<'_, AppState>,
    limit: usize,
) -> Result<usize, String> {
    state.service.set_parallel_encode_limit(limit)
}

#[tauri::command]
pub fn get_queue_recovery_settings(state: State<'_, AppState>) -> Result<(bool, bool), String> {
    state.service.read_queue_recovery_settings()
}

#[tauri::command]
pub fn set_queue_recovery_settings(
    state: State<'_, AppState>,
    auto_retry_interrupted: bool,
    auto_resume_queue: bool,
) -> Result<(bool, bool), String> {
    state
        .service
        .set_queue_recovery_settings(auto_retry_interrupted, auto_resume_queue)
}

#[tauri::command]
pub async fn retry_jobs(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
) -> Result<usize, String> {
    let service = state.service.clone();
    tokio::task::spawn_blocking(move || service.retry_jobs(&job_ids))
        .await
        .map_err(|e| format!("retry_jobs task failed: {e}"))?
}

#[tauri::command]
pub fn retry_jobs_tolerant(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
) -> Result<usize, String> {
    state.service.retry_jobs_tolerant(&job_ids)
}

#[tauri::command]
pub fn retry_job_with_preset(
    state: State<'_, AppState>,
    job_id: String,
    preset_id: String,
    preset_kind: Option<String>,
) -> Result<JobRecord, String> {
    state
        .service
        .retry_job_with_preset(&job_id, &preset_id, preset_kind.as_deref())
}

#[tauri::command]
pub fn requeue_job_with_recipe(
    state: State<'_, AppState>,
    job_id: String,
    recipe: EncodeRecipe,
    compat_overrides: Option<CompatOverrides>,
    destination_path: Option<String>,
) -> Result<JobRecord, String> {
    state
        .service
        .requeue_job_with_recipe(&job_id, recipe, compat_overrides, destination_path)
}

#[tauri::command]
pub fn reveal_output(state: State<'_, AppState>, path: String) -> Result<(), String> {
    state.service.reveal_output(&path)
}

#[tauri::command]
pub fn open_output_player(state: State<'_, AppState>, path: String) -> Result<(), String> {
    state.service.open_in_default_player(&path)
}

#[tauri::command]
pub fn set_volume_reserve(
    state: State<'_, AppState>,
    volume_id: String,
    mount_hint: String,
    reserve_bytes: u64,
) -> Result<(), String> {
    state
        .service
        .set_volume_reserve(&volume_id, &mount_hint, reserve_bytes)
}

#[tauri::command]
pub async fn recheck_volumes(state: State<'_, AppState>) -> Result<(), String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.recheck_volumes())
        .await
        .map_err(|e| format!("recheck_volumes task failed: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn get_cleanup_candidates(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<Vec<CleanupCandidate>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.get_cleanup_candidates(&queue_id))
        .await
        .map_err(|e| format!("get_cleanup_candidates task failed: {e}"))?
}

#[tauri::command]
pub async fn get_replace_original_capabilities(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<DestinationCapabilities, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.get_replace_original_capabilities(&job_id))
        .await
        .map_err(|e| format!("get_replace_original_capabilities task failed: {e}"))?
}

fn emit_file_verification(
    app: &tauri::AppHandle,
    request_id: Option<&str>,
    progress: &crate::queue_ops::OutputRemovalProgress,
) {
    if let Some(id) = request_id {
        let _ = app.emit("output_removal_progress", (id, progress));
    }
}

#[tauri::command]
pub async fn replace_original_with_completed_output(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    permanent_delete: Option<bool>,
    keep_backup: Option<bool>,
    review_token: Option<String>,
    progress_request_id: Option<String>,
) -> Result<JobRecord, String> {
    let svc = state.service.clone();
    let perm = permanent_delete.unwrap_or(false);
    let backup = keep_backup.unwrap_or(false);
    tokio::task::spawn_blocking(move || {
        svc.replace_original_with_verification(
            &job_id,
            perm,
            backup,
            review_token.as_deref(),
            |p| emit_file_verification(&app, progress_request_id.as_deref(), p),
        )
    })
    .await
    .map_err(|e| format!("replace_original_with_completed_output task failed: {e}"))?
}

#[tauri::command]
pub async fn trash_selected_originals(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    allow_permanent_delete: Option<bool>,
    review_tokens: Option<HashMap<String, String>>,
    progress_request_id: Option<String>,
) -> Result<Vec<(String, Result<String, String>)>, String> {
    let svc = state.service.clone();
    let allow_perm = allow_permanent_delete.unwrap_or(false);
    tokio::task::spawn_blocking(move || {
        svc.trash_selected_originals_review_with_progress(
            &job_ids,
            allow_perm,
            review_tokens.as_ref(),
            |ev| {
                if let Some(id) = progress_request_id.as_deref() {
                    let _ = app.emit("review_originals_progress", (id, ev));
                } else {
                    let _ = app.emit("review_originals_progress", ev);
                }
            },
        )
    })
    .await
    .map_err(|e| format!("trash_selected_originals task failed: {e}"))?
}

#[tauri::command]
pub fn request_sample_preview(
    state: State<'_, AppState>,
    job_id: String,
    start_secs: Option<f64>,
) -> Result<SamplePreviewState, String> {
    state.service.request_sample_preview(&job_id, start_secs)
}

#[tauri::command]
pub async fn get_comparison_frame(
    state: State<'_, AppState>,
    media_path: String,
    timestamp_secs: f64,
    full_resolution: bool,
    job_id: Option<String>,
) -> Result<Response, String> {
    let ffmpeg_opt = state.scheduler.tool_status.lock().ok().and_then(|t| {
        t.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffmpeg_path))
    });
    let db = state.scheduler.db.clone();
    let previews = state.scheduler.previews.clone();

    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let target = Path::new(&media_path);
        let matched_job = db.find_job_by_media_path(&media_path, job_id.as_deref())?;

        let storyboards_dir = previews.preview_dir.join("storyboards");
        let _writer = crate::cache_crypto::cache_writer(&db)?;
        let cache_prefs = crate::cache::checked_cache_preferences(&db)?;
        let cache_storyboards = cache_prefs.storyboards;
        let encrypt_caches = cache_prefs.encrypt_image_caches;
        let storyboard_ns = if encrypt_caches {
            "storyboards_enc"
        } else {
            "storyboards"
        };
        let storyboard_ext = if encrypt_caches { "msenc" } else { "jpg" };
        let cache_target = if !full_resolution && cache_storyboards {
            matched_job.as_ref().map(|job| {
                let meta = std::fs::metadata(target).ok();
                let current_size = meta.as_ref().map(|m| m.len()).unwrap_or(job.input_bytes);
                let current_mtime_ns = meta
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or_else(|| {
                        job.source_fingerprint
                            .as_ref()
                            .map(|fp| fp.mtime_ns as u128)
                            .unwrap_or(0)
                    });
                let size_bytes = current_size.to_le_bytes();
                let mtime_ns = current_mtime_ns.to_le_bytes();
                let head_hash = job
                    .source_fingerprint
                    .as_ref()
                    .map(|fp| fp.head_hash.as_str())
                    .unwrap_or("");
                let mut h = blake3::Hasher::new();
                h.update(media_path.as_bytes());
                h.update(&size_bytes);
                h.update(&mtime_ns);
                h.update(head_hash.as_bytes());
                let ts_cs = (timestamp_secs * 100.0).round() as i64;
                h.update(&ts_cs.to_le_bytes());
                let key = h.finalize().to_hex().to_string();
                (
                    key.clone(),
                    job.id.clone(),
                    storyboards_dir.join(format!("{key}.{storyboard_ext}")),
                )
            })
        } else {
            None
        };

        if let Some((ref key, ref jid, ref cp)) = cache_target {
            if cp.is_file() {
                if let Ok(cached) = crate::cache_crypto::read_cache_file_bytes(&db.app_data_dir, cp) {
                    if !cached.is_empty() {
                        let disk_len = std::fs::metadata(cp)
                            .map(|m| m.len())
                            .unwrap_or(cached.len() as u64);
                        crate::cache::register_cache_entry(
                            &db,
                            key,
                            storyboard_ns,
                            cp,
                            Some("job"),
                            Some(jid),
                            disk_len,
                        );
                        return Ok(cached);
                    }
                }
            }
        }

        let ffmpeg_path = ffmpeg_opt.ok_or_else(|| "ffmpeg is not configured".to_string())?;
        // Ensure media_path is either inside previews dir or an active job's source/destination
        let canon = target.canonicalize().map_err(|e| e.to_string())?;
        let preview_canon = previews
            .preview_dir
            .canonicalize()
            .unwrap_or_else(|_| previews.preview_dir.clone());
        if !canon.starts_with(&preview_canon)
            && matched_job.is_none()
            && !db.is_authorized_job_media_path(&media_path, true)?
        {
            return Err("Path is not an authorized preview or job media path.".to_string());
        }

        let decoded = previews.decode_comparison_frame(
            &ffmpeg_path,
            &canon,
            timestamp_secs,
            full_resolution,
        )?;
        if let Some((ref key, ref jid, ref cp)) = cache_target {
            if !decoded.is_empty() {
                let _ = std::fs::create_dir_all(&storyboards_dir);
                {
                    let disk_len = crate::cache_crypto::write_cache_file_atomic(
                        &db.app_data_dir, cp, &decoded, encrypt_caches,
                    )?;
                    crate::cache::register_cache_entry(
                        &db,
                        key,
                        storyboard_ns,
                        cp,
                        Some("job"),
                        Some(jid),
                        disk_len,
                    );
                }
            }
        }
        Ok(decoded)
    })
    .await
    .map_err(|e| format!("get_comparison_frame task failed: {e}"))??;

    Ok(Response::new(bytes))
}

#[tauri::command]
pub fn start_live_preview(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<LivePreviewInfo, String> {
    let ffmpeg_path = state
        .scheduler
        .tool_status
        .lock()
        .ok()
        .and_then(|t| {
            t.capabilities
                .as_ref()
                .map(|c| PathBuf::from(&c.ffmpeg_path))
        })
        .ok_or_else(|| "ffmpeg is not configured".to_string())?;
    let cur_t = state
        .scheduler
        .active_progresses
        .lock()
        .ok()
        .and_then(|m| m.get(&job_id).map(|p| p.out_time_secs))
        .or_else(|| {
            state
                .scheduler
                .active_progress
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|p| p.out_time_secs))
        })
        .unwrap_or(0.0);
    state
        .scheduler
        .previews
        .start_live_preview(ffmpeg_path, job_id, cur_t);
    state
        .scheduler
        .previews
        .live_info
        .lock()
        .map_err(|e| e.to_string())?
        .clone()
        .ok_or_else(|| "Live preview unavailable".to_string())
}

#[tauri::command]
pub fn stop_live_preview(state: State<'_, AppState>) -> Result<(), String> {
    state.scheduler.previews.stop_live_preview();
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub async fn get_live_comparison_bundle(
    state: State<'_, AppState>,
    include_delta: Option<bool>,
    delta_gain: Option<f64>,
) -> Result<LiveComparisonBundle, String> {
    let previews = state.scheduler.previews.clone();
    tokio::task::spawn_blocking(move || {
        Ok(previews.get_live_comparison_bundle(
            include_delta.unwrap_or(false),
            delta_gain.unwrap_or(4.0),
        ))
    })
    .await
    .map_err(|e| format!("get_live_comparison_bundle task failed: {e}"))?
}

#[tauri::command]
pub async fn get_persistent_live_comparison_bundle(
    state: State<'_, AppState>,
    job_id: String,
    timestamp_secs: Option<f64>,
    delta_gain: Option<f64>,
) -> Result<LiveComparisonBundle, String> {
    let sched = state.scheduler.clone();
    let decoder = state.comparison_decoder.clone();
    tokio::task::spawn_blocking(move || {
        let job = sched
            .db
            .get_job(&job_id)?
            .ok_or_else(|| format!("Job not found: {job_id}"))?;
        let (partial, _, current_time) = sched.previews.active_encode_preview_sources(&job_id);
        let (partial_path, _) =
            partial.ok_or_else(|| "Waiting for the encoder to create its output file".to_string())?;
        let target = timestamp_secs.unwrap_or_else(|| (current_time - 0.25).max(0.0));
        let (original, _, encoded, matched_ts) = decoder.decode_pair_at(
            Path::new(&job.source_path),
            &partial_path,
            target,
            target,
            640,
        )?;
        let encoded_jpeg = rgba_frame_to_jpeg(encoded)?;
        let original_jpeg = rgba_frame_to_jpeg(original)?;
        let (delta_data_url, mae_pct, psnr_db) = if let Some(gain) = delta_gain {
            let (delta, mae, psnr) =
                crate::preview::compute_frame_delta_jpeg(&original_jpeg, &encoded_jpeg, gain)?;
            (
                Some(crate::preview::jpeg_data_url(&delta)),
                Some(mae),
                Some(psnr),
            )
        } else {
            (None, None, None)
        };
        Ok(LiveComparisonBundle {
            info: Some(LivePreviewInfo {
                job_id,
                active: true,
                mode: "libmpv_direct".to_string(),
                media_time_secs: matched_ts,
                encoded_secs: current_time.max(matched_ts),
                seek_target_secs: timestamp_secs,
                waiting_first_frame: false,
                frame_seq: 0,
                worker_pid: None,
                limitation: None,
            }),
            matched_ts_secs: Some(matched_ts),
            enc_data_url: Some(crate::preview::jpeg_data_url(&encoded_jpeg)),
            orig_data_url: Some(crate::preview::jpeg_data_url(&original_jpeg)),
            delta_data_url,
            mae_pct,
            psnr_db,
        })
    })
    .await
    .map_err(|e| format!("get_persistent_live_comparison_bundle task failed: {e}"))?
}

/// One explicit stopped-frame inspection for installations without libmpv.
/// This is intentionally command-driven rather than polled, so it never launches
/// recurring FFmpeg processes for live playback.
#[tauri::command]
pub async fn get_live_comparison_snapshot(
    state: State<'_, AppState>,
    job_id: String,
    timestamp_secs: Option<f64>,
    delta_gain: Option<f64>,
) -> Result<LiveComparisonBundle, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let job = sched
            .db
            .get_job(&job_id)?
            .ok_or_else(|| format!("Job not found: {job_id}"))?;
        let (partial, _, current_time) = sched.previews.active_encode_preview_sources(&job_id);
        let (partial_path, _) =
            partial.ok_or_else(|| "The active output file is not available yet".to_string())?;
        let ffmpeg = sched
            .tool_status
            .lock()
            .ok()
            .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)))
            .ok_or_else(|| "ffmpeg is not configured".to_string())?;
        let ts = timestamp_secs.unwrap_or_else(|| (current_time - 0.25).max(0.0));
        let enc_jpeg = sched
            .previews
            .decode_comparison_frame(&ffmpeg, &partial_path, ts, false)?;
        let orig_jpeg = sched
            .previews
            .decode_comparison_frame(&ffmpeg, Path::new(&job.source_path), ts, false)?;
        let (delta_data_url, mae_pct, psnr_db) = if let Some(gain) = delta_gain {
            let (delta, mae, psnr) =
                crate::preview::compute_frame_delta_jpeg(&orig_jpeg, &enc_jpeg, gain)?;
            (
                Some(crate::preview::jpeg_data_url(&delta)),
                Some(mae),
                Some(psnr),
            )
        } else {
            (None, None, None)
        };
        let active = job.status == JobStatus::Encoding;
        Ok(LiveComparisonBundle {
            info: Some(LivePreviewInfo {
                job_id,
                active,
                mode: "ffmpeg_snapshot".to_string(),
                media_time_secs: ts,
                encoded_secs: current_time,
                seek_target_secs: timestamp_secs,
                waiting_first_frame: false,
                frame_seq: 0,
                worker_pid: None,
                limitation: Some(
                    "Still frame inspection; live playback requires a native decoder.".to_string(),
                ),
            }),
            matched_ts_secs: Some(ts),
            enc_data_url: Some(crate::preview::jpeg_data_url(&enc_jpeg)),
            orig_data_url: Some(crate::preview::jpeg_data_url(&orig_jpeg)),
            delta_data_url,
            mae_pct,
            psnr_db,
        })
    })
    .await
    .map_err(|e| format!("get_live_comparison_snapshot task failed: {e}"))?
}

#[tauri::command]
pub fn acquire_persistent_comparison_decoder(state: State<'_, AppState>) -> Result<(), String> {
    let mut users = state.comparison_decoder_users.lock().map_err(|e| e.to_string())?;
    state.comparison_decoder.available()?;
    *users += 1;
    Ok(())
}

#[tauri::command]
pub fn release_persistent_comparison_decoder(state: State<'_, AppState>) -> Result<(), String> {
    let mut users = state.comparison_decoder_users.lock().map_err(|e| e.to_string())?;
    if *users > 0 {
        *users -= 1;
        if *users == 0 { state.comparison_decoder.release(); }
    }
    Ok(())
}

#[tauri::command]
pub async fn seek_live_preview(
    state: State<'_, AppState>,
    job_id: String,
    timestamp_secs: Option<f64>,
    include_delta: Option<bool>,
    delta_gain: Option<f64>,
) -> Result<LiveComparisonBundle, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let ffmpeg_path = sched
            .tool_status
            .lock()
            .ok()
            .and_then(|t| {
                t.capabilities
                    .as_ref()
                    .map(|c| PathBuf::from(&c.ffmpeg_path))
            })
            .ok_or_else(|| "ffmpeg is not configured".to_string())?;
        sched.previews.seek_live_preview(
            ffmpeg_path,
            job_id,
            timestamp_secs,
            include_delta.unwrap_or(false),
            delta_gain.unwrap_or(4.0),
        )
    })
    .await
    .map_err(|e| format!("seek_live_preview task failed: {e}"))?
}

fn rgba_frame_to_jpeg(frame: image::RgbaImage) -> Result<Vec<u8>, String> {
    let mut encoded = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, 88)
        .encode_image(&image::DynamicImage::ImageRgba8(frame))
        .map_err(|e| format!("Unable to encode comparison frame: {e}"))?;
    Ok(encoded)
}

fn decode_pair_with_mpv(
    decoder: &media_shack_core::mpv_decoder::MpvFramePairDecoder,
    source: &Path,
    encoded: &Path,
    orig_ts: f64,
    enc_ts: f64,
    full_resolution: bool,
    include_delta: bool,
    delta_gain: f64,
) -> Result<FrameComparisonPair, String> {
    let max_width = if full_resolution { 1280 } else { 640 };
    let (orig, _, enc, _) =
        decoder.decode_pair_keep_open(source, encoded, orig_ts, enc_ts, max_width)?;
    let orig_jpeg = rgba_frame_to_jpeg(orig)?;
    let enc_jpeg = rgba_frame_to_jpeg(enc)?;
    let (delta_data_url, mae_pct, psnr_db) = if include_delta {
        let (delta, mae, psnr) =
            crate::preview::compute_frame_delta_jpeg(&orig_jpeg, &enc_jpeg, delta_gain)?;
        (
            Some(crate::preview::jpeg_data_url(&delta)),
            Some(mae),
            Some(psnr),
        )
    } else {
        (None, None, None)
    };
    Ok(FrameComparisonPair {
        orig_data_url: crate::preview::jpeg_data_url(&orig_jpeg),
        enc_data_url: crate::preview::jpeg_data_url(&enc_jpeg),
        delta_data_url,
        mae_pct,
        psnr_db,
    })
}

#[tauri::command]
pub async fn get_sample_comparison_pair(
    state: State<'_, AppState>,
    source_path: String,
    encoded_path: String,
    orig_ts: f64,
    enc_ts: f64,
    full_resolution: bool,
    include_delta: bool,
    delta_gain: Option<f64>,
) -> Result<FrameComparisonPair, String> {
    let sched = state.scheduler.clone();
    let decoder = state.comparison_decoder.clone();
    tokio::task::spawn_blocking(move || {
        let preview_canon = sched
            .previews
            .preview_dir
            .canonicalize()
            .unwrap_or_else(|_| sched.previews.preview_dir.clone());
        let validate_path = |raw: &str| -> Result<PathBuf, String> {
            let target = Path::new(raw);
            let canon = target.canonicalize().map_err(|e| e.to_string())?;
            if canon.starts_with(&preview_canon)
                || sched.db.is_authorized_job_media_path(raw, true)?
            {
                Ok(canon)
            } else {
                Err("Path is not an authorized preview or job media path.".to_string())
            }
        };

        let src_canon = validate_path(&source_path)?;
        let enc_canon = validate_path(&encoded_path)?;

        if let Ok(pair) = decode_pair_with_mpv(
            &decoder,
            &src_canon,
            &enc_canon,
            orig_ts,
            enc_ts,
            full_resolution,
            include_delta,
            delta_gain.unwrap_or(4.0),
        ) {
            return Ok(pair);
        }

        let ffmpeg_path = sched
            .tool_status
            .lock()
            .ok()
            .and_then(|t| {
                t.capabilities
                    .as_ref()
                    .map(|c| PathBuf::from(&c.ffmpeg_path))
            })
            .ok_or_else(|| {
                "ffmpeg is not configured and libmpv could not decode this comparison".to_string()
            })?;

        let orig_bytes = sched.previews.decode_comparison_frame(
            &ffmpeg_path,
            &src_canon,
            orig_ts,
            full_resolution,
        )?;
        let enc_bytes = sched.previews.decode_comparison_frame(
            &ffmpeg_path,
            &enc_canon,
            enc_ts,
            full_resolution,
        )?;

        let (delta_data_url, mae_pct, psnr_db) = if include_delta {
            match crate::preview::compute_frame_delta_jpeg(
                &orig_bytes,
                &enc_bytes,
                delta_gain.unwrap_or(4.0),
            ) {
                Ok((dj, mae, psnr)) => (
                    Some(crate::preview::jpeg_data_url(&dj)),
                    Some(mae),
                    Some(psnr),
                ),
                Err(_) => (None, None, None),
            }
        } else {
            (None, None, None)
        };

        Ok(FrameComparisonPair {
            orig_data_url: crate::preview::jpeg_data_url(&orig_bytes),
            enc_data_url: crate::preview::jpeg_data_url(&enc_bytes),
            delta_data_url,
            mae_pct,
            psnr_db,
        })
    })
    .await
    .map_err(|e| format!("get_sample_comparison_pair task failed: {e}"))?
}

#[tauri::command]
pub fn get_job_comparison_availability(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<JobComparisonAvailability, String> {
    state.service.get_job_comparison_availability(&job_id)
}

#[tauri::command]
pub fn check_close_status(state: State<'_, AppState>) -> Result<bool, String> {
    state.service.check_close_status()
}

#[tauri::command]
pub fn get_suspended_job_count(state: State<'_, AppState>) -> usize {
    state.service.suspended_job_count()
}

#[tauri::command]
pub fn suspend_job_encode(state: State<'_, AppState>, job_id: String) -> Result<bool, String> {
    state.service.suspend_job_encode(&job_id)
}

#[tauri::command]
pub fn resume_job_encode(state: State<'_, AppState>, job_id: String) -> Result<bool, String> {
    state.service.resume_job_encode(&job_id)
}

#[tauri::command]
pub fn stop_and_quit(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<(), String> {
    state.service.stop_for_quit()?;
    if let Ok(mut guard) = state._instance_lock.lock() {
        let _ = guard.take();
    }
    app.exit(0);
    Ok(())
}

// ============================================================================
// First-Class Resource Tabs: Decisions, Forwarding, Tab Dedupe & Tab Repair
// ============================================================================

#[tauri::command]
pub fn set_tab_workspace_meta(
    state: State<'_, AppState>,
    queue_id: String,
    meta: TabWorkspaceMeta,
) -> Result<TabWorkspaceMeta, String> {
    state.service.set_tab_workspace_meta(&queue_id, meta)
}

#[tauri::command]
pub fn set_job_decision(
    state: State<'_, AppState>,
    job_id: String,
    decision: String,
) -> Result<(), String> {
    state.service.set_job_decision(&job_id, &decision)
}

#[tauri::command]
pub fn forward_resources_to_tab(
    state: State<'_, AppState>,
    from_queue_id: String,
    target_queue_id: Option<String>,
    new_tab_name: Option<String>,
    new_tab_mode: Option<TabType>,
    job_ids: Vec<String>,
    use_output_file: bool,
) -> Result<QueueTab, String> {
    // Edit owns an explicit workspace, not a copy of the Transcode queue.
    // Keep ordinary Forward behavior unchanged for the other destinations.
    let destination_is_edit = match target_queue_id.as_deref() {
        Some(id) => state.scheduler.db.get_queue(id)?.is_some_and(|q| q.tab_type == TabType::Edit),
        None => new_tab_mode == Some(TabType::Edit),
    };
    if destination_is_edit {
        return state.service.edit_forward_jobs(
            &from_queue_id,
            target_queue_id.as_deref(),
            new_tab_name.as_deref(),
            &job_ids,
            use_output_file,
        );
    }
    let from_q = state
        .scheduler
        .db
        .get_queue(&from_queue_id)?
        .ok_or_else(|| "Source tab not found".to_string())?;
    let dec_map: HashMap<String, String> =
        state.scheduler.db.get_workspace_json("ws_job_decisions")?;
    let repair_map: HashMap<String, TabRepairItemState> = state
        .scheduler
        .db
        .get_workspace_json("ws_tab_repair_items")?;

    let dest_tab = if let Some(tid) = target_queue_id {
        state
            .scheduler
            .db
            .get_queue(&tid)?
            .ok_or_else(|| "Destination tab not found".to_string())?
    } else {
        let queues = state.scheduler.db.list_queues()?;
        let next_order = queues.iter().map(|q| q.tab_order).max().unwrap_or(-1) + 1;
        let mode = new_tab_mode.unwrap_or(TabType::Encode);
        let tname = new_tab_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{} · Forwarded", from_q.name));
        let q = QueueTab {
            id: Uuid::new_v4().to_string(),
            name: tname,
            tab_order: next_order,
            tab_type: mode,
            profile_id: from_q.profile_id.clone(),
            profile_name: from_q.profile_name.clone(),
            recipe: EncodeRecipe::archive_balanced_default(),
            priority: ProcessPriority::Background,
            recursive_import: true,
            destination_root: from_q.destination_root.clone(),
            output_config: OutputConfig::default(),
            keep_awake: true,
            error_policy: ErrorPolicy::Continue,
            min_savings_enabled: from_q.min_savings_enabled,
            min_savings_pct: from_q.min_savings_pct,
            min_savings_mb: from_q.min_savings_mb,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            full_decode_verify: false,
            is_running: false,
            is_paused: false,
            pause_after_current: false,
            waiting_reason: None,
        };
        state.scheduler.db.upsert_queue(&q)?;
        q
    };

    let mut meta_map: HashMap<String, TabWorkspaceMeta> =
        state.scheduler.db.get_workspace_json("ws_tab_meta")?;
    let dest_meta = meta_map.entry(dest_tab.id.clone()).or_default();
    dest_meta.forwarded_from = Some(from_q.name.clone());
    if dest_meta.resource_source.is_none() {
        dest_meta.resource_source = Some(format!("Forwarded from {}", from_q.name));
    }
    state
        .scheduler
        .db
        .set_workspace_json("ws_tab_meta", &meta_map)?;

    let existing_in_dest = state.scheduler.db.list_jobs_for_queue(&dest_tab.id)?;
    let mut existing_keys: HashSet<String> = existing_in_dest
        .iter()
        .map(|j| {
            if dest_tab.tab_type == TabType::Encode {
                format!(
                    "{}|{}",
                    j.source_path.to_ascii_lowercase(),
                    serde_json::to_string(&j.recipe).unwrap_or_default()
                )
            } else {
                j.source_path.to_ascii_lowercase()
            }
        })
        .collect();
    let mut reserved: HashSet<String> = state
        .scheduler
        .db
        .list_all_jobs()?
        .into_iter()
        .map(|j| j.destination_path.to_ascii_lowercase())
        .collect();
    let mut next_pos = state.scheduler.db.next_job_position(&dest_tab.id)?;
    let batch_id = Uuid::new_v4().to_string();
    let now = Utc::now().timestamp();
    let ffprobe_opt = state.scheduler.tool_status.lock().ok().and_then(|t| {
        t.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffprobe_path))
    });

    for jid in job_ids {
        let Some(src_job) = state.scheduler.db.get_job(&jid)? else {
            continue;
        };
        let resolved_src_str = if use_output_file {
            if let Some(rep) = repair_map.get(&jid).and_then(|r| r.output_path.as_ref()) {
                rep.clone()
            } else if src_job.status == JobStatus::Completed
                && Path::new(&src_job.destination_path).exists()
            {
                src_job.destination_path.clone()
            } else {
                src_job.source_path.clone()
            }
        } else {
            src_job.source_path.clone()
        };

        let decision = dec_map.get(&jid).cloned();
        let recipe = match decision.as_deref() {
            Some("compress_compact") => EncodeRecipe::default_for(
                PresetFamily::Archive,
                PresetVariant::Balanced,
                VideoCodec::Av1,
                ContainerFormat::Mkv,
            ),
            Some("compress_balanced") => EncodeRecipe::archive_balanced_default(),
            _ => dest_tab.recipe.clone(),
        };

        let dedup_key = if dest_tab.tab_type == TabType::Encode {
            format!(
                "{}|{}",
                resolved_src_str.to_ascii_lowercase(),
                serde_json::to_string(&recipe).unwrap_or_default()
            )
        } else {
            resolved_src_str.to_ascii_lowercase()
        };
        if !existing_keys.insert(dedup_key) {
            continue;
        }

        let src_path = PathBuf::from(&resolved_src_str);
        let rel_path = Path::new(&resolved_src_str)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| src_job.source_rel_path.clone());
        let input_bytes = std::fs::metadata(&src_path)
            .map(|m| m.len())
            .unwrap_or(src_job.input_bytes);
        let fp = capture_file_identity(&src_path)
            .ok()
            .or(src_job.source_fingerprint.clone());

        let dest_root = dest_tab
            .destination_root
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                src_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf()
            });
        let final_dest = resolve_destination_path_with_config(
            &src_path,
            Path::new(&rel_path),
            &dest_root,
            &recipe,
            &dest_tab.output_config,
            &mut reserved,
        )?;
        let dest_vol_id = disk_space_for_path(final_dest.parent().unwrap_or(&dest_root))
            .ok()
            .map(|v| v.volume_id);

        let fresh_probe = if use_output_file || src_job.probe.is_none() {
            ffprobe_opt
                .as_ref()
                .and_then(|fp_bin| probe_file(fp_bin, &src_path).ok())
                .or(src_job.probe.clone())
        } else {
            src_job.probe.clone()
        };

        let recomputed_plan = fresh_probe
            .as_ref()
            .map(|pr| build_track_plan(&src_path, pr, &recipe, &CompatOverrides::default()));

        let (status, error_stage, error_message) = if let Some(ref pl) = recomputed_plan {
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

        let new_job = JobRecord {
            id: Uuid::new_v4().to_string(),
            queue_id: dest_tab.id.clone(),
            batch_id: batch_id.clone(),
            position: next_pos,
            source_path: resolved_src_str,
            source_rel_path: rel_path,
            source_root: src_path.parent().map(|p| p.to_string_lossy().to_string()),
            source_fingerprint: fp,
            destination_path: final_dest.to_string_lossy().to_string(),
            dest_volume_id: dest_vol_id,
            output_mode: dest_tab.output_config.mode,
            replace_behavior: dest_tab.output_config.replace_behavior,
            staged_path: None,
            staged_bytes: None,
            recipe,
            compat_overrides: CompatOverrides::default(),
            status,
            status_reason: None,
            probe: fresh_probe,
            plan: recomputed_plan,
            input_bytes,
            output_bytes: None,
            output_fingerprint: None,
            error_stage,
            error_message,
            diagnostics: None,
            cleanup_policy: dest_tab.cleanup_policy,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: dest_tab.full_decode_verify,
            min_savings_enabled: dest_tab.min_savings_enabled,
            min_savings_pct: dest_tab.min_savings_pct,
            min_savings_mb: dest_tab.min_savings_mb,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        };
        next_pos += 1;
        state.scheduler.db.upsert_job(&new_job)?;
    }

    state
        .scheduler
        .db
        .set_setting("active_queue_id", &dest_tab.id)?;
    state.scheduler.wake_scheduler();
    state.scheduler.emit_snapshot_changed();
    Ok(dest_tab)
}

#[tauri::command]
pub async fn run_tab_dedupe_scan(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    also_sha256: bool,
    include_perceptual: bool,
    min_similarity_pct: Option<f64>,
) -> Result<Vec<TabDedupeGroup>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.run_tab_dedupe_scan_with_callback(
            &queue_id,
            also_sha256,
            include_perceptual,
            min_similarity_pct,
            move |ev| {
                let _ = app.emit("tab_dedupe_progress", ev);
            },
        )
    })
    .await
    .map_err(|e| format!("Tab dedupe scan task failed: {e}"))?
}

#[tauri::command]
pub async fn preview_tab_trash(
    state: State<'_, AppState>,
    queue_id: Option<String>,
    item_ids: Vec<String>,
    removal_reason: RemovalReason,
) -> Result<TrashPreviewPlan, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.preview_tab_trash(queue_id.as_deref(), &item_ids, removal_reason)
    })
    .await
    .map_err(|e| format!("preview_tab_trash task failed: {e}"))?
}

#[tauri::command]
pub async fn execute_tab_trash_plan(
    state: State<'_, AppState>,
    plan_id: String,
) -> Result<TrashBatchResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.execute_tab_trash_plan(&plan_id))
        .await
        .map_err(|e| format!("execute_tab_trash_plan task failed: {e}"))?
}

#[tauri::command]
pub fn run_tab_repair_diagnosis(
    state: State<'_, AppState>,
    queue_id: String,
    job_id: String,
) -> Result<(), String> {
    let Some(run_guard) = ActiveKeyGuard::try_acquire(&ACTIVE_TAB_REPAIR_DIAG_JOBS, job_id.clone())
    else {
        return Ok(());
    };
    let job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| "Resource not found".to_string())?;
    {
        let _items_lock = tab_repair_items_lock()
            .lock()
            .map_err(|e| e.to_string())?;
        let mut repair_map: HashMap<String, TabRepairItemState> = state
            .scheduler
            .db
            .get_workspace_json("ws_tab_repair_items")?;
        let now = Utc::now().timestamp();
        repair_map.insert(
            job_id.clone(),
            TabRepairItemState {
                job_id: job_id.clone(),
                queue_id: queue_id.clone(),
                status: "diagnosing".to_string(),
                diagnosis: None,
                output_path: None,
                report: None,
                output_bytes: None,
                preview_sheet_filename: None,
                error: None,
                updated_at: now,
            },
        );
        state
            .scheduler
            .db
            .set_workspace_json("ws_tab_repair_items", &repair_map)?;
    }
    state.scheduler.emit_snapshot_changed();

    let svc = state.service.clone();
    let sched = state.scheduler.clone();
    std::thread::spawn(move || {
        let _run_guard = run_guard;
        if let Err(err) = svc.run_tab_repair_diagnosis(&queue_id, &job.id) {
            if let Ok(_items_lock) = tab_repair_items_lock().lock() {
                let mut rmap: HashMap<String, TabRepairItemState> = sched
                    .db
                    .get_workspace_json("ws_tab_repair_items")
                    .unwrap_or_default();
                rmap.insert(
                    job.id.clone(),
                    TabRepairItemState {
                        job_id: job.id,
                        queue_id,
                        status: "failed".to_string(),
                        diagnosis: None,
                        output_path: None,
                        report: None,
                        output_bytes: None,
                        preview_sheet_filename: None,
                        error: Some(err),
                        updated_at: Utc::now().timestamp(),
                    },
                );
                let _ = sched.db.set_workspace_json("ws_tab_repair_items", &rmap);
            }
            sched.emit_snapshot_changed();
        }
    });
    Ok(())
}

#[tauri::command]
pub fn run_tab_repair_execute(
    state: State<'_, AppState>,
    queue_id: String,
    job_ids: Vec<String>,
) -> Result<(), String> {
    let Some(run_guard) = ActiveKeyGuard::try_acquire_many(&ACTIVE_TAB_REPAIR_EXEC_JOBS, &job_ids)
    else {
        return Ok(());
    };
    let active_job_ids = run_guard.keys.clone();
    let ts = state.scheduler.refresh_tools(false);
    if ts.capabilities.is_none() {
        return Err("FFmpeg and ffprobe are required before running recovery.".to_string());
    }
    {
        let _items_lock = tab_repair_items_lock()
            .lock()
            .map_err(|e| e.to_string())?;
        let mut repair_map: HashMap<String, TabRepairItemState> = state
            .scheduler
            .db
            .get_workspace_json("ws_tab_repair_items")?;
        for jid in &active_job_ids {
            let entry = repair_map
                .entry(jid.clone())
                .or_insert_with(|| TabRepairItemState {
                    job_id: jid.clone(),
                    queue_id: queue_id.clone(),
                    status: "repairing".to_string(),
                    diagnosis: None,
                    output_path: None,
                    report: None,
                    output_bytes: None,
                    preview_sheet_filename: None,
                    error: None,
                    updated_at: Utc::now().timestamp(),
                });
            entry.status = "repairing".to_string();
            entry.error = None;
            entry.updated_at = Utc::now().timestamp();
        }
        state
            .scheduler
            .db
            .set_workspace_json("ws_tab_repair_items", &repair_map)?;
    }
    state.scheduler.emit_snapshot_changed();

    let svc = state.service.clone();
    std::thread::spawn(move || {
        let _run_guard = run_guard;
        let _ = svc.run_tab_repair_execute(&queue_id, &active_job_ids);
    });
    Ok(())
}

#[tauri::command]
pub async fn export_tab_repair_report(
    state: State<'_, AppState>,
    job_id: String,
    dest_path: String,
    format: String,
) -> Result<(), String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.export_tab_repair_report(&job_id, &dest_path, &format)
    })
    .await
    .map_err(|e| format!("export_tab_repair_report task failed: {e}"))?
}

// ============================================================================
// Organize Tab Sub-Capabilities (Hash Cache, Preview, Watermark OCR, Faces, Move by Tag)
// ============================================================================

#[tauri::command]
pub fn clear_hash_cache(state: State<'_, AppState>) -> Result<usize, String> {
    state.service.clear_hash_cache()
}

#[tauri::command]
pub async fn read_local_media_preview(
    state: State<'_, AppState>,
    media_path: String,
) -> Result<Response, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let target = Path::new(&media_path);
        let canon = target.canonicalize().map_err(|e| e.to_string())?;
        let thumb_root = crate::analysis::analysis_cache_dir(&db)
            .canonicalize()
            .ok();
        let face_crops_root = db
            .app_data_dir
            .join("library")
            .join("face_crops")
            .canonicalize()
            .ok();
        let in_thumb = thumb_root.map(|r| canon.starts_with(r)).unwrap_or(false);
        let in_faces = face_crops_root
            .map(|r| canon.starts_with(r))
            .unwrap_or(false);
        let allowed =
            in_thumb || in_faces || db.is_authorized_job_media_path(&media_path, false)?;
        if !allowed {
            return Err("Unauthorized media preview path.".to_string());
        }
        let bytes = crate::cache_crypto::read_cache_file_bytes(&db.app_data_dir, &canon)
            .map_err(|e| format!("Failed reading image preview: {e}"))?;
        Ok(Response::new(bytes))
    })
    .await
    .map_err(|e| format!("read_local_media_preview task failed: {e}"))?
}

#[tauri::command]
pub async fn tab_get_organize_overview(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<TabOrganizeOverview, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.tab_get_organize_overview(&queue_id))
        .await
        .map_err(|e| format!("tab_get_organize_overview task failed: {e}"))?
}

#[tauri::command]
pub async fn tab_extract_watermarks(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    queue_id: String,
) -> Result<usize, String> {
    let Some(_run_guard) =
        ActiveKeyGuard::try_acquire(&ACTIVE_TAB_WATERMARK_QUEUES, queue_id.clone())
    else {
        return Err("Watermark extraction is already running for this tab.".to_string());
    };
    let jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;
    let (ff, fp_opt) = {
        let ts = state
            .scheduler
            .tool_status
            .lock()
            .map_err(|e| e.to_string())?;
        let caps = ts
            .capabilities
            .as_ref()
            .ok_or_else(|| "FFmpeg not configured.".to_string())?;
        (
            PathBuf::from(&caps.ffmpeg_path),
            Some(PathBuf::from(&caps.ffprobe_path)),
        )
    };
    let db = state.scheduler.db.clone();
    let qid_emit = queue_id.clone();
    let app_emit = app.clone();
    let count = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let total = jobs.len();
        let mut hits = 0usize;
        let mut completed = 0usize;
        let started_at = std::time::Instant::now();
        for (idx, j) in jobs.into_iter().enumerate() {
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct_start = if total > 0 {
                (idx as f64 / total as f64) * 98.0
            } else {
                98.0
            };
            let elapsed_now = started_at.elapsed().as_secs_f64();
            let speed_now = if completed >= 1 && elapsed_now >= 0.25 {
                Some(completed as f64 / elapsed_now)
            } else {
                None
            };
            let eta_now = speed_now.and_then(|r| {
                let rem = total.saturating_sub(completed);
                if rem > 0 && r > 0.0 {
                    Some((rem as f64 / r).round() as u64)
                } else {
                    None
                }
            });
            let _ = app_emit.emit(
                "tab-tag-extract-progress",
                serde_json::json!({
                    "queue_id": qid_emit,
                    "done": idx + 1,
                    "completed": completed,
                    "total": total,
                    "percent": pct_start,
                    "speed_per_sec": speed_now,
                    "eta_secs": eta_now,
                    "current_file": fname,
                    "active": true,
                }),
            );
            let mut video_tags: Vec<String> = Vec::new();
            let mut seen_lower: HashSet<String> = HashSet::new();
            let p = Path::new(&j.source_path);
            if p.exists() {
                if let Ok((fk, aid)) =
                    crate::catalog::ensure_path_in_catalog(&db, p, fp_opt.as_deref())
                {
                    if let Ok(recs) =
                        crate::intelligence::run_ocr_and_watermark_analysis(&db, &ff, &fk)
                    {
                        hits += recs.len();
                        for r in &recs {
                            let t = if !r.normalized_text.trim().is_empty() {
                                r.normalized_text.trim().to_string()
                            } else {
                                r.raw_text.trim().to_string()
                            };
                            if !t.is_empty() && seen_lower.insert(t.to_ascii_lowercase()) {
                                video_tags.push(t);
                            }
                        }
                    }
                    if let Ok(vtags) =
                        crate::intelligence::extract_visual_tags_for_file(&db, &ff, &fk, 5)
                    {
                        hits += vtags;
                    }
                    for t in crate::intelligence::list_extracted_tags_for_asset(&db, &aid, 8) {
                        if seen_lower.insert(t.to_ascii_lowercase()) {
                            video_tags.push(t);
                        }
                    }
                }
            }
            completed += 1;
            let elapsed = started_at.elapsed().as_secs_f64();
            let speed = if completed >= 1 && elapsed >= 0.25 {
                Some(completed as f64 / elapsed)
            } else {
                None
            };
            let eta = speed.and_then(|r| {
                let rem = total.saturating_sub(completed);
                if rem > 0 && r > 0.0 {
                    Some((rem as f64 / r).round() as u64)
                } else {
                    None
                }
            });
            let pct_done = if total > 0 {
                (completed as f64 / total as f64) * 98.0
            } else {
                98.0
            };
            let _ = app_emit.emit(
                "tab-tag-extract-progress",
                serde_json::json!({
                    "queue_id": qid_emit,
                    "done": completed,
                    "completed": completed,
                    "total": total,
                    "percent": pct_done,
                    "speed_per_sec": speed,
                    "eta_secs": eta,
                    "current_file": fname,
                    "recent_file": fname,
                    "recent_tags": video_tags,
                    "active": true,
                }),
            );
        }
        let _ = app_emit.emit(
            "tab-tag-extract-progress",
            serde_json::json!({
                "queue_id": qid_emit,
                "done": total,
                "completed": total,
                "total": total,
                "percent": 100.0,
                "active": false,
            }),
        );
        Ok(hits)
    })
    .await
    .map_err(|e| e.to_string())??;
    state.scheduler.emit_snapshot_changed();
    Ok(count)
}

type SuggestionRuns = Mutex<HashMap<String, Arc<AtomicBool>>>;
static TAG_SUGGESTIONS: OnceLock<SuggestionRuns> = OnceLock::new();

#[tauri::command]
pub fn cancel_tab_tag_suggestions(queue_id: String) -> Result<bool, String> {
    let runs = TAG_SUGGESTIONS.get_or_init(Default::default).lock().map_err(|e| e.to_string())?;
    if let Some(cancel) = runs.get(&queue_id) {
        cancel.store(true, Ordering::Relaxed);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
pub async fn tab_suggest_tags(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    auto_index_visual: Option<bool>,
) -> Result<media_shack_core::app_service::organize_ai::TagSuggestionReport, String> {
    let svc = state.service.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let runs = TAG_SUGGESTIONS.get_or_init(Default::default);
    {
        let mut active = runs.lock().map_err(|e| e.to_string())?;
        if active.contains_key(&queue_id) {
            return Err("This tab is already finding tag suggestions.".into());
        }
        active.insert(queue_id.clone(), cancel.clone());
    }
    let qid = queue_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut last = None;
        svc.tab_suggest_tags_controlled(
            &qid, auto_index_visual.unwrap_or(true), &cancel, None, |phase, done, total| {
                let now = std::time::Instant::now();
                if done == 0 || last.is_none_or(|t| now.duration_since(t).as_millis() >= 150) {
                    last = Some(now);
                    let _ = app.emit("tab_suggestion_progress", serde_json::json!({
                        "queue_id": qid, "phase": phase, "done": done, "total": total,
                    }));
                }
            },
        )
    }).await;
    runs.lock().map_err(|e| e.to_string())?.remove(&queue_id);
    result.map_err(|e| format!("Tag suggestions failed: {e}"))?
}

#[tauri::command]
pub fn tab_tag_resources(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    tag_names: Vec<String>,
) -> Result<usize, String> {
    state.service.tab_tag_resources(&job_ids, &tag_names)
}

#[tauri::command]
pub fn tab_untag_resource(
    state: State<'_, AppState>,
    job_id: String,
    tag_name: String,
) -> Result<(), String> {
    state.service.tab_untag_resource(&job_id, &tag_name)
}

#[tauri::command]
pub async fn tab_run_face_grouping(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<usize, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.tab_run_face_grouping(&queue_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn tab_label_face_and_tag(
    state: State<'_, AppState>,
    queue_id: String,
    group_id: String,
    label: String,
) -> Result<usize, String> {
    state
        .service
        .tab_label_face_and_tag(&queue_id, &group_id, &label)
}

#[tauri::command]
pub async fn tab_move_by_tag(
    state: State<'_, AppState>,
    queue_id: String,
    tag_name: String,
    dest_dir: String,
    copy_only: bool,
    dry_run: bool,
    preserve_subfolders: Option<bool>,
    collision_policy: Option<String>,
    plan_id: Option<String>,
) -> Result<MoveByTagResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.tab_move_by_tag(
            &queue_id,
            &tag_name,
            &dest_dir,
            copy_only,
            dry_run,
            preserve_subfolders.unwrap_or(false),
            collision_policy.as_deref().unwrap_or("keep_existing"),
            plan_id.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("tab_move_by_tag task failed: {e}"))?
}

#[tauri::command]
pub async fn check_for_updates(
    state: State<'_, AppState>,
) -> Result<crate::updater::UpdateCheckResult, String> {
    let svc = state.service.clone();
    let current = env!("CARGO_PKG_VERSION");
    tokio::task::spawn_blocking(move || {
        svc.check_for_updates(current, crate::updater::UpdateTargetProduct::Tauri)
    })
    .await
    .map_err(|e| format!("Update check task failed: {e}"))?
}

#[tauri::command]
pub async fn download_and_install_update(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    asset_url: String,
    asset_name: String,
    auto_launch: Option<bool>,
    auto_install: Option<bool>,
    force_quit_active: Option<bool>,
) -> Result<crate::updater::UpdateDownloadResult, String> {
    let launch = auto_launch.unwrap_or(true);
    let self_install = auto_install.unwrap_or(launch);
    let svc = state.service.clone();
    let app_emit = app.clone();
    let res = tokio::task::spawn_blocking(move || {
        svc.download_and_install_update_with_callback(
            &asset_url,
            &asset_name,
            launch,
            self_install,
            force_quit_active.unwrap_or(false),
            move |prog| {
                let _ = app_emit.emit("update_download_progress", prog);
            },
        )
    })
    .await
    .map_err(|e| format!("Update download task failed: {e}"))??;

    if res.requires_restart {
        let app_exit = app.clone();
        let instance_lock = state._instance_lock.clone();
        let svc_exit = state.service.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let _ = svc_exit.stop_for_quit();
            if let Ok(mut guard) = instance_lock.lock() {
                let _ = guard.take();
            }
            app_exit.exit(0);
        });
    }

    Ok(res)
}

#[tauri::command]
pub fn open_external_url(state: State<'_, AppState>, url: String) -> Result<(), String> {
    state.service.open_external_url(&url)
}

#[tauri::command]
pub async fn check_queue_preflight(
    state: State<'_, AppState>,
    queue_id: String,
    output_config_override: Option<OutputConfig>,
    destination_root_override: Option<String>,
) -> Result<QueuePreflightReport, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.check_queue_preflight(
            &queue_id,
            output_config_override,
            destination_root_override,
        )
    })
    .await
    .map_err(|e| format!("check_queue_preflight task failed: {e}"))?
}

#[tauri::command]
pub async fn get_staged_output_info(
    state: State<'_, AppState>,
    job_id: String,
    comparison_only: Option<bool>,
) -> Result<StagedOutputInfo, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        if comparison_only.unwrap_or(false) {
            svc.get_staged_output_comparison_info(&job_id)
        } else {
            svc.get_staged_output_info(&job_id)
        }
    })
        .await
        .map_err(|e| format!("get_staged_output_info task failed: {e}"))?
}

#[tauri::command]
pub async fn reveal_staged_file(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.reveal_staged_file(&job_id))
        .await
        .map_err(|e| format!("reveal_staged_file task failed: {e}"))?
}

#[tauri::command]
pub fn reveal_folder(state: State<'_, AppState>, path: String) -> Result<(), String> {
    state.service.reveal_folder(&path)
}

#[tauri::command]
pub async fn resolve_staged_publish(
    state: State<'_, AppState>,
    job_id: String,
    action: String,
    target_path: Option<String>,
    keep_original_backup: Option<bool>,
) -> Result<JobRecord, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.resolve_staged_publish(
            &job_id,
            &action,
            target_path.as_deref(),
            keep_original_backup.unwrap_or(false),
        )
    })
    .await
    .map_err(|e| format!("resolve_staged_publish task failed: {e}"))?
}

#[tauri::command]
pub async fn batch_resolve_staged_publish(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    action: String,
    target_dir: Option<String>,
    path_template: Option<String>,
    regex_find: Option<String>,
    regex_replace: Option<String>,
    keep_original_backup: Option<bool>,
) -> Result<BatchResolveResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.batch_resolve_staged_publish_with_progress(
            &job_ids,
            &action,
            target_dir.as_deref(),
            path_template.as_deref(),
            regex_find.as_deref(),
            regex_replace.as_deref(),
            keep_original_backup.unwrap_or(false),
            |ev| {
                let _ = app.emit("batch_resolve_progress", ev);
            },
        )
    })
    .await
    .map_err(|e| format!("batch_resolve_staged_publish task failed: {e}"))?
}

#[tauri::command]
pub async fn revert_jobs_to_original(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    review_tokens: Option<HashMap<String, String>>,
    progress_request_id: Option<String>,
) -> Result<Vec<(String, Result<String, String>)>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.revert_jobs_to_original_with_verification(
            &job_ids,
            review_tokens.as_ref(),
            |ev| {
                if let Some(id) = progress_request_id.as_deref() {
                    let _ = app.emit("review_originals_progress", (id, ev));
                } else {
                    let _ = app.emit("review_originals_progress", ev);
                }
            },
            |p| emit_file_verification(&app, progress_request_id.as_deref(), p),
        )
    })
    .await
    .map_err(|e| format!("revert_jobs_to_original task failed: {e}"))?
}

#[tauri::command]
pub async fn delete_job_outputs(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    move_to_trash: bool,
    review_tokens: Option<HashMap<String, String>>,
    progress_request_id: Option<String>,
) -> Result<Vec<(String, Result<String, String>)>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.delete_job_outputs_with_verification(
            &job_ids,
            move_to_trash,
            review_tokens.as_ref(),
            |ev| {
                // Scoped delete uses the rate-limited verification stream only.
                if progress_request_id.is_none() {
                    let _ = app.emit("review_originals_progress", ev);
                }
            },
            |p| emit_file_verification(&app, progress_request_id.as_deref(), p),
        )
    })
    .await
    .map_err(|e| format!("delete_job_outputs task failed: {e}"))?
}

#[tauri::command]
pub async fn rename_job_source(
    state: State<'_, AppState>,
    job_id: String,
    new_filename: String,
) -> Result<JobRecord, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.rename_job_source(&job_id, &new_filename))
        .await
        .map_err(|e| format!("rename_job_source task failed: {e}"))?
}

#[tauri::command]
pub async fn delete_job_sources(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    permanent: bool,
) -> Result<Vec<(String, Result<String, String>)>, String> {
    let svc = state.service.clone();
    let move_to_trash = !permanent;
    tokio::task::spawn_blocking(move || svc.delete_job_sources(&job_ids, move_to_trash))
        .await
        .map_err(|e| format!("delete_job_sources task failed: {e}"))?
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WindowMaterialInfo {
    pub platform: String,
    pub macos_major: Option<u32>,
    pub supports_blur: bool,
    pub supports_liquid_glass: bool,
    pub supports_mica: bool,
}

#[cfg(target_os = "macos")]
fn detect_macos_major_version() -> Option<u32> {
    static MACOS_MAJOR: OnceLock<Option<u32>> = OnceLock::new();
    *MACOS_MAJOR.get_or_init(|| {
        let output = std::process::Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let ver = String::from_utf8_lossy(&output.stdout);
        ver.trim().split('.').next()?.parse::<u32>().ok()
    })
}

#[tauri::command]
pub fn get_window_material_info() -> WindowMaterialInfo {
    #[cfg(target_os = "macos")]
    {
        let macos_major = detect_macos_major_version();
        let supports_liquid_glass = macos_major.map(|v| v >= 26).unwrap_or(false);
        WindowMaterialInfo {
            platform: "macos".to_string(),
            macos_major,
            supports_blur: true,
            supports_liquid_glass,
            supports_mica: false,
        }
    }
    #[cfg(target_os = "windows")]
    {
        WindowMaterialInfo {
            platform: "windows".to_string(),
            macos_major: None,
            supports_blur: true,
            supports_liquid_glass: false,
            supports_mica: true,
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        WindowMaterialInfo {
            platform: std::env::consts::OS.to_string(),
            macos_major: None,
            supports_blur: false,
            supports_liquid_glass: false,
            supports_mica: false,
        }
    }
}

#[tauri::command]
pub fn set_window_material(
    window: tauri::WebviewWindow,
    mode: String,
    glass_style: Option<String>,
) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        use window_vibrancy::{
            apply_liquid_glass, apply_vibrancy, clear_liquid_glass, clear_vibrancy,
            LiquidGlassOptions, NSGlassEffectViewStyle, NSVisualEffectMaterial,
        };

        let _ = clear_liquid_glass(&window);
        let _ = clear_vibrancy(&window);

        match mode.as_str() {
            "opaque" => Ok("opaque".to_string()),
            "blur" => {
                apply_vibrancy(
                    &window,
                    NSVisualEffectMaterial::UnderWindowBackground,
                    None,
                    None,
                )
                .map_err(|e| format!("Failed applying macOS blur: {e}"))?;
                Ok("blur".to_string())
            }
            "liquid_glass" => {
                let supports_glass = detect_macos_major_version()
                    .map(|v| v >= 26)
                    .unwrap_or(false);
                if supports_glass {
                    let style = match glass_style.as_deref() {
                        Some("clear") => NSGlassEffectViewStyle::Clear,
                        _ => NSGlassEffectViewStyle::Regular,
                    };
                    let options = LiquidGlassOptions::new(style);
                    match apply_liquid_glass(&window, options) {
                        Ok(()) => return Ok("liquid_glass".to_string()),
                        Err(_) => {
                            // Fall back cleanly to classic macOS vibrancy if Liquid Glass fails
                        }
                    }
                }
                apply_vibrancy(
                    &window,
                    NSVisualEffectMaterial::UnderWindowBackground,
                    None,
                    None,
                )
                .map_err(|e| format!("Failed applying macOS blur fallback: {e}"))?;
                Ok("blur".to_string())
            }
            other => Err(format!("Unsupported window material: {other}")),
        }
    }
    #[cfg(target_os = "windows")]
    {
        use window_vibrancy::{
            apply_acrylic, apply_blur, apply_mica, clear_acrylic, clear_blur, clear_mica,
            clear_tabbed,
        };

        let _ = glass_style;
        let _ = clear_mica(&window);
        let _ = clear_tabbed(&window);
        let _ = clear_acrylic(&window);
        let _ = clear_blur(&window);

        match mode.as_str() {
            "opaque" => Ok("opaque".to_string()),
            "blur" => {
                apply_acrylic(&window, None)
                    .or_else(|_| apply_blur(&window, None))
                    .map_err(|e| format!("Failed applying Windows acrylic/blur: {e}"))?;
                Ok("blur".to_string())
            }
            "mica" => {
                if apply_mica(&window, None).is_ok() {
                    return Ok("mica".to_string());
                }
                // Fall back to Acrylic/Blur on Windows 10 where Mica is unavailable
                apply_acrylic(&window, None)
                    .or_else(|_| apply_blur(&window, None))
                    .map_err(|e| format!("Failed applying Windows acrylic fallback: {e}"))?;
                Ok("blur".to_string())
            }
            other => Err(format!("Unsupported window material: {other}")),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (&window, &mode, &glass_style);
        Ok("opaque".to_string())
    }
}

#[tauri::command]
pub fn toggle_devtools(window: tauri::WebviewWindow) -> bool {
    if window.is_devtools_open() {
        window.close_devtools();
        false
    } else {
        window.open_devtools();
        true
    }
}

static APP_ICON_DARK_PNG: &[u8] = include_bytes!("../icons/icon.png");
static APP_ICON_LIGHT_PNG: &[u8] = include_bytes!("../icons/icon-light.png");

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn decode_tauri_icon(bytes: &[u8]) -> Option<tauri::image::Image<'static>> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(tauri::image::Image::new_owned(
        rgba.into_raw(),
        width,
        height,
    ))
}

#[tauri::command]
pub fn set_app_icon_theme(window: tauri::WebviewWindow, theme: String) -> Result<(), String> {
    let bytes: &'static [u8] = if theme == "light" {
        APP_ICON_LIGHT_PNG
    } else {
        APP_ICON_DARK_PNG
    };

    #[cfg(target_os = "macos")]
    {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};

        let _ = window.run_on_main_thread(move || unsafe {
            let ns_data: *mut AnyObject = msg_send![
                class!(NSData),
                dataWithBytes: bytes.as_ptr() as *const std::ffi::c_void,
                length: bytes.len()
            ];
            if ns_data.is_null() {
                return;
            }
            let alloc_img: *mut AnyObject = msg_send![class!(NSImage), alloc];
            let ns_image: *mut AnyObject = msg_send![alloc_img, initWithData: ns_data];
            if ns_image.is_null() {
                return;
            }
            let ns_app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            if !ns_app.is_null() {
                let _: () = msg_send![ns_app, setApplicationIconImage: ns_image];
            }
            let _: () = msg_send![ns_image, release];
        });
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        if let Some(img) = decode_tauri_icon(bytes) {
            let _ = window.set_icon(img);
        }
        Ok(())
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn bundled_theme_icons_decode_to_rgba() {
        for bytes in [APP_ICON_DARK_PNG, APP_ICON_LIGHT_PNG] {
            let img = decode_tauri_icon(bytes).expect("bundled PNG icon should decode");
            assert!(img.width() > 0 && img.height() > 0);
            assert_eq!(img.rgba().len(), (img.width() * img.height() * 4) as usize);
        }
    }
}

#[tauri::command]
pub async fn get_tab_jobs_page(
    state: State<'_, AppState>,
    queue_id: String,
    sort_by: Option<String>,
    sort_desc: Option<bool>,
    search: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<TabJobsPage, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.get_tab_jobs_page(
            &queue_id,
            sort_by.as_deref(),
            sort_desc.unwrap_or(false),
            search.as_deref(),
            offset.unwrap_or(0),
            limit.unwrap_or(100),
        )
    })
    .await
    .map_err(|e| format!("get_tab_jobs_page task failed: {e}"))?
}

#[tauri::command]
pub async fn get_tab_job_rows_page(
    state: State<'_, AppState>,
    queue_id: String,
    sort_by: Option<String>,
    sort_desc: Option<bool>,
    search: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<TabJobRowsPage, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.get_tab_job_rows_page(
            &queue_id,
            sort_by.as_deref(),
            sort_desc.unwrap_or(false),
            search.as_deref(),
            offset.unwrap_or(0),
            limit.unwrap_or(1000),
        )
    })
    .await
    .map_err(|e| format!("get_tab_job_rows_page task failed: {e}"))?
}

#[tauri::command]
pub async fn get_job_detail(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<Option<JobRecord>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.get_job(&job_id))
        .await
        .map_err(|e| format!("get_job_detail task failed: {e}"))?
}

#[tauri::command]
pub async fn rescan_tab_folders(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    root_path: Option<String>,
) -> Result<RescanDeltaReport, String> {
    let svc = state.service.clone();
    let app_for_emit = app.clone();
    let scan_key = format!("tab-rescan::{queue_id}::{}", root_path.as_deref().unwrap_or("*"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut scans = state.active_scans.lock().map_err(|_| "Rescan lock poisoned".to_string())?;
        if scans.contains_key(&scan_key) {
            return Err("A rescan is already running for this source.".to_string());
        }
        scans.insert(scan_key.clone(), cancel.clone());
    }
    let scan_queue_id = queue_id.clone();
    let scan_root_path = root_path.clone();
    let result = tokio::task::spawn_blocking(move || {
        svc.delta_rescan_tab_source_with_control(&scan_queue_id, scan_root_path.as_deref(), &cancel, move |ev| {
            let _ = app_for_emit.emit("rescan_progress", ev);
        })
    })
    .await;
    if let Ok(mut scans) = state.active_scans.lock() {
        scans.remove(&scan_key);
    }
    let _ = app.emit("rescan_progress", serde_json::json!({
        "queue_id": &queue_id,
        "root_path": &root_path,
        "active": false,
    }));
    let report = result.map_err(|e| format!("rescan_tab_folders task failed: {e}"))??;
    Ok(RescanDeltaReport {
        queue_id,
        roots_scanned: usize::from(report.scanned_dirs > 0),
        dirs_checked: report.scanned_dirs,
        dirs_skipped_unchanged: report.unchanged_dirs,
        added_count: report.added,
        updated_count: report.modified,
        removed_count: report.removed,
        unchanged_count: report.unchanged_files,
        elapsed_ms: report.elapsed_ms.round() as u64,
        skipped_paths: report.skipped_paths,
    })
}

#[tauri::command]
pub fn cancel_tab_rescan(
    state: State<'_, AppState>,
    queue_id: String,
    root_path: Option<String>,
) -> Result<(), String> {
    let scan_key = format!("tab-rescan::{queue_id}::{}", root_path.as_deref().unwrap_or("*"));
    let scans = state.active_scans.lock().map_err(|_| "Rescan lock poisoned".to_string())?;
    if let Some(cancel) = scans.get(&scan_key) {
        cancel.store(true, Ordering::Relaxed);
        Ok(())
    } else {
        Err("No matching folder rescan is running.".to_string())
    }
}

#[tauri::command]
pub async fn remove_tab_source(
    _app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    source_path: String,
    kind: String,
) -> Result<usize, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.remove_tab_source(&queue_id, &source_path, &kind))
        .await
        .map_err(|e| format!("remove_tab_source task failed: {e}"))?
}

#[tauri::command]
pub fn get_dev_sandbox_state(state: State<'_, AppState>) -> Result<DevSandboxState, String> {
    state.service.get_dev_sandbox_state()
}

#[tauri::command]
pub fn set_dev_sandbox_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<DevSandboxState, String> {
    state.service.set_dev_sandbox_enabled(enabled)
}

#[tauri::command]
pub async fn get_tab_dedupe_page(
    state: State<'_, AppState>,
    queue_id: String,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<TabDedupePage, String> {
    let db = state.scheduler.db.clone();
    let off = offset.unwrap_or(0);
    let lim = limit.unwrap_or(50).clamp(1, 500);
    tokio::task::spawn_blocking(move || {
        let mut all_map: HashMap<String, Vec<TabDedupeGroup>> =
            db.get_workspace_json("ws_tab_dedupe_groups")?;
        let groups = all_map.remove(&queue_id).unwrap_or_default();
        let total_groups = groups.len();
        let mut total_items = 0usize;
        let mut recommended_count = 0usize;
        let mut recommended_bytes = 0u64;
        for g in &groups {
            total_items += g.items.len();
            if g.match_type.starts_with("Exact") {
                for it in &g.items {
                    if it.role == "trash" && !it.trashed {
                        recommended_count += 1;
                        recommended_bytes += it.input_bytes;
                    }
                }
            }
        }
        let end = (off + lim).min(total_groups);
        let slice = if off < end {
            groups[off..end].to_vec()
        } else {
            Vec::new()
        };
        Ok(TabDedupePage {
            queue_id,
            total_groups,
            total_items,
            recommended_count,
            recommended_bytes,
            offset: off,
            limit: lim,
            groups: slice,
        })
    })
    .await
    .map_err(|e| format!("get_tab_dedupe_page task failed: {e}"))?
}

#[tauri::command]
pub async fn get_tab_dedupe_recommended_ids(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<(Vec<String>, u64), String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let mut all_map: HashMap<String, Vec<TabDedupeGroup>> =
            db.get_workspace_json("ws_tab_dedupe_groups")?;
        let groups = all_map.remove(&queue_id).unwrap_or_default();
        let mut ids = Vec::new();
        let mut total_bytes = 0u64;
        for g in groups {
            if g.match_type.starts_with("Exact") {
                for it in g.items {
                    if it.role == "trash" && !it.trashed {
                        total_bytes += it.input_bytes;
                        ids.push(it.job_id);
                    }
                }
            }
        }
        Ok((ids, total_bytes))
    })
    .await
    .map_err(|e| format!("get_tab_dedupe_recommended_ids task failed: {e}"))?
}

#[derive(serde::Serialize)]
pub struct InlinePreviewResult {
    pub rel_path: String,
    pub size_bytes: u64,
    pub cached: bool,
}

fn prune_inline_preview_cache(cache_dir: &Path, keep_file: &Path, max_total_bytes: u64) {
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        if name.ends_with(".tmp.mp4") {
            if now
                .duration_since(modified)
                .map(|d| d.as_secs() > 600)
                .unwrap_or(false)
            {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        if !name.ends_with(".mp4") {
            continue;
        }
        let len = meta.len();
        total = total.saturating_add(len);
        files.push((path, len, modified));
    }

    if total <= max_total_bytes {
        return;
    }
    files.sort_by_key(|(_, _, m)| *m);
    for (path, len, _) in files {
        if total <= max_total_bytes {
            break;
        }
        if path == keep_file {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

fn run_inline_preview_ffmpeg(
    ffmpeg_path: &Path,
    source_path: &Path,
    out_path: &Path,
    use_videotoolbox: bool,
) -> Result<(), String> {
    let vf = "scale='min(640,iw)':'min(480,ih)':force_original_aspect_ratio=decrease,scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p";
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-v".into(),
        "error".into(),
        "-y".into(),
        "-i".into(),
        source_path.to_string_lossy().to_string(),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0?".into(),
        "-vf".into(),
        vf.into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
    ];
    if use_videotoolbox {
        args.extend([
            "-c:v".into(),
            "h264_videotoolbox".into(),
            "-b:v".into(),
            "700k".into(),
            "-maxrate".into(),
            "1000k".into(),
            "-bufsize".into(),
            "1400k".into(),
            "-profile:v".into(),
            "main".into(),
        ]);
    } else {
        args.extend([
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-crf".into(),
            "28".into(),
            "-maxrate".into(),
            "900k".into(),
            "-bufsize".into(),
            "1800k".into(),
            "-profile:v".into(),
            "main".into(),
            "-level".into(),
            "3.1".into(),
        ]);
    }
    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "96k".into(),
        "-movflags".into(),
        "+faststart".into(),
        "-f".into(),
        "mp4".into(),
        out_path.to_string_lossy().to_string(),
    ]);

    let mut cmd = std::process::Command::new(ffmpeg_path);
    cmd.args(&args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Failed launching FFmpeg: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail = stderr
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(if tail.is_empty() {
            "FFmpeg preview transcode failed.".to_string()
        } else {
            tail
        });
    }
    Ok(())
}

/// Transcode a compact, web-playable 480p H.264/AAC MP4 preview into `preview_dir/inline_cache`
/// for containers/codecs that the embedded WebView player cannot decode natively (e.g., WMV3,
/// MKV, AVI, HEVC with `hev1` tag, AC-3/DTS audio). Cached by source path + size + mtime.
#[tauri::command]
pub async fn prepare_inline_video_preview(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<InlinePreviewResult, String> {
    let job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| "Video job not found.".to_string())?;
    let source_path = PathBuf::from(&job.source_path);
    if !source_path.is_file() {
        return Err("Source media file does not exist on disk.".to_string());
    }
    let ffmpeg_path = {
        let ts = state
            .scheduler
            .tool_status
            .lock()
            .map_err(|e| e.to_string())?;
        ts.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffmpeg_path))
            .ok_or_else(|| "FFmpeg is not configured.".to_string())?
    };
    let db = state.scheduler.db.clone();
    let preview_dir = state.scheduler.previews.preview_dir.clone();
    tokio::task::spawn_blocking(move || -> Result<InlinePreviewResult, String> {
        let _writer = crate::cache_crypto::cache_writer(&db)?;
        let prefs = crate::cache::checked_cache_preferences(&db)?;
        if prefs.encrypt_image_caches {
            // This legacy proxy generator requires a persistent seekable MP4.
            // Current inline playback streams the original and never needs this proxy.
            return Err("Use direct playback while preview cache encryption is on.".into());
        }
        let cache_inline_enabled = prefs.inline_previews;
        let meta = std::fs::metadata(&source_path)
            .map_err(|e| format!("Cannot read source metadata: {e}"))?;
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let src_str = source_path.to_string_lossy();
        let len_str = meta.len().to_string();
        let mtime_str = mtime_secs.to_string();
        let hash = crate::cache::cache_key_hex(&[&src_str, &len_str, &mtime_str, "v1_480p"]);
        let cache_dir = preview_dir.join("inline_cache");
        std::fs::create_dir_all(&cache_dir)
            .map_err(|e| format!("Cannot create inline preview cache dir: {e}"))?;

        let fname = format!("preview_{hash}_480p.mp4");
        let final_path = cache_dir.join(&fname);
        let rel_path = format!("inline_cache/{fname}");

        if cache_inline_enabled {
            if let Ok(existing) = std::fs::metadata(&final_path) {
                if existing.is_file() && existing.len() > 1024 {
                    crate::cache::register_cache_entry(
                        &db,
                        &hash,
                        "inline_previews",
                        &final_path,
                        Some("job"),
                        Some(&job_id),
                        existing.len(),
                    );
                    return Ok(InlinePreviewResult {
                        rel_path,
                        size_bytes: existing.len(),
                        cached: true,
                    });
                }
            }
        }

        let tmp_path = cache_dir.join(format!("preview_{hash}_{}.tmp.mp4", Uuid::new_v4()));
        #[cfg(target_os = "macos")]
        let encode_res = run_inline_preview_ffmpeg(&ffmpeg_path, &source_path, &tmp_path, true)
            .or_else(|_| {
                let _ = std::fs::remove_file(&tmp_path);
                run_inline_preview_ffmpeg(&ffmpeg_path, &source_path, &tmp_path, false)
            });
        #[cfg(not(target_os = "macos"))]
        let encode_res = run_inline_preview_ffmpeg(&ffmpeg_path, &source_path, &tmp_path, false);

        if let Err(err) = encode_res {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }

        let size_bytes = std::fs::metadata(&tmp_path).map(|m| m.len()).unwrap_or(0);
        if size_bytes < 1024 {
            let _ = std::fs::remove_file(&tmp_path);
            return Err("Generated preview file was empty.".to_string());
        }
        if let Err(e) = std::fs::rename(&tmp_path, &final_path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("Failed finalizing cached preview: {e}"));
        }

        if cache_inline_enabled {
            crate::cache::register_cache_entry(
                &db,
                &hash,
                "inline_previews",
                &final_path,
                Some("job"),
                Some(&job_id),
                size_bytes,
            );
        }
        // Keep inline preview cache compact (250 MiB LRU cap, or prune all older previews if caching is disabled)
        let cap_bytes = if cache_inline_enabled {
            250 * 1024 * 1024
        } else {
            0
        };
        prune_inline_preview_cache(&cache_dir, &final_path, cap_bytes);

        Ok(InlinePreviewResult {
            rel_path,
            size_bytes,
            cached: false,
        })
    })
    .await
    .map_err(|e| format!("prepare_inline_video_preview task failed: {e}"))?
}

static ACTIVE_POSTER_WARM_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

use crate::preview::{
    ensure_smart_poster_cached_with_crypto, is_image_source_path, poster_namespace,
    prune_poster_cache, try_get_cached_poster_offline, POSTER_PREEMPTED_ERR,
};

static PRIORITY_POSTER_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PRIORITY_POSTER_ACTIVE: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[derive(Debug, Clone, serde::Serialize)]
pub struct PreviewTaskStatus {
    pub active: bool,
    pub job_id: String,
    pub file_name: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PosterWarmProgress {
    pub queue_id: String,
    pub done: usize,
    pub total: usize,
    pub current_file: String,
    pub active: bool,
    pub completed_job_id: Option<String>,
    pub error_job_id: Option<String>,
    pub error_message: Option<String>,
    /// Every queued preview job, so the footer can show the complete background batch.
    pub job_files: Vec<(String, String)>,
}

fn job_mtime_secs(job: &JobRecord) -> Option<u64> {
    job.source_fingerprint
        .as_ref()
        .filter(|fp| fp.mtime_ns > 0)
        .map(|fp| (fp.mtime_ns / 1_000_000_000) as u64)
}

fn try_get_cached_poster(
    db: &crate::db::Database,
    preview_dir: &Path,
    job: &JobRecord,
) -> Option<InlinePreviewResult> {
    if job.source_path.starts_with("mock://") {
        return None;
    }
    let info = try_get_cached_poster_offline(
        db,
        preview_dir,
        Some(&job.id),
        Path::new(&job.source_path),
        Some(job.input_bytes),
        job_mtime_secs(job),
    )?;
    Some(InlinePreviewResult {
        rel_path: info.rel_path,
        size_bytes: info.size_bytes,
        cached: info.cached,
    })
}

pub(crate) fn resolve_job_poster_path(
    db: &crate::db::Database,
    preview_dir: &Path,
    job_id: &str,
) -> Option<PathBuf> {
    let job = db.get_job(job_id).ok().flatten()?;
    if job.source_path.starts_with("mock://") {
        return None;
    }
    let source_path = PathBuf::from(&job.source_path);
    if is_image_source_path(&source_path) {
        return source_path.is_file().then_some(source_path);
    }
    try_get_cached_poster_offline(
        db,
        preview_dir,
        Some(&job.id),
        &source_path,
        Some(job.input_bytes),
        job_mtime_secs(&job),
    )
    .map(|info| info.abs_path)
}

fn ensure_job_poster_cached(
    db: &crate::db::Database,
    ffmpeg_path: &Path,
    preview_dir: &Path,
    job: &JobRecord,
    register_in_db: bool,
    prune_cache: bool,
    should_cancel: &dyn Fn() -> bool,
) -> Result<InlinePreviewResult, String> {
    if job.source_path.starts_with("mock://") {
        return Err("Mock media has no poster image.".to_string());
    }
    let duration = job.probe.as_ref().and_then(|p| p.format.duration_secs);
    let _writer = crate::cache_crypto::cache_writer(db)?;
    let encrypt = crate::cache::checked_cache_preferences(db)?.encrypt_image_caches;
    let info = ensure_smart_poster_cached_with_crypto(
        ffmpeg_path,
        preview_dir,
        Path::new(&job.source_path),
        duration,
        prune_cache,
        encrypt,
        should_cancel,
    )?;
    if register_in_db {
        let ns = poster_namespace(encrypt);
        crate::cache::register_cache_entry(
            db,
            &info.cache_key,
            ns,
            &info.abs_path,
            Some("source"),
            Some(&job.source_path),
            info.size_bytes,
        );
        crate::cache::register_cache_entry(
            db,
            &info.cache_key,
            ns,
            &info.abs_path,
            Some("job"),
            Some(&job.id),
            info.size_bytes,
        );
    }
    Ok(InlinePreviewResult {
        rel_path: info.rel_path,
        size_bytes: info.size_bytes,
        cached: info.cached,
    })
}

/// Return a compact cached JPEG poster frame (`<=480px` wide) for a video job, preempting any
/// background tab poster warming and superseding stale selections when the user clicks rapidly.
#[tauri::command]
pub async fn get_job_poster_preview(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<InlinePreviewResult, String> {
    let my_gen = PRIORITY_POSTER_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let db = state.scheduler.db.clone();
    let job = db
        .get_job(&job_id)?
        .ok_or_else(|| "Video job not found.".to_string())?;
    let preview_dir = state.scheduler.previews.preview_dir.clone();
    let cache_posters_enabled = crate::cache::checked_cache_preferences(&db)?.posters;

    if cache_posters_enabled {
        if let Some(cached) = try_get_cached_poster(&db, &preview_dir, &job) {
            return Ok(cached);
        }
    }

    let ffmpeg_path = {
        let ts = state
            .scheduler
            .tool_status
            .lock()
            .map_err(|e| e.to_string())?;
        ts.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffmpeg_path))
            .ok_or_else(|| "FFmpeg is not configured.".to_string())?
    };

    let file_name = Path::new(&job.source_path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| job.source_rel_path.clone());

    tokio::task::spawn_blocking(move || {
        struct PriorityPosterGuard {
            app: tauri::AppHandle,
            job_id: String,
        }
        impl Drop for PriorityPosterGuard {
            fn drop(&mut self) {
                let prev = PRIORITY_POSTER_ACTIVE.fetch_sub(1, Ordering::SeqCst);
                if prev <= 1 {
                    let _ = self.app.emit(
                        "preview_task_status",
                        PreviewTaskStatus {
                            active: false,
                            job_id: self.job_id.clone(),
                            file_name: String::new(),
                        },
                    );
                }
            }
        }

        PRIORITY_POSTER_ACTIVE.fetch_add(1, Ordering::SeqCst);
        let _guard = PriorityPosterGuard {
            app: app.clone(),
            job_id: job.id.clone(),
        };
        let _ = app.emit(
            "preview_task_status",
            PreviewTaskStatus {
                active: true,
                job_id: job.id.clone(),
                file_name,
            },
        );

        let should_cancel = || PRIORITY_POSTER_GEN.load(Ordering::Relaxed) != my_gen;
        let res = ensure_job_poster_cached(
            &db,
            &ffmpeg_path,
            &preview_dir,
            &job,
            cache_posters_enabled,
            cache_posters_enabled,
            &should_cancel,
        );
        if !cache_posters_enabled {
            if let Ok(ref ok_res) = res {
                let cache_dir = preview_dir.join("posters");
                let keep_file = preview_dir.join(&ok_res.rel_path);
                prune_poster_cache(&cache_dir, &keep_file, 0);
            }
        }
        res
    })
    .await
    .map_err(|e| format!("get_job_poster_preview task failed: {e}"))?
}

/// Immediately cancel any active background tab poster warming thread.
#[tauri::command]
pub fn stop_tab_poster_warm() -> Result<(), String> {
    ACTIVE_POSTER_WARM_GEN.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// Quietly warm compact `<=480px` JPEG poster previews for videos in the active tab on a single
/// low-priority background thread. Preemptively yields whenever the user clicks a video or an
/// encode is active, and stops automatically if the user switches tabs or hides previews.
#[tauri::command]
pub fn warm_tab_posters(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<usize, String> {
    if !crate::cache::get_cache_preferences(&state.scheduler.db).posters {
        return Ok(0);
    }
    if let Ok(policy) = state.task_manager.get_background_policy() {
        if !policy.previews_enabled || policy.previews_paused {
            return Ok(0);
        }
    }
    let ffmpeg_opt = {
        let ts = state
            .scheduler
            .tool_status
            .lock()
            .map_err(|e| e.to_string())?;
        ts.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffmpeg_path))
    };
    let Some(ffmpeg_path) = ffmpeg_opt else {
        return Ok(0);
    };
    if !ffmpeg_path.is_file() {
        return Ok(0);
    }

    let jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;
    let candidates: Vec<JobRecord> = jobs
        .into_iter()
        .filter(|j| {
            !j.source_path.starts_with("mock://")
                && !is_image_source_path(Path::new(&j.source_path))
        })
        .collect();
    let count = candidates.len();
    if count == 0 {
        return Ok(0);
    }

    let gen = ACTIVE_POSTER_WARM_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let job_files: Vec<(String, String)> = candidates
        .iter()
        .map(|job| {
            let name = Path::new(&job.source_path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| job.source_rel_path.clone());
            (job.id.clone(), name)
        })
        .collect();
    let sched = state.scheduler.clone();
    let tm = state.task_manager.clone();
    let preview_dir = sched.previews.preview_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        struct WarmGuard {
            app: tauri::AppHandle,
            queue_id: String,
            total: usize,
            emitted: bool,
        }
        impl Drop for WarmGuard {
            fn drop(&mut self) {
                if self.emitted {
                    let _ = self.app.emit(
                        "poster_warm_progress",
                        PosterWarmProgress {
                            queue_id: self.queue_id.clone(),
                            done: self.total,
                            total: self.total,
                            current_file: String::new(),
                            active: false,
                            completed_job_id: None,
                            error_job_id: None,
                            error_message: None,
                            job_files: Vec::new(),
                        },
                    );
                }
            }
        }

        // Brief initial delay so tab switching and probing stay snappy
        std::thread::sleep(std::time::Duration::from_millis(450));
        if ACTIVE_POSTER_WARM_GEN.load(Ordering::Relaxed) != gen {
            return;
        }

        let mut guard = WarmGuard {
            app: app.clone(),
            queue_id: queue_id.clone(),
            total: count,
            emitted: false,
        };
        let mut initial_job_files = Some(job_files);
        let mut pending: std::collections::VecDeque<JobRecord> = candidates.into_iter().collect();
        let mut done_count: usize = 0;
        let mut extracted_count: usize = 0;

        let is_encode_active = || {
            sched
                .active_progress
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|_| ()))
                .is_some()
        };

        while let Some(job) = pending.pop_front() {
            if ACTIVE_POSTER_WARM_GEN.load(Ordering::Relaxed) != gen {
                break;
            }
            // Respect central BackgroundTaskPolicy for preview warming (disable/pause)
            loop {
                if ACTIVE_POSTER_WARM_GEN.load(Ordering::Relaxed) != gen {
                    return;
                }
                let policy = tm.get_background_policy().unwrap_or_default();
                if !policy.previews_enabled || policy.previews_paused {
                    return;
                }
                if PRIORITY_POSTER_ACTIVE.load(Ordering::Relaxed) == 0 && !is_encode_active() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(160));
            }

            if try_get_cached_poster(&sched.db, &preview_dir, &job).is_some() {
                done_count += 1;
                continue;
            }

            let fname = Path::new(&job.source_path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| job.source_rel_path.clone());

            guard.emitted = true;
            let _ = app.emit(
                "poster_warm_progress",
                PosterWarmProgress {
                    queue_id: queue_id.clone(),
                    done: done_count,
                    total: count,
                    current_file: fname.clone(),
                    active: true,
                    completed_job_id: None,
                    error_job_id: None,
                    error_message: None,
                    job_files: initial_job_files.take().unwrap_or_default(),
                },
            );

            let should_prune = extracted_count > 0 && extracted_count.is_multiple_of(40);
            let should_cancel = || {
                let policy_stopped = tm
                    .get_background_policy()
                    .map(|p| !p.previews_enabled || p.previews_paused)
                    .unwrap_or(false);
                policy_stopped
                    || ACTIVE_POSTER_WARM_GEN.load(Ordering::Relaxed) != gen
                    || PRIORITY_POSTER_ACTIVE.load(Ordering::Relaxed) > 0
                    || is_encode_active()
            };
            match ensure_job_poster_cached(
                &sched.db,
                &ffmpeg_path,
                &preview_dir,
                &job,
                true,
                should_prune,
                &should_cancel,
            ) {
                Ok(res) => {
                    done_count += 1;
                    let _ = app.emit(
                        "poster_warm_progress",
                        PosterWarmProgress {
                            queue_id: queue_id.clone(),
                            done: done_count,
                            total: count,
                            current_file: fname,
                            active: true,
                            completed_job_id: Some(job.id.clone()),
                            error_job_id: None,
                            error_message: None,
                            job_files: Vec::new(),
                        },
                    );
                    if !res.cached {
                        extracted_count += 1;
                        std::thread::sleep(std::time::Duration::from_millis(45));
                    }
                }
                Err(err) if err == POSTER_PREEMPTED_ERR => {
                    if ACTIVE_POSTER_WARM_GEN.load(Ordering::Relaxed) != gen {
                        break;
                    }
                    // Put back at front and retry after priority preview or encode completes
                    pending.push_front(job);
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
                Err(err) => {
                    done_count += 1;
                    let _ = app.emit(
                        "poster_warm_progress",
                        PosterWarmProgress {
                            queue_id: queue_id.clone(),
                            done: done_count,
                            total: count,
                            current_file: fname,
                            active: true,
                            completed_job_id: None,
                            error_job_id: Some(job.id.clone()),
                            error_message: Some(err),
                            job_files: Vec::new(),
                        },
                    );
                }
            }
        }
    });

    Ok(count)
}

#[tauri::command]
pub async fn check_tab_drive_status(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<media_shack_core::platform::TabDriveStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.check_tab_drive_status(&queue_id))
        .await
        .map_err(|e| format!("Drive status check task failed: {e}"))?
}

/// Update the native OS taskbar / dock icon progress bar (Windows `ITaskbarList3`, macOS Dock).
#[tauri::command]
pub fn set_taskbar_progress(
    window: tauri::WebviewWindow,
    status: String,
    progress: Option<u64>,
) -> Result<(), String> {
    use tauri::window::{ProgressBarState, ProgressBarStatus};
    let (pb_status, pb_progress) = match status.as_str() {
        "normal" => (ProgressBarStatus::Normal, Some(progress.unwrap_or(0).min(100))),
        "paused" => (ProgressBarStatus::Paused, Some(progress.unwrap_or(0).min(100))),
        "error" => (ProgressBarStatus::Error, Some(progress.unwrap_or(0).min(100))),
        "indeterminate" => (ProgressBarStatus::Indeterminate, None),
        _ => (ProgressBarStatus::None, None),
    };
    window
        .set_progress_bar(ProgressBarState {
            status: Some(pb_status),
            progress: pb_progress,
        })
        .map_err(|e| e.to_string())
}

// ============================================================================
// Edit Mode: Lossless Merge (M2TS/MTS/TS/MP4/MKV) & Rotate / Flip
// ============================================================================

#[tauri::command]
pub async fn edit_analyze_merge(
    state: State<'_, AppState>,
    input_paths: Vec<String>,
) -> Result<crate::video_ops::MergePreflightReport, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.edit_analyze_merge(input_paths))
        .await
        .map_err(|e| format!("edit_analyze_merge task failed: {e}"))?
}

#[tauri::command]
pub async fn edit_run_merge(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    req: crate::video_ops::MergeRequest,
) -> Result<crate::video_ops::VideoOpResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.edit_run_merge(req, move |prog| {
            let _ = app.emit("video_op_progress", prog);
        })
    })
    .await
    .map_err(|e| format!("edit_run_merge task failed: {e}"))?
}

#[tauri::command]
pub async fn edit_forward_jobs(state: State<'_, AppState>, from_queue_id: String, target_queue_id: Option<String>, job_ids: Vec<String>) -> Result<crate::models::QueueTab, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.edit_forward_jobs(&from_queue_id, target_queue_id.as_deref(), None, &job_ids, false)).await.map_err(|e| e.to_string())?
}
#[tauri::command]
pub fn edit_workspace_clips(state: State<'_, AppState>, queue_id: String) -> Result<Vec<String>, String> {
    state.service.edit_workspace_clips(&queue_id)
}
#[tauri::command]
pub async fn edit_add_local_clips(state: State<'_, AppState>, queue_id: String, paths: Vec<String>) -> Result<(), String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.edit_add_local_clips(&queue_id, &paths)).await.map_err(|e| e.to_string())?
}
#[tauri::command]
pub fn edit_move_clip(state: State<'_, AppState>, queue_id: String, target_queue_id: String, path: String) -> Result<(), String> {
    state.service.edit_move_clip(&queue_id, &target_queue_id, &path)
}
#[tauri::command]
pub fn edit_queue_steps(state: State<'_, AppState>, queue_id: String) -> Result<Vec<media_shack_core::app_service::edit_queue::EditQueueStep>, String> {
    state.service.edit_queue_steps(&queue_id)
}
#[tauri::command]
pub async fn edit_queue_add(app: tauri::AppHandle, state: State<'_, AppState>, req: crate::video_ops::RotateRequest) -> Result<(), String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.edit_queue_add(req, Arc::new(move |p| { let _ = app.emit("video_op_progress",p); }))).await.map_err(|e| e.to_string())?
}
#[tauri::command]
pub fn edit_queue_stop(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state.service.edit_queue_stop(&queue_id)
}
#[tauri::command]
pub fn edit_queue_retry(app: tauri::AppHandle, state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state.service.edit_queue_retry(&queue_id, Arc::new(move |p| { let _=app.emit("video_op_progress",p); }))
}
#[tauri::command]
pub fn edit_queue_clear(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state.service.edit_queue_clear(&queue_id)
}

#[tauri::command]
pub async fn edit_inspect_chapters(
    state: State<'_, AppState>,
    input_path: String,
) -> Result<crate::video_ops::VideoChaptersInspection, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.edit_inspect_chapters(input_path))
        .await
        .map_err(|e| format!("edit_inspect_chapters task failed: {e}"))?
}

#[tauri::command]
pub async fn edit_write_chapters(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    req: crate::video_ops::ChaptersRequest,
) -> Result<crate::video_ops::VideoOpResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.edit_write_chapters(req, move |prog| {
            let _ = app.emit("video_op_progress", prog);
        })
    })
    .await
    .map_err(|e| format!("edit_write_chapters task failed: {e}"))?
}

#[tauri::command]
pub fn edit_cancel_op(state: State<'_, AppState>, op_id: Option<String>) -> bool {
    state.service.edit_cancel_op(op_id.as_deref())
}

// ============================================================================
// Transcode Playground: Preset Shootouts & Bounded Parameter Sweeps
// ============================================================================

#[tauri::command]
pub fn playground_get_session(
    state: State<'_, AppState>,
) -> Option<crate::playground::PlaygroundSession> {
    state.service.playground_get_session()
}

#[tauri::command]
pub async fn playground_probe_source(
    state: State<'_, AppState>,
    source_path: String,
) -> Result<crate::playground::PlaygroundSourceInfo, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.playground_probe_source(&source_path))
        .await
        .map_err(|e| format!("playground_probe_source task failed: {e}"))?
}

#[tauri::command]
pub async fn playground_start_run(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    req: crate::playground::PlaygroundRunRequest,
) -> Result<crate::playground::PlaygroundSession, String> {
    let svc = state.service.clone();
    // Probe and open the bounded set of clips away from the webview event loop.
    tokio::task::spawn_blocking(move || {
        svc.playground_start_run(req, move |sess| {
            let _ = app.emit("playground_updated", sess);
        })
    })
    .await
    .map_err(|e| format!("playground_start_run task failed: {e}"))?
}

#[tauri::command]
pub fn playground_cancel_run(state: State<'_, AppState>) -> bool {
    state.service.playground_cancel_run()
}

#[tauri::command]
pub fn playground_clear_cache(state: State<'_, AppState>) -> Result<u64, String> {
    state.service.playground_clear_cache()
}
