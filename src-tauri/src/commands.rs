use crate::cleanup::{build_cleanup_candidates, execute_cleanup_for_job_with_options};
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, build_track_plan, derive_destination_root_from_job, probe_file,
    resolve_destination_path_with_config,
};
use crate::platform::{
    capture_file_identity, disk_space_for_path, open_in_default_player, reveal_in_file_manager,
};
pub use crate::queue_ops::{
    enqueue_jobs_in_db, replace_original_with_completed_output_in_db, BatchResolveItemResult,
    BatchResolveResult, PendingJobPatch, StartQueueResponse,
};
use crate::scanner::scan_import_paths_with_progress;
use crate::scheduler::{PendingSampleRequest, Scheduler};
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{ipc::Response, Emitter, State};
use uuid::Uuid;

static ACTIVE_PROBE_JOBS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn active_probe_set() -> &'static Mutex<HashSet<String>> {
    ACTIVE_PROBE_JOBS.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn enqueue_background_probes(
    app: tauri::AppHandle,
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

    tauri::async_runtime::spawn_blocking(move || {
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
            let next_idx = std::sync::atomic::AtomicUsize::new(0);
            let done_count = std::sync::atomic::AtomicUsize::new(0);
            let last_prog_emit = std::sync::Mutex::new(
                std::time::Instant::now()
                    .checked_sub(std::time::Duration::from_secs(1))
                    .unwrap_or_else(std::time::Instant::now),
            );
            let app_ref = &app;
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
                            let _ = app_ref.emit(
                                "probe_stats_progress",
                                ProbeStatsProgress {
                                    queue_id: qid_ref.clone(),
                                    done: already_probed + done_now,
                                    total: grand_total,
                                    current_file: fname.clone(),
                                },
                            );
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
                        let _ =
                            app_ref.emit("job_stats_updated", serde_json::json!({ "job": job }));
                    });
                }
            });

            let _ = app.emit(
                "probe_stats_progress",
                ProbeStatsProgress {
                    queue_id: qid,
                    done: grand_total,
                    total: grand_total,
                    current_file: String::new(),
                },
            );
            sched.emit_snapshot_changed();
            sched.wake_scheduler();
        }
    });

    count
}

fn heal_stale_ffprobe_errors(sched: &Scheduler, jobs: &mut [JobRecord]) {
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

pub fn resume_pending_probes_on_startup(app: tauri::AppHandle, sched: Arc<Scheduler>) {
    if let Ok(mut all_jobs) = sched.db.list_all_jobs() {
        heal_stale_ffprobe_errors(&sched, &mut all_jobs);
        enqueue_background_probes(app, sched, all_jobs, 500);
    }
}

#[tauri::command]
pub fn resume_pending_probes(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let mut all_jobs = state.scheduler.db.list_all_jobs()?;
    heal_stale_ffprobe_errors(&state.scheduler, &mut all_jobs);
    Ok(enqueue_background_probes(
        app,
        state.scheduler.clone(),
        all_jobs,
        0,
    ))
}

#[tauri::command]
pub fn reload_ffprobe_data(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: Option<String>,
    job_ids: Option<Vec<String>>,
) -> Result<usize, String> {
    let _ = state.scheduler.refresh_tools(true);
    let all_jobs = state.scheduler.db.list_all_jobs()?;
    let id_filter: Option<HashSet<String>> = job_ids
        .filter(|v| !v.is_empty())
        .map(|v| v.into_iter().collect());
    let now = Utc::now().timestamp();
    let mut targets = Vec::new();

    for mut j in all_jobs {
        if let Some(ref ids) = id_filter {
            if !ids.contains(&j.id) {
                continue;
            }
        } else if let Some(ref qid) = queue_id {
            if &j.queue_id != qid {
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
        let _ = state.scheduler.db.upsert_job(&j);
        targets.push(j);
    }

    if !targets.is_empty() {
        let _ = app.emit("snapshot_changed", ());
    }
    Ok(enqueue_background_probes(
        app,
        state.scheduler.clone(),
        targets,
        0,
    ))
}

pub struct AppState {
    pub scheduler: Arc<Scheduler>,
    pub comparison_decoder: media_shack_core::mpv_decoder::MpvFramePairDecoder,
    pub comparison_decoder_users: Mutex<usize>,
    pub task_manager: Arc<crate::tasks::TaskManager>,
    pub active_scans: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub _instance_lock: Arc<Mutex<Option<crate::platform::InstanceLock>>>,
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.scheduler.build_snapshot()
}

#[tauri::command]
pub fn get_ui_filters(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    state.scheduler.db.get_workspace_json("ws_ui_filters")
}

#[tauri::command]
pub fn save_ui_filters(
    state: State<'_, AppState>,
    section: String,
    value: serde_json::Value,
) -> Result<(), String> {
    let mut all: serde_json::Map<String, serde_json::Value> =
        state.scheduler.db.get_workspace_json("ws_ui_filters")?;
    all.insert(section, value);
    state
        .scheduler
        .db
        .set_workspace_json("ws_ui_filters", &serde_json::Value::Object(all))
}

#[tauri::command]
pub fn locate_ffmpeg_tools(
    state: State<'_, AppState>,
    ffmpeg_path: Option<String>,
    ffprobe_path: Option<String>,
    tools_dir: Option<String>,
    reset_to_auto: Option<bool>,
) -> Result<ToolStatus, String> {
    media_shack_core::tools::apply_tool_location_settings(
        &state.scheduler.db,
        ffmpeg_path.as_deref(),
        ffprobe_path.as_deref(),
        tools_dir.as_deref(),
        reset_to_auto.unwrap_or(false),
    )?;
    let ts = state.scheduler.refresh_tools(true);
    state.scheduler.emit_snapshot_changed();
    Ok(ts)
}

#[tauri::command]
pub fn recheck_tools(state: State<'_, AppState>) -> Result<ToolStatus, String> {
    let ts = state.scheduler.refresh_tools(true);
    state.scheduler.emit_snapshot_changed();
    Ok(ts)
}

#[tauri::command]
pub async fn get_resource_catalog(
    state: State<'_, AppState>,
) -> Result<media_shack_core::resources::ResourceCatalogStatus, String> {
    let db = state.scheduler.db.clone();
    let cached_tools = state.scheduler.tool_status.lock().ok().map(|g| g.clone());
    tokio::task::spawn_blocking(move || {
        media_shack_core::resources::get_resource_catalog_status(&db, cached_tools.as_ref())
    })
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
    let sched = state.scheduler.clone();
    let db = state.scheduler.db.clone();
    let force_dl = force.unwrap_or(false);
    let outcome = tokio::task::spawn_blocking(move || {
        let cb = |p: &media_shack_core::intelligence::ModelDownloadProgress| {
            let _ = app.emit("model-download-progress", p);
        };
        media_shack_core::resources::download_resource_with_progress(
            &db,
            &resource_id,
            force_dl,
            Some(&cb),
        )
    })
    .await
    .map_err(|e| format!("download_resource task failed: {e}"))??;

    let _ = sched.refresh_tools(true);
    sched.emit_snapshot_changed();
    Ok(outcome)
}

#[tauri::command]
pub fn create_queue_tab(
    state: State<'_, AppState>,
    name: Option<String>,
    tab_type: Option<TabType>,
) -> Result<QueueTab, String> {
    let queues = state.scheduler.db.list_queues()?;
    let next_order = queues.iter().map(|q| q.tab_order).max().unwrap_or(-1) + 1;
    let resolved_type = tab_type.unwrap_or(TabType::Encode);
    let tab_name = name.unwrap_or_else(|| match resolved_type {
        TabType::Explore => format!("Workspace {}", queues.len() + 1),
        TabType::Organize => format!("Organize {}", queues.len() + 1),
        TabType::Repair => format!("Repair {}", queues.len() + 1),
        TabType::Encode => format!("Queue {}", queues.len() + 1),
    });
    let q = QueueTab {
        id: Uuid::new_v4().to_string(),
        name: tab_name,
        tab_order: next_order,
        tab_type: resolved_type,
        profile_id: None,
        profile_name: None,
        recipe: EncodeRecipe::archive_balanced_default(),
        priority: ProcessPriority::Background,
        recursive_import: true,
        destination_root: None,
        output_config: OutputConfig::default(),
        keep_awake: true,
        error_policy: ErrorPolicy::Continue,
        min_savings_enabled: false,
        min_savings_pct: 15.0,
        min_savings_mb: 0.0,
        cleanup_policy: CleanupPolicy::KeepOriginals,
        full_decode_verify: false,
        is_running: false,
        is_paused: false,
        pause_after_current: false,
        waiting_reason: None,
    };
    state.scheduler.db.upsert_queue(&q)?;
    state.scheduler.db.set_setting("active_queue_id", &q.id)?;
    state.scheduler.emit_snapshot_changed();
    Ok(q)
}

#[tauri::command]
pub async fn create_mock_organize_stress_tab(
    state: State<'_, AppState>,
    count: Option<usize>,
) -> Result<QueueTab, String> {
    let total = count.unwrap_or(50_000).clamp(10, 200_000);
    let sched = state.scheduler.clone();

    let q = tokio::task::spawn_blocking(move || -> Result<QueueTab, String> {
        let queues = sched.db.list_queues()?;
        let next_order = queues.iter().map(|q| q.tab_order).max().unwrap_or(-1) + 1;
        let label = if total >= 1_000 && total % 1_000 == 0 {
            format!("{}k", total / 1_000)
        } else {
            total.to_string()
        };
        let q = QueueTab {
            id: Uuid::new_v4().to_string(),
            name: format!("Mock Stress ({})", label),
            tab_order: next_order,
            tab_type: TabType::Organize,
            profile_id: None,
            profile_name: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            priority: ProcessPriority::Background,
            recursive_import: true,
            destination_root: None,
            output_config: OutputConfig::default(),
            keep_awake: true,
            error_policy: ErrorPolicy::Continue,
            min_savings_enabled: false,
            min_savings_pct: 15.0,
            min_savings_mb: 0.0,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            full_decode_verify: false,
            is_running: false,
            is_paused: false,
            pause_after_current: false,
            waiting_reason: None,
        };

        let now = Utc::now().timestamp();
        let batch_id = Uuid::new_v4().to_string();
        let recipe = q.recipe.clone();
        let folders = [
            "2023/Camera_A",
            "2024/Drone_4K",
            "2024/Phone_Backup",
            "2025/Downloads",
            "2025/Archive",
            "2025/ScreenCaptures",
            "2026/Exports",
            "2026/Imports",
        ];
        let codecs = ["h264", "hevc", "h264", "av1", "h264", "prores"];
        let tiers: [(u32, u32, u64); 4] = [
            (3840, 2160, 28_000_000),
            (2560, 1440, 16_000_000),
            (1920, 1080, 9_500_000),
            (1280, 720, 4_200_000),
        ];
        let copy_suffixes = ["", "_copy", "_backup", " (1)"];

        let mut rng: u64 = 0x5EED_50A0_CAFE_BABEu64 ^ (now as u64);
        let mut next_u64 = || -> u64 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };

        let exact_target = (total * 35) / 100;
        let visual_target = (total * 10) / 100;
        let mut jobs: Vec<JobRecord> = Vec::with_capacity(total);
        let mut pos: usize = 0;
        let mut exact_group_idx: usize = 0;
        let mut visual_group_idx: usize = 0;

        let make_job = |pos: usize,
                        rel_path: String,
                        codec: &str,
                        w: u32,
                        h: u32,
                        dur_secs: f64,
                        bit_rate: u64,
                        input_bytes: u64,
                        head_hash: String,
                        full_blake3: String|
         -> JobRecord {
            let source_path = format!("mock://stress-50k/{}", rel_path);
            let probe = ProbeResult {
                format: FormatInfo {
                    format_name: "mov,mp4,m4a,3gp,3g2,mj2".to_string(),
                    format_long_name: Some("QuickTime / MOV (Mock)".to_string()),
                    duration_secs: Some(dur_secs),
                    size_bytes: Some(input_bytes),
                    bit_rate: Some(bit_rate),
                    tags: HashMap::new(),
                },
                streams: vec![StreamInfo {
                    index: 0,
                    codec_type: "video".to_string(),
                    codec_name: codec.to_string(),
                    codec_long_name: None,
                    profile: None,
                    width: Some(w),
                    height: Some(h),
                    sample_aspect_ratio: None,
                    display_aspect_ratio: None,
                    pix_fmt: Some("yuv420p".to_string()),
                    bit_depth: Some(8),
                    color_range: None,
                    color_space: None,
                    color_transfer: None,
                    color_primaries: None,
                    field_order: None,
                    r_frame_rate: Some("30/1".to_string()),
                    avg_frame_rate: Some("30/1".to_string()),
                    is_vfr: false,
                    time_base: None,
                    duration_secs: Some(dur_secs),
                    bit_rate: Some(bit_rate),
                    channels: None,
                    channel_layout: None,
                    sample_rate: None,
                    nb_frames: None,
                    language: None,
                    title: None,
                    rotation: None,
                    side_data_types: Vec::new(),
                    disposition: DispositionInfo::default(),
                    tags: HashMap::new(),
                }],
                chapters: Vec::new(),
            };
            JobRecord {
                id: format!("mock-{}-{:06}", &q.id[..8], pos),
                queue_id: q.id.clone(),
                batch_id: batch_id.clone(),
                position: pos as i64,
                source_path: source_path.clone(),
                source_rel_path: rel_path,
                source_root: Some("mock://stress-50k".to_string()),
                source_fingerprint: Some(SourceFingerprint {
                    volume_id: "mock-vol-1".to_string(),
                    file_id: format!("mock-ino-{:07}", pos),
                    size_bytes: input_bytes,
                    mtime_ns: now * 1_000_000_000,
                    head_hash,
                    link_count: 1,
                    full_blake3: Some(full_blake3),
                }),
                destination_path: format!("{}.hevc.mkv", source_path),
                dest_volume_id: None,
                output_mode: OutputMode::TemplateFolder,
                replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
                staged_path: None,
                staged_bytes: None,
                recipe: recipe.clone(),
                compat_overrides: CompatOverrides::default(),
                status: JobStatus::Listed,
                status_reason: None,
                probe: Some(probe),
                plan: None,
                input_bytes,
                output_bytes: None,
                output_fingerprint: None,
                error_stage: None,
                error_message: None,
                diagnostics: None,
                cleanup_policy: CleanupPolicy::KeepOriginals,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: false,
                min_savings_pct: 15.0,
                min_savings_mb: 0.0,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: now,
                updated_at: now,
                completed_at: None,
            }
        };

        // 1. Exact duplicate clusters (2-4 identical copies each)
        while pos < exact_target {
            let group_size = (2 + (next_u64() % 3) as usize).min(exact_target - pos);
            if group_size < 2 {
                break;
            }
            let codec = codecs[(next_u64() as usize) % codecs.len()];
            let (w, h, base_br) = tiers[(next_u64() as usize) % tiers.len()];
            let dur = 20.0 + (next_u64() % 1200) as f64;
            let br = base_br + (next_u64() % 4_000_000);
            let bytes = ((br as f64 * dur) / 8.0).max(5_000_000.0) as u64;
            let b3 = format!("mock-b3-exact-{:06}", exact_group_idx);
            let hh = format!("mock-hh-exact-{:06}", exact_group_idx);
            let base_folder_idx = (next_u64() as usize) % folders.len();
            for copy_idx in 0..group_size {
                let folder = folders[(base_folder_idx + copy_idx) % folders.len()];
                let suffix = copy_suffixes[copy_idx % copy_suffixes.len()];
                let rel = format!("{}/CLIP_{:06}{}.mp4", folder, exact_group_idx, suffix);
                jobs.push(make_job(
                    pos,
                    rel,
                    codec,
                    w,
                    h,
                    dur,
                    br,
                    bytes,
                    hh.clone(),
                    b3.clone(),
                ));
                pos += 1;
            }
            exact_group_idx += 1;
        }

        // 2. Visually similar clusters (2-3 re-encoded/resized variants each)
        let visual_end = (pos + visual_target).min(total);
        while pos < visual_end {
            let group_size = (2 + (next_u64() % 2) as usize).min(visual_end - pos);
            if group_size < 2 {
                break;
            }
            let dur = 30.0 + (next_u64() % 900) as f64;
            let vis_key = format!("mock-vis-{:06}", visual_group_idx);
            let base_folder_idx = (next_u64() as usize) % folders.len();
            for var_idx in 0..group_size {
                let (w, h, base_br) = tiers[(var_idx) % tiers.len()];
                let codec = if var_idx == 0 { "h264" } else { "hevc" };
                let br = base_br + (next_u64() % 2_000_000);
                let bytes = ((br as f64 * dur) / 8.0).max(4_000_000.0) as u64;
                let folder = folders[(base_folder_idx + var_idx) % folders.len()];
                let tag = if var_idx == 0 {
                    "master"
                } else if var_idx == 1 {
                    "1080p_reencode"
                } else {
                    "720p_export"
                };
                let rel = format!("{}/SCENE_{:06}_{}.mp4", folder, visual_group_idx, tag);
                let b3 = format!("mock-b3-vis-{:06}-{}", visual_group_idx, var_idx);
                jobs.push(make_job(
                    pos,
                    rel,
                    codec,
                    w,
                    h,
                    dur,
                    br,
                    bytes,
                    vis_key.clone(),
                    b3,
                ));
                pos += 1;
            }
            visual_group_idx += 1;
        }

        // 3. Unique files
        while pos < total {
            let folder = folders[(next_u64() as usize) % folders.len()];
            let codec = codecs[(next_u64() as usize) % codecs.len()];
            let (w, h, base_br) = tiers[(next_u64() as usize) % tiers.len()];
            let dur = 15.0 + (next_u64() % 1800) as f64;
            let br = base_br + (next_u64() % 5_000_000);
            let bytes = ((br as f64 * dur) / 8.0).max(3_000_000.0) as u64;
            let rel = format!("{}/VID_{:06}.mp4", folder, pos);
            let b3 = format!("mock-b3-uniq-{:07}", pos);
            let hh = format!("mock-hh-uniq-{:07}", pos);
            jobs.push(make_job(pos, rel, codec, w, h, dur, br, bytes, hh, b3));
            pos += 1;
        }

        sched.db.upsert_queue(&q)?;
        sched.db.upsert_jobs_batch(&jobs)?;
        let mut meta_map: HashMap<String, TabWorkspaceMeta> = sched
            .db
            .get_workspace_json("ws_tab_meta")
            .unwrap_or_default();
        meta_map.insert(
            q.id.clone(),
            TabWorkspaceMeta {
                resource_source: Some(format!(
                    "mock://stress-50k ({} synthetic videos · virtual FS)",
                    total
                )),
                ..TabWorkspaceMeta::default()
            },
        );
        let _ = sched.db.set_workspace_json("ws_tab_meta", &meta_map);
        sched.db.set_setting("active_queue_id", &q.id)?;
        sched.emit_snapshot_changed();
        Ok(q)
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(q)
}

#[tauri::command]
pub fn rename_queue_tab(
    state: State<'_, AppState>,
    queue_id: String,
    name: String,
) -> Result<(), String> {
    let mut q = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    q.name = name.trim().to_string();
    state.scheduler.db.upsert_queue(&q)?;
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn delete_queue_tab(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    let queues = state.scheduler.db.list_queues()?;
    if queues.len() <= 1 {
        return Err("At least one queue tab must remain open.".to_string());
    }
    let jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;
    if jobs.iter().any(|j| {
        matches!(
            j.status,
            JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        )
    }) {
        return Err("Stop or cancel active job before closing this queue tab.".to_string());
    }
    state.scheduler.db.delete_queue(&queue_id)?;
    if let Ok(mut meta_map) = state
        .scheduler
        .db
        .get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta")
    {
        meta_map.remove(&queue_id);
        let _ = state
            .scheduler
            .db
            .set_workspace_json("ws_tab_meta", &meta_map);
    }
    if let Ok(mut dedupe_map) = state
        .scheduler
        .db
        .get_workspace_json::<HashMap<String, Vec<TabDedupeGroup>>>("ws_tab_dedupe_groups")
    {
        dedupe_map.remove(&queue_id);
        let _ = state
            .scheduler
            .db
            .set_workspace_json("ws_tab_dedupe_groups", &dedupe_map);
    }
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn select_queue_tab(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state
        .scheduler
        .db
        .set_setting("active_queue_id", &queue_id)?;
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn set_queue_tab_type(
    state: State<'_, AppState>,
    queue_id: String,
    tab_type: TabType,
) -> Result<QueueTab, String> {
    let mut q = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue tab not found".to_string())?;
    q.tab_type = tab_type;
    state.scheduler.db.upsert_queue(&q)?;
    state.scheduler.emit_snapshot_changed();
    Ok(q)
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
pub fn export_repair_report(
    state: State<'_, AppState>,
    queue_id: String,
    dest_path: String,
    format: String,
) -> Result<(), String> {
    let rec = state
        .scheduler
        .db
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
}

#[derive(Debug, serde::Deserialize)]
pub struct QueueSettingsPatch {
    pub recipe: EncodeRecipe,
    pub priority: ProcessPriority,
    pub recursive_import: bool,
    pub destination_root: Option<String>,
    #[serde(default)]
    pub output_config: OutputConfig,
    pub keep_awake: bool,
    pub error_policy: ErrorPolicy,
    pub min_savings_enabled: bool,
    pub min_savings_pct: f64,
    #[serde(default)]
    pub min_savings_mb: f64,
    pub cleanup_policy: CleanupPolicy,
    pub full_decode_verify: bool,
}

#[tauri::command]
pub fn update_queue_settings(
    state: State<'_, AppState>,
    queue_id: String,
    patch: QueueSettingsPatch,
) -> Result<QueueTab, String> {
    apply_output_regex_to_stem("check", &patch.output_config)?;
    let mut q = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    let mut recipe = patch.recipe;
    if recipe.family == PresetFamily::Archive {
        let (min_crf, max_crf) = recipe.codec.crf_range();
        recipe.crf = recipe.crf.clamp(min_crf, max_crf);
    }
    q.recipe = recipe;
    q.priority = patch.priority;
    q.recursive_import = patch.recursive_import;
    q.destination_root = patch.destination_root;
    q.output_config = patch.output_config;
    q.keep_awake = patch.keep_awake;
    q.error_policy = patch.error_policy;
    q.min_savings_enabled = patch.min_savings_enabled;
    q.min_savings_pct = patch.min_savings_pct.clamp(0.0, 95.0);
    q.min_savings_mb = patch.min_savings_mb.max(0.0).min(100_000.0);
    q.cleanup_policy = patch.cleanup_policy;
    q.full_decode_verify = patch.full_decode_verify;
    state.scheduler.db.upsert_queue(&q)?;
    state.scheduler.apply_priority_for_queue(&q.id, q.priority);
    state.scheduler.emit_snapshot_changed();
    Ok(q)
}

fn apply_queue_config_to_job(
    q: &QueueTab,
    job: &mut JobRecord,
    reserved: &mut HashSet<String>,
    ffprobe_opt: Option<&PathBuf>,
    force_ready_on_ok: bool,
    preserve_existing_dest_reservation: bool,
) -> Result<(), String> {
    if !preserve_existing_dest_reservation {
        reserved.remove(&job.destination_path.to_ascii_lowercase());
    }
    job.recipe = q.recipe.clone();
    job.output_mode = q.output_config.mode;
    job.replace_behavior = q.output_config.replace_behavior;
    job.min_savings_enabled = q.min_savings_enabled;
    job.min_savings_pct = q.min_savings_pct;
    job.min_savings_mb = q.min_savings_mb;
    // Applying settings requires fresh cleanup consent if policy changed
    job.cleanup_policy = q.cleanup_policy;
    job.consent_id = None;

    let dest_root = q
        .destination_root
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            derive_destination_root_from_job(
                Path::new(&job.destination_path),
                Path::new(&job.source_rel_path),
            )
        });
    let new_dest = resolve_destination_path_with_config(
        Path::new(&job.source_path),
        Path::new(&job.source_rel_path),
        &dest_root,
        &job.recipe,
        &q.output_config,
        reserved,
    )?;
    job.destination_path = new_dest.to_string_lossy().to_string();
    if let Some(dp) = Path::new(&job.destination_path).parent() {
        if let Ok(vs) = disk_space_for_path(dp) {
            job.dest_volume_id = Some(vs.volume_id);
        }
    }

    // Recompute stream plan using cached probe when available (avoids stalling network shares)
    let probe_res = if let Some(cached) = job.probe.clone() {
        Ok(cached)
    } else if let Some(fp_bin) = ffprobe_opt {
        probe_file(fp_bin, Path::new(&job.source_path))
    } else {
        Err("ffprobe not available".to_string())
    };
    match probe_res {
        Ok(probe) => {
            let plan = build_track_plan(
                Path::new(&job.source_path),
                &probe,
                &job.recipe,
                &job.compat_overrides,
            );
            if plan.is_ready {
                let was_queued = job.status == JobStatus::Queued;
                job.status = if force_ready_on_ok {
                    JobStatus::Ready
                } else if was_queued {
                    JobStatus::Queued
                } else {
                    JobStatus::Ready
                };
                job.status_reason = None;
                job.error_stage = None;
                job.error_message = None;
            } else {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("planning".to_string());
                job.error_message = plan.issues.first().map(|i| i.summary.clone());
            }
            job.probe = Some(probe);
            job.plan = Some(plan);
        }
        Err(e) => {
            if ffprobe_opt.is_some() {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(e);
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn apply_queue_settings_to_waiting(
    state: State<'_, AppState>,
    queue_id: String,
    job_ids: Option<Vec<String>>,
) -> Result<usize, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let q = sched
            .db
            .get_queue(&queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        apply_output_regex_to_stem("check", &q.output_config)?;
        let ffprobe_opt = sched.tool_status.lock().ok().and_then(|t| {
            t.capabilities
                .as_ref()
                .map(|c| PathBuf::from(&c.ffprobe_path))
        });
        let all_jobs = sched.db.list_all_jobs()?;
        let mut reserved: HashSet<String> = all_jobs
            .iter()
            .map(|j| j.destination_path.to_ascii_lowercase())
            .collect();

        let id_filter: Option<HashSet<String>> = job_ids.map(|v| v.into_iter().collect());
        let mut updated = 0usize;

        for mut job in sched.db.list_jobs_for_queue(&queue_id)? {
            if job.status == JobStatus::Listed || !job.status.is_pending_editable() {
                continue;
            }
            if let Some(ref set) = id_filter {
                if !set.contains(&job.id) {
                    continue;
                }
            }
            apply_queue_config_to_job(
                &q,
                &mut job,
                &mut reserved,
                ffprobe_opt.as_ref(),
                false,
                false,
            )?;
            sched.previews.mark_sample_stale_if_matching(&job.id);
            job.updated_at = Utc::now().timestamp();
            sched.db.upsert_job(&job)?;
            updated += 1;
        }

        sched.emit_snapshot_changed();
        Ok(updated)
    })
    .await
    .map_err(|e| format!("apply_queue_settings_to_waiting task failed: {e}"))?
}

#[tauri::command]
pub fn save_named_preset(
    state: State<'_, AppState>,
    name: String,
    recipe: EncodeRecipe,
) -> Result<NamedPreset, String> {
    let p = state.scheduler.db.save_named_preset(name.trim(), &recipe)?;
    state.scheduler.emit_snapshot_changed();
    Ok(p)
}

#[tauri::command]
pub fn delete_named_preset(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.scheduler.db.delete_named_preset(&id)?;
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn save_profile_from_queue(
    state: State<'_, AppState>,
    queue_id: String,
    name: String,
    existing_profile_id: Option<String>,
) -> Result<Profile, String> {
    let mut q = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    let now = Utc::now().timestamp();
    let existing = existing_profile_id.and_then(|pid| {
        state
            .scheduler
            .db
            .list_profiles()
            .ok()
            .and_then(|list| list.into_iter().find(|p| p.id == pid))
    });

    let profile = Profile {
        id: existing
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| Uuid::new_v4().to_string()),
        name: name.trim().to_string(),
        recipe: q.recipe.clone(),
        priority: q.priority,
        recursive_import: q.recursive_import,
        destination_root: q.destination_root.clone(),
        output_config: q.output_config.clone(),
        keep_awake: q.keep_awake,
        error_policy: q.error_policy,
        min_savings_enabled: q.min_savings_enabled,
        min_savings_pct: q.min_savings_pct,
        min_savings_mb: q.min_savings_mb,
        cleanup_policy: q.cleanup_policy,
        full_decode_verify: q.full_decode_verify,
        created_at: existing.as_ref().map(|p| p.created_at).unwrap_or(now),
        updated_at: now,
    };

    state.scheduler.db.save_profile(&profile)?;
    q.profile_id = Some(profile.id.clone());
    q.profile_name = Some(profile.name.clone());
    state.scheduler.db.upsert_queue(&q)?;
    state.scheduler.emit_snapshot_changed();
    Ok(profile)
}

#[tauri::command]
pub fn delete_profile(state: State<'_, AppState>, profile_id: String) -> Result<(), String> {
    state.scheduler.db.delete_profile(&profile_id)?;
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn select_profile_for_queue(
    state: State<'_, AppState>,
    queue_id: String,
    profile_id: String,
) -> Result<QueueTab, String> {
    let profile = state
        .scheduler
        .db
        .list_profiles()?
        .into_iter()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| "Profile not found".to_string())?;
    let mut q = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    q.profile_id = Some(profile.id);
    q.profile_name = Some(profile.name);
    q.recipe = profile.recipe;
    q.priority = profile.priority;
    q.recursive_import = profile.recursive_import;
    q.destination_root = profile.destination_root;
    q.output_config = profile.output_config;
    q.keep_awake = profile.keep_awake;
    q.error_policy = profile.error_policy;
    q.min_savings_enabled = profile.min_savings_enabled;
    q.min_savings_pct = profile.min_savings_pct;
    q.min_savings_mb = profile.min_savings_mb;
    q.cleanup_policy = profile.cleanup_policy;
    q.full_decode_verify = profile.full_decode_verify;
    state.scheduler.db.upsert_queue(&q)?;
    state.scheduler.emit_snapshot_changed();
    Ok(q)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProbeStatsProgress {
    pub queue_id: String,
    pub done: usize,
    pub total: usize,
    pub current_file: String,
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
    // Capture queue & settings snapshot immediately at drop/import time!
    let queue = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    let existing_jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;
    let ffprobe_path = state.scheduler.tool_status.lock().ok().and_then(|t| {
        t.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffprobe_path))
    });
    let rec = recursive.unwrap_or(queue.recursive_import);
    let fast_defer = defer_probe.unwrap_or(queue.tab_type != TabType::Encode);
    let scan_cancel = Arc::new(AtomicBool::new(false));
    let temp_key = Uuid::new_v4().to_string();
    if let Ok(mut map) = state.active_scans.lock() {
        map.insert(temp_key.clone(), scan_cancel.clone());
    }

    let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let app_handle = app.clone();
    let res = tokio::task::spawn_blocking(move || {
        scan_import_paths_with_progress(
            ffprobe_path.as_deref(),
            &queue,
            &existing_jobs,
            &path_bufs,
            rec,
            destination_root_override.as_deref(),
            &scan_cancel,
            fast_defer,
            move |prog| {
                let _ = app_handle.emit("import_scan_progress", prog);
            },
        )
    })
    .await
    .map_err(|e| format!("Scan task failed: {e}"))?;

    if let Ok(mut map) = state.active_scans.lock() {
        map.remove(&temp_key);
    }
    Ok(res)
}

#[tauri::command]
pub fn cancel_import_scan(state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(map) = state.active_scans.lock() {
        for flag in map.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[derive(Debug, serde::Deserialize)]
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

#[tauri::command]
pub fn commit_staged_import(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    destination_root: String,
    mut recipe: EncodeRecipe,
    items: Vec<CommitImportItem>,
) -> Result<Vec<JobRecord>, String> {
    if recipe.family == PresetFamily::Archive {
        let (min_crf, max_crf) = recipe.codec.crf_range();
        recipe.crf = recipe.crf.clamp(min_crf, max_crf);
    }
    let mut queue = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    if queue.destination_root.is_none() {
        queue.destination_root = Some(destination_root.clone());
        state.scheduler.db.upsert_queue(&queue)?;
    }

    let all_jobs = state.scheduler.db.list_all_jobs()?;
    let mut reserved: HashSet<String> = all_jobs
        .iter()
        .map(|j| j.destination_path.to_ascii_lowercase())
        .collect();
    let mut next_pos = state.scheduler.db.next_job_position(&queue_id)?;
    let batch_id = Uuid::new_v4().to_string();
    let now = Utc::now().timestamp();
    let dest_root_path = PathBuf::from(&destination_root);
    let mut added = Vec::new();

    for it in items {
        let src_path = PathBuf::from(&it.source_path);
        let fp = capture_file_identity(&src_path).ok();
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
                // Deferred probe: stays in Video List (Listed) while stats compute asynchronously
                (
                    JobStatus::Listed,
                    Some("Computing media stats…".to_string()),
                    None,
                    None,
                )
            };

        let job = JobRecord {
            id: Uuid::new_v4().to_string(),
            queue_id: queue_id.clone(),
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
        state.scheduler.db.upsert_job(&job)?;
        added.push(job);
    }

    if !added.is_empty() {
        let mut meta_map: HashMap<String, TabWorkspaceMeta> = state
            .scheduler
            .db
            .get_workspace_json("ws_tab_meta")
            .unwrap_or_default();
        let entry = meta_map.entry(queue_id.clone()).or_default();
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
            let _ = state
                .scheduler
                .db
                .set_workspace_json("ws_tab_meta", &meta_map);
        }
    }

    state.scheduler.wake_scheduler();
    state.scheduler.emit_snapshot_changed();

    // Asynchronously probe any files that were loaded fast without stats yet
    enqueue_background_probes(app, state.scheduler.clone(), added.clone(), 0);

    Ok(added)
}

#[tauri::command]
pub fn update_pending_job(
    state: State<'_, AppState>,
    job_id: String,
    patch: PendingJobPatch,
) -> Result<JobRecord, String> {
    crate::queue_ops::update_pending_job_in_scheduler(&state.scheduler, &job_id, patch)
}

#[tauri::command]
pub fn reorder_jobs(
    state: State<'_, AppState>,
    queue_id: String,
    ordered_job_ids: Vec<String>,
) -> Result<(), String> {
    state
        .scheduler
        .db
        .reorder_jobs(&queue_id, &ordered_job_ids)?;
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn remove_pending_jobs(state: State<'_, AppState>, job_ids: Vec<String>) -> Result<(), String> {
    for jid in job_ids {
        if let Some(job) = state.scheduler.db.get_job(&jid)? {
            if !matches!(
                job.status,
                JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
            ) {
                state.scheduler.db.delete_job(&jid)?;
            }
        }
    }
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn start_queue(
    state: State<'_, AppState>,
    queue_id: String,
    consent_confirmed: Option<bool>,
    selected_job_ids: Option<Vec<String>>,
) -> Result<crate::queue_ops::StartQueueResponse, String> {
    crate::queue_ops::start_queue_in_scheduler(
        &state.scheduler,
        &queue_id,
        consent_confirmed,
        selected_job_ids,
    )
}

/// Enqueue only the explicitly checked items from the tab's Video List using the tab's active Queue Setup.
/// Unselected items stay untouched in the Video List (`JobStatus::Listed`).
#[tauri::command]
pub fn enqueue_jobs(
    state: State<'_, AppState>,
    queue_id: String,
    job_ids: Vec<String>,
    start_now: Option<bool>,
    consent_confirmed: Option<bool>,
) -> Result<StartQueueResponse, String> {
    let _ = start_now; // Queue is always an ongoing process; adding items starts processing automatically.
    let _guard = state.scheduler.cleanup_lock.lock();
    let ffprobe_opt = state.scheduler.tool_status.lock().ok().and_then(|t| {
        t.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffprobe_path))
    });
    let (resp, updated_ids) = enqueue_jobs_in_db(
        &state.scheduler.db,
        ffprobe_opt.as_ref(),
        &queue_id,
        &job_ids,
        consent_confirmed,
    )?;
    for id in &updated_ids {
        state.scheduler.previews.mark_sample_stale_if_matching(id);
    }
    if resp.started {
        state.scheduler.wake_scheduler();
        state.scheduler.emit_snapshot_changed();
    }
    Ok(resp)
}

/// Remove items from the Encode Queue back to their tab's Video List (`JobStatus::Listed`),
/// optionally moving unused encoded outputs / canceled partials to Trash (`Some(true)`)
/// or deleting them permanently (`Some(false)`).
#[tauri::command]
pub fn dequeue_jobs(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    delete_outputs: Option<bool>,
) -> Result<usize, String> {
    let _guard = state.scheduler.cleanup_lock.lock();
    let removed = crate::queue_ops::dequeue_jobs_with_cleanup_in_db(
        &state.scheduler.db,
        &job_ids,
        delete_outputs,
    )?;
    state.scheduler.emit_snapshot_changed();
    Ok(removed)
}

/// Resume processing for tabs that are paused with waiting/interrupted items in the Encode Queue.
#[tauri::command]
pub fn start_all_ready_queues(
    state: State<'_, AppState>,
    consent_confirmed: Option<bool>,
) -> Result<StartQueueResponse, String> {
    crate::queue_ops::start_all_ready_queues_in_scheduler(&state.scheduler, consent_confirmed)
}

#[tauri::command]
pub fn pause_after_current(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    let mut q = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    let has_active_in_queue = state
        .scheduler
        .db
        .list_jobs_for_queue(&queue_id)?
        .iter()
        .any(|j| matches!(j.status, JobStatus::Encoding | JobStatus::Verifying));

    if has_active_in_queue {
        if q.pause_after_current {
            q.pause_after_current = false;
            q.waiting_reason = None;
        } else {
            q.pause_after_current = true;
            q.waiting_reason = Some("Pausing after current file".to_string());
        }
    } else {
        q.is_paused = true;
        q.pause_after_current = false;
        q.waiting_reason = Some("Paused by you".to_string());
    }
    state.scheduler.db.upsert_queue(&q)?;
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn cancel_current_file(
    state: State<'_, AppState>,
    job_id: Option<String>,
) -> Result<(), String> {
    if let Some(id) = job_id.as_deref() {
        crate::queue_ops::stop_job_in_scheduler(&state.scheduler, id)
    } else {
        state.scheduler.cancel_active_job(None);
        Ok(())
    }
}

#[tauri::command]
pub fn stop_job(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    crate::queue_ops::stop_job_in_scheduler(&state.scheduler, &job_id)
}

#[tauri::command]
pub fn stop_all_queue_jobs(state: State<'_, AppState>, queue_id: String) -> Result<usize, String> {
    crate::queue_ops::stop_all_queue_jobs_in_scheduler(&state.scheduler, &queue_id)
}

#[tauri::command]
pub fn get_parallel_encode_limit(state: State<'_, AppState>) -> usize {
    state.scheduler.get_parallel_encode_limit()
}

#[tauri::command]
pub fn set_parallel_encode_limit(
    state: State<'_, AppState>,
    limit: usize,
) -> Result<usize, String> {
    state.scheduler.set_parallel_encode_limit(limit)
}

#[tauri::command]
pub fn get_queue_recovery_settings(state: State<'_, AppState>) -> (bool, bool) {
    state.scheduler.get_queue_recovery_settings()
}

#[tauri::command]
pub fn set_queue_recovery_settings(
    state: State<'_, AppState>,
    auto_retry_interrupted: bool,
    auto_resume_queue: bool,
) -> Result<(bool, bool), String> {
    state
        .scheduler
        .set_queue_recovery_settings(auto_retry_interrupted, auto_resume_queue)
}

#[tauri::command]
pub fn retry_jobs(state: State<'_, AppState>, job_ids: Vec<String>) -> Result<usize, String> {
    crate::queue_ops::retry_jobs_in_scheduler(&state.scheduler, &job_ids)
}

#[tauri::command]
pub fn retry_jobs_tolerant(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
) -> Result<usize, String> {
    crate::queue_ops::retry_jobs_tolerant_in_scheduler(&state.scheduler, &job_ids)
}

#[tauri::command]
pub fn retry_job_with_preset(
    state: State<'_, AppState>,
    job_id: String,
    preset_id: String,
    preset_kind: Option<String>,
) -> Result<JobRecord, String> {
    crate::queue_ops::retry_job_with_preset_in_scheduler(
        &state.scheduler,
        &job_id,
        &preset_id,
        preset_kind.as_deref(),
    )
}

#[tauri::command]
pub fn reveal_output(path: String) -> Result<(), String> {
    reveal_in_file_manager(Path::new(&path))
}

#[tauri::command]
pub fn open_output_player(path: String) -> Result<(), String> {
    open_in_default_player(Path::new(&path))
}

#[tauri::command]
pub fn set_volume_reserve(
    state: State<'_, AppState>,
    volume_id: String,
    mount_hint: String,
    reserve_bytes: u64,
) -> Result<(), String> {
    state
        .scheduler
        .db
        .set_volume_reserve(&volume_id, &mount_hint, reserve_bytes)?;
    state.scheduler.recheck_volumes_and_resume();
    Ok(())
}

#[tauri::command]
pub async fn recheck_volumes(state: State<'_, AppState>) -> Result<(), String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || sched.recheck_volumes_and_resume())
        .await
        .map_err(|e| format!("recheck_volumes task failed: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn get_cleanup_candidates(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<Vec<CleanupCandidate>, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || build_cleanup_candidates(&db, &queue_id))
        .await
        .map_err(|e| format!("get_cleanup_candidates task failed: {e}"))?
}

#[tauri::command]
pub async fn replace_original_with_completed_output(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<JobRecord, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = sched.cleanup_lock.lock();
        let job = replace_original_with_completed_output_in_db(&sched.db, &job_id)?;
        sched.emit_snapshot_changed();
        Ok(job)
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
) -> Result<Vec<(String, Result<String, String>)>, String> {
    let sched = state.scheduler.clone();
    let allow_perm = allow_permanent_delete.unwrap_or(false);
    tokio::task::spawn_blocking(move || {
        let _guard = sched.cleanup_lock.lock();
        let ffmpeg_opt = sched.tool_status.lock().ok().and_then(|t| {
            t.capabilities
                .as_ref()
                .map(|c| PathBuf::from(&c.ffmpeg_path))
        });

        let total = job_ids.len();
        let mut results = Vec::with_capacity(total);
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for (idx, jid) in job_ids.into_iter().enumerate() {
            let Some(job) = sched.db.get_job(&jid)? else {
                failed += 1;
                results.push((jid, Err("Job record not found.".to_string())));
                continue;
            };
            let current_file = Path::new(&job.source_path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| job.source_rel_path.clone());
            let _ = app.emit(
                "review_originals_progress",
                serde_json::json!({
                    "total": total,
                    "done": idx,
                    "succeeded": succeeded,
                    "failed": failed,
                    "current_file": current_file,
                }),
            );

            let src_p = Path::new(&job.source_path);
            match crate::cleanup::is_file_protected(
                &sched.db,
                Some(src_p),
                job.source_fingerprint.as_ref(),
            ) {
                Ok(true) => {
                    failed += 1;
                    results.push((
                        jid,
                        Err(
                            "Protected source ★ — original is locked against cleanup across tabs."
                                .to_string(),
                        ),
                    ));
                    continue;
                }
                Ok(false) => {}
                Err(e) => {
                    failed += 1;
                    results.push((
                        jid,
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
                &jid,
                false,
                allow_perm,
            )
            .map(|_| "Deleted original".to_string());
            if res.is_ok() {
                succeeded += 1;
            } else {
                failed += 1;
            }
            results.push((jid, res));
            sched.emit_snapshot_changed();
            let _ = app.emit(
                "review_originals_progress",
                serde_json::json!({
                    "total": total,
                    "done": idx + 1,
                    "succeeded": succeeded,
                    "failed": failed,
                    "current_file": current_file,
                }),
            );
        }
        Ok(results)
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
    let job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| "Job not found".to_string())?;
    let waiting_reason = if state.scheduler.has_active_encode() {
        Some("Waiting for active encode to finish (shares encoder budget)".to_string())
    } else {
        None
    };
    let pending_state = SamplePreviewState {
        job_id: job.id.clone(),
        start_secs: start_secs.unwrap_or(0.0),
        duration_secs: 15.0,
        status: if waiting_reason.is_some() {
            "queued".to_string()
        } else {
            "encoding".to_string()
        },
        progress_pct: 0.0,
        measured_bytes: None,
        elapsed_secs: None,
        projected_bytes: None,
        projected_secs: None,
        stale: false,
        original_sample_path: None,
        encoded_sample_path: None,
        recipe_snapshot: job.recipe.clone(),
        error: None,
        waiting_reason,
    };

    if let Ok(mut st) = state.scheduler.previews.sample_state.lock() {
        *st = Some(pending_state.clone());
    }
    if let Ok(mut ps) = state.scheduler.pending_sample.lock() {
        *ps = Some(PendingSampleRequest { job_id, start_secs });
    }
    state.scheduler.wake_scheduler();
    state.scheduler.emit_snapshot_changed();
    Ok(pending_state)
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
        let jobs = db.list_all_jobs()?;
        let path_matches_job = |j: &JobRecord| -> bool {
            Path::new(&j.source_path) == target
                || Path::new(&j.destination_path) == target
                || j.staged_path.as_deref() == Some(media_path.as_str())
                || j.staged_path.as_deref().map(Path::new) == Some(target)
        };
        let matched_job = jobs.iter().find(|j| match job_id.as_deref() {
            Some(jid) => j.id == jid && path_matches_job(j),
            None => path_matches_job(j),
        });

        let storyboards_dir = previews.preview_dir.join("storyboards");
        let cache_storyboards = crate::cache::get_cache_preferences(&db).storyboards;
        let cache_target = if !full_resolution && cache_storyboards {
            matched_job.map(|job| {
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
                    storyboards_dir.join(format!("{key}.jpg")),
                )
            })
        } else {
            None
        };

        if let Some((ref key, ref jid, ref cp)) = cache_target {
            if cp.is_file() {
                if let Ok(cached) = std::fs::read(cp) {
                    if !cached.is_empty() {
                        crate::cache::register_cache_entry(
                            &db,
                            key,
                            "storyboards",
                            cp,
                            Some("job"),
                            Some(jid),
                            cached.len() as u64,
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
        if !canon.starts_with(&preview_canon) && !jobs.iter().any(path_matches_job) {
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
                if std::fs::write(cp, &decoded).is_ok() {
                    crate::cache::register_cache_entry(
                        &db,
                        key,
                        "storyboards",
                        cp,
                        Some("job"),
                        Some(jid),
                        decoded.len() as u64,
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
pub fn get_live_comparison_bundle(
    state: State<'_, AppState>,
    include_delta: Option<bool>,
    delta_gain: Option<f64>,
) -> Result<LiveComparisonBundle, String> {
    Ok(state
        .scheduler
        .previews
        .get_live_comparison_bundle(include_delta.unwrap_or(false), delta_gain.unwrap_or(4.0)))
}

#[tauri::command]
pub fn get_persistent_live_comparison_bundle(
    state: State<'_, AppState>,
    job_id: String,
    timestamp_secs: Option<f64>,
    delta_gain: Option<f64>,
) -> Result<LiveComparisonBundle, String> {
    let job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| format!("Job not found: {job_id}"))?;
    let (partial, _, current_time) = state
        .scheduler
        .previews
        .active_encode_preview_sources(&job_id);
    let (partial_path, _) =
        partial.ok_or_else(|| "Waiting for the encoder to create its output file".to_string())?;
    let target = timestamp_secs.unwrap_or_else(|| (current_time - 0.25).max(0.0));
    let (original, _, encoded, matched_ts) = state.comparison_decoder.decode_pair_at(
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
}

/// One explicit stopped-frame inspection for installations without libmpv.
/// This is intentionally command-driven rather than polled, so it never launches
/// recurring FFmpeg processes for live playback.
#[tauri::command]
pub fn get_live_comparison_snapshot(
    state: State<'_, AppState>,
    job_id: String,
    timestamp_secs: Option<f64>,
    delta_gain: Option<f64>,
) -> Result<LiveComparisonBundle, String> {
    let job = state.scheduler.db.get_job(&job_id)?.ok_or_else(|| format!("Job not found: {job_id}"))?;
    let (partial, _, current_time) = state.scheduler.previews.active_encode_preview_sources(&job_id);
    let (partial_path, _) = partial.ok_or_else(|| "The active output file is not available yet".to_string())?;
    let ffmpeg = state.scheduler.tool_status.lock().ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)))
        .ok_or_else(|| "ffmpeg is not configured".to_string())?;
    let ts = timestamp_secs.unwrap_or_else(|| (current_time - 0.25).max(0.0));
    let enc_jpeg = state.scheduler.previews.decode_comparison_frame(&ffmpeg, &partial_path, ts, false)?;
    let orig_jpeg = state.scheduler.previews.decode_comparison_frame(&ffmpeg, Path::new(&job.source_path), ts, false)?;
    let (delta_data_url, mae_pct, psnr_db) = if let Some(gain) = delta_gain {
        let (delta, mae, psnr) = crate::preview::compute_frame_delta_jpeg(&orig_jpeg, &enc_jpeg, gain)?;
        (Some(crate::preview::jpeg_data_url(&delta)), Some(mae), Some(psnr))
    } else { (None, None, None) };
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
            limitation: Some("Still frame inspection; live playback requires a native decoder.".to_string()),
        }),
        matched_ts_secs: Some(ts),
        enc_data_url: Some(crate::preview::jpeg_data_url(&enc_jpeg)),
        orig_data_url: Some(crate::preview::jpeg_data_url(&orig_jpeg)),
        delta_data_url,
        mae_pct,
        psnr_db,
    })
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
pub fn seek_live_preview(
    state: State<'_, AppState>,
    job_id: String,
    timestamp_secs: Option<f64>,
    include_delta: Option<bool>,
    delta_gain: Option<f64>,
) -> Result<LiveComparisonBundle, String> {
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
    state.scheduler.previews.seek_live_preview(
        ffmpeg_path,
        job_id,
        timestamp_secs,
        include_delta.unwrap_or(false),
        delta_gain.unwrap_or(4.0),
    )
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
pub fn get_sample_comparison_pair(
    state: State<'_, AppState>,
    source_path: String,
    encoded_path: String,
    orig_ts: f64,
    enc_ts: f64,
    full_resolution: bool,
    include_delta: bool,
    delta_gain: Option<f64>,
) -> Result<FrameComparisonPair, String> {
    let jobs = state.scheduler.db.list_all_jobs()?;
    let preview_canon = state
        .scheduler
        .previews
        .preview_dir
        .canonicalize()
        .unwrap_or_else(|_| state.scheduler.previews.preview_dir.clone());
    let validate_path = |raw: &str| -> Result<PathBuf, String> {
        let target = Path::new(raw);
        let canon = target.canonicalize().map_err(|e| e.to_string())?;
        if canon.starts_with(&preview_canon)
            || jobs.iter().any(|j| {
                Path::new(&j.source_path) == target
                    || Path::new(&j.destination_path) == target
                    || j.staged_path.as_deref() == Some(raw)
                    || j.staged_path.as_deref().map(Path::new) == Some(target)
            })
        {
            Ok(canon)
        } else {
            Err("Path is not an authorized preview or job media path.".to_string())
        }
    };

    let src_canon = validate_path(&source_path)?;
    let enc_canon = validate_path(&encoded_path)?;

    if let Ok(pair) = decode_pair_with_mpv(
        &state.comparison_decoder,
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
        .ok_or_else(|| {
            "ffmpeg is not configured and libmpv could not decode this comparison".to_string()
        })?;

    let orig_bytes = state.scheduler.previews.decode_comparison_frame(
        &ffmpeg_path,
        &src_canon,
        orig_ts,
        full_resolution,
    )?;
    let enc_bytes = state.scheduler.previews.decode_comparison_frame(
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
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct JobComparisonAvailability {
    pub job_id: String,
    pub job_status: String,
    pub is_encoding: bool,
    pub source_path: String,
    pub encoded_path: Option<String>,
    pub original_available: bool,
    pub encoded_available: bool,
    pub can_compare: bool,
    pub duration_secs: f64,
    pub reason: Option<String>,
}

#[tauri::command]
pub fn get_job_comparison_availability(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<JobComparisonAvailability, String> {
    let job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| format!("Job not found: {job_id}"))?;
    let is_encoding = job.status == JobStatus::Encoding;
    let is_mock = job.source_path.starts_with("mock://");
    let source_exists = !is_mock && Path::new(&job.source_path).is_file();
    let encoded_path = job
        .staged_path
        .as_ref()
        .filter(|p| !p.is_empty() && Path::new(p).is_file())
        .cloned()
        .or_else(|| {
            if job.status == JobStatus::Completed
                && !job.destination_path.is_empty()
                && Path::new(&job.destination_path).is_file()
            {
                Some(job.destination_path.clone())
            } else {
                None
            }
        });
    let same_file = !is_encoding
        && source_exists
        && encoded_path.as_ref().is_some_and(|ep| {
            let sp = Path::new(&job.source_path);
            let ep_p = Path::new(ep);
            if sp == ep_p {
                true
            } else {
                match (sp.canonicalize(), ep_p.canonicalize()) {
                    (Ok(a), Ok(b)) => a == b,
                    _ => false,
                }
            }
        });
    let original_available = source_exists && (is_encoding || !same_file);
    let encoded_available = is_encoding || encoded_path.is_some();
    let can_compare = if is_encoding {
        source_exists
    } else {
        original_available && encoded_path.is_some()
    };
    let duration_secs = job
        .probe
        .as_ref()
        .and_then(|p| p.format.duration_secs)
        .unwrap_or(0.0);
    let reason = if is_mock {
        Some("Synthetic mock video has no disk media to compare.".to_string())
    } else if !is_encoding && encoded_path.is_none() {
        Some("Encoded output is not available yet.".to_string())
    } else if !original_available {
        Some("Original video is no longer available on disk (it may have been moved to Trash or replaced).".to_string())
    } else {
        None
    };
    let job_status = serde_json::to_value(&job.status)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.to_string()))
        .unwrap_or_else(|| "unknown".to_string());

    Ok(JobComparisonAvailability {
        job_id: job.id,
        job_status,
        is_encoding,
        source_path: job.source_path,
        encoded_path,
        original_available,
        encoded_available,
        can_compare,
        duration_secs,
        reason,
    })
}

#[tauri::command]
pub fn check_close_status(state: State<'_, AppState>) -> Result<bool, String> {
    crate::queue_ops::check_close_status_in_scheduler(&state.scheduler)
}

#[tauri::command]
pub fn get_suspended_job_count(state: State<'_, AppState>) -> usize {
    crate::queue_ops::suspended_job_count_in_scheduler(&state.scheduler)
}

#[tauri::command]
pub fn suspend_job_encode(state: State<'_, AppState>, job_id: String) -> Result<bool, String> {
    crate::queue_ops::suspend_job_in_scheduler(&state.scheduler, &job_id)
}

#[tauri::command]
pub fn resume_job_encode(state: State<'_, AppState>, job_id: String) -> Result<bool, String> {
    crate::queue_ops::resume_job_in_scheduler(&state.scheduler, &job_id)
}

#[tauri::command]
pub fn stop_and_quit(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<(), String> {
    crate::queue_ops::stop_all_queues_for_quit(&state.scheduler)?;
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
    let mut map: HashMap<String, TabWorkspaceMeta> =
        state.scheduler.db.get_workspace_json("ws_tab_meta")?;
    map.insert(queue_id, meta.clone());
    state.scheduler.db.set_workspace_json("ws_tab_meta", &map)?;
    state.scheduler.emit_snapshot_changed();
    Ok(meta)
}

#[tauri::command]
pub fn set_job_decision(
    state: State<'_, AppState>,
    job_id: String,
    decision: String,
) -> Result<(), String> {
    let _guard = state.scheduler.cleanup_lock.lock();
    let job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| "Resource item not found".to_string())?;
    let mut dec_map: HashMap<String, String> = state
        .scheduler
        .db
        .get_workspace_json_strict("ws_job_decisions")?;
    if decision == "unreviewed" {
        dec_map.remove(&job_id);
    } else {
        dec_map.insert(job_id.clone(), decision.clone());
    }
    state
        .scheduler
        .db
        .set_workspace_json("ws_job_decisions", &dec_map)?;

    crate::cleanup::sync_protection_entry(
        &state.scheduler.db,
        Path::new(&job.source_path),
        decision == "protected",
        Some(&job_id),
    )?;
    let _ = state
        .scheduler
        .db
        .invalidate_reviewed_plans_for_queue(&job.queue_id);
    state.scheduler.emit_snapshot_changed();
    Ok(())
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
    let threshold_pct = match min_similarity_pct {
        Some(pct) => crate::duplicates::set_perceptual_match_threshold(&state.scheduler.db, pct)?,
        None => crate::duplicates::get_perceptual_match_threshold(&state.scheduler.db)
            .unwrap_or(crate::duplicates::DEFAULT_PERCEPTUAL_MATCH_PCT),
    };
    let jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;
    let sched = state.scheduler.clone();
    let (ffmpeg_opt, ffprobe_opt) = sched
        .tool_status
        .lock()
        .ok()
        .and_then(|t| {
            t.capabilities.as_ref().map(|c| {
                (
                    Some(PathBuf::from(&c.ffmpeg_path)),
                    Some(PathBuf::from(&c.ffprobe_path)),
                )
            })
        })
        .unwrap_or((None, None));
    let qid_ev = queue_id.clone();

    let groups = tokio::task::spawn_blocking(move || -> Result<Vec<TabDedupeGroup>, String> {
        let mut by_hash: HashMap<String, Vec<JobRecord>> = HashMap::new();
        let mut cached_perceptual: HashMap<String, Vec<(u64, u64)>> = HashMap::new();
        let total_jobs = jobs.len();
        let hash_span = if include_perceptual { 55.0 } else { 95.0 };

        let _ = app.emit(
            "tab_dedupe_progress",
            serde_json::json!({
                "queue_id": qid_ev,
                "phase": "Exact hashing",
                "done": 0,
                "total": total_jobs,
                "pct": 0.0,
                "current_file": ""
            }),
        );

        let emit_step = (total_jobs / 100).max(1);
        for (idx, j) in jobs.iter().enumerate() {
            let p = Path::new(&j.source_path);
            let fname = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_rel_path);
            if idx == 0 || idx + 1 == total_jobs || (idx + 1) % emit_step == 0 {
                let frac = if total_jobs > 0 {
                    (idx + 1) as f64 / total_jobs as f64
                } else {
                    1.0
                };
                let _ = app.emit(
                    "tab_dedupe_progress",
                    serde_json::json!({
                        "queue_id": qid_ev,
                        "phase": "Exact hashing",
                        "done": idx + 1,
                        "total": total_jobs,
                        "pct": frac * hash_span,
                        "current_file": fname
                    }),
                );
            }
            if j.source_path.starts_with("mock://") {
                if let Some(b3) = j
                    .source_fingerprint
                    .as_ref()
                    .and_then(|fp| fp.full_blake3.clone())
                {
                    by_hash.entry(b3).or_default().push(j.clone());
                }
                continue;
            }
            if !p.is_file() {
                continue;
            }
            let fp_opt = capture_file_identity(p).ok();
            let (size_b, mtime_ns) = fp_opt
                .as_ref()
                .map(|f| (f.size_bytes, f.mtime_ns))
                .unwrap_or((j.input_bytes, 0));

            let use_hash_cache = crate::cache::get_cache_preferences(&sched.db).file_hashes;
            let mut b3_val: Option<String> = None;
            if use_hash_cache {
                if let Ok(Some((b3, sha_opt, perc_opt))) =
                    sched
                        .db
                        .get_cached_file_hash(&j.source_path, size_b, mtime_ns)
                {
                    if !also_sha256 || sha_opt.is_some() {
                        b3_val = Some(b3);
                    }
                    if let Some(pj) = perc_opt {
                        if let Ok(parsed) = serde_json::from_str::<Vec<(u64, u64)>>(&pj) {
                            if !parsed.is_empty() {
                                cached_perceptual.insert(j.id.clone(), parsed);
                            }
                        }
                    }
                }
            }

            let final_b3 = if let Some(b) = b3_val {
                b
            } else if let Ok((b3, sha_opt)) = crate::duplicates::compute_file_hashes(p, also_sha256)
            {
                if use_hash_cache {
                    let _ = sched.db.upsert_cached_file_hash(
                        &j.source_path,
                        size_b,
                        mtime_ns,
                        &b3,
                        sha_opt.as_deref(),
                        None,
                    );
                }
                b3
            } else {
                continue;
            };
            by_hash.entry(final_b3).or_default().push(j.clone());
        }

        let mut out_groups: Vec<TabDedupeGroup> = Vec::new();
        let mut grouped_ids: HashSet<String> = HashSet::new();

        for (hash, mut members) in by_hash {
            if members.len() < 2 {
                continue;
            }
            members.sort_by(|a, b| a.position.cmp(&b.position));
            let items = members
                .iter()
                .enumerate()
                .map(|(i, j)| {
                    grouped_ids.insert(j.id.clone());
                    make_tab_dedupe_item(j, if i == 0 { "keep" } else { "trash" })
                })
                .collect();
            out_groups.push(TabDedupeGroup {
                id: format!("dg-exact-{}", &hash[..hash.len().min(12)]),
                match_type: if also_sha256 {
                    "Exact Match · BLAKE3 + SHA-256 identical (cached)".to_string()
                } else {
                    "Exact Match · Byte-identical (cached)".to_string()
                },
                similarity: 100.0,
                items,
            });
        }

        // Perceptual visual matching (supports both videos via FFmpeg & images directly, plus virtual mock:// clusters)
        if include_perceptual {
            let mut mock_vis_groups: HashMap<String, Vec<JobRecord>> = HashMap::new();
            for j in jobs.iter() {
                if !grouped_ids.contains(&j.id) && j.source_path.starts_with("mock://") {
                    if let Some(hh) = j.source_fingerprint.as_ref().map(|f| f.head_hash.as_str()) {
                        if hh.starts_with("mock-vis-") {
                            mock_vis_groups
                                .entry(hh.to_string())
                                .or_default()
                                .push(j.clone());
                        }
                    }
                }
            }
            for (vis_key, mut cluster) in mock_vis_groups {
                if cluster.len() < 2 {
                    continue;
                }
                cluster.sort_by(|a, b| {
                    let area = |j: &JobRecord| -> u64 {
                        j.probe
                            .as_ref()
                            .and_then(|p| p.streams.iter().find(|s| s.codec_type == "video"))
                            .map(|v| v.width.unwrap_or(0) as u64 * v.height.unwrap_or(0) as u64)
                            .unwrap_or(0)
                    };
                    area(b)
                        .cmp(&area(a))
                        .then_with(|| b.input_bytes.cmp(&a.input_bytes))
                });
                let sim = 91.5
                    + ((vis_key.bytes().fold(0u32, |a, b| a.wrapping_add(b as u32)) % 68) as f64)
                        * 0.1;
                let items = cluster
                    .iter()
                    .map(|j| make_tab_dedupe_item(j, "review"))
                    .collect();
                out_groups.push(TabDedupeGroup {
                    id: format!("dg-vis-{}", &vis_key[9..vis_key.len().min(18)]),
                    match_type: format!("Visual Match · {:.1}% similar", sim),
                    similarity: sim,
                    items,
                });
            }

            let mut video_candidates: Vec<JobRecord> = Vec::new();
            let mut image_candidates: Vec<JobRecord> = Vec::new();
            for j in jobs.iter() {
                if grouped_ids.contains(&j.id)
                    || j.source_path.starts_with("mock://")
                    || !Path::new(&j.source_path).is_file()
                {
                    continue;
                }
                if crate::catalog::classify_media_type(Path::new(&j.source_path)) == "image" {
                    image_candidates.push(j.clone());
                } else {
                    video_candidates.push(j.clone());
                }
            }

            let use_hash_cache = crate::cache::get_cache_preferences(&sched.db).file_hashes;

            // 1. Videos: powered by similario_core (3D-DCT 1000-bit hashes + letterbox cropdetect + sub-clip detection)
            if video_candidates.len() >= 2 {
                if let Some(ref ff) = ffmpeg_opt {
                    let video_paths: Vec<PathBuf> = video_candidates
                        .iter()
                        .map(|j| PathBuf::from(&j.source_path))
                        .collect();
                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    let app_prog = app.clone();
                    let qid_prog = qid_ev.clone();
                    if let Ok(sim_groups) = crate::duplicates::find_similar_videos_with_similario(
                        &sched.db,
                        ff,
                        ffprobe_opt.as_deref(),
                        &video_paths,
                        threshold_pct,
                        use_hash_cache,
                        &cancel_flag,
                        move |done, total, fname| {
                            let frac = if total > 0 {
                                done as f64 / total as f64
                            } else {
                                1.0
                            };
                            let _ = app_prog.emit(
                                "tab_dedupe_progress",
                                serde_json::json!({
                                    "queue_id": qid_prog,
                                    "phase": "Perceptual 3D-DCT (similario)",
                                    "done": done,
                                    "total": total,
                                    "pct": 55.0 + frac * 37.0,
                                    "current_file": fname
                                }),
                            );
                        },
                    ) {
                        for grp in sim_groups {
                            let mut cluster: Vec<JobRecord> = grp
                                .indices
                                .into_iter()
                                .filter_map(|idx| video_candidates.get(idx).cloned())
                                .collect();
                            if cluster.len() < 2 {
                                continue;
                            }
                            cluster.sort_by(|a, b| {
                                let area = |j: &JobRecord| -> u64 {
                                    j.probe
                                        .as_ref()
                                        .and_then(|p| {
                                            p.streams.iter().find(|s| s.codec_type == "video")
                                        })
                                        .map(|v| {
                                            v.width.unwrap_or(0) as u64
                                                * v.height.unwrap_or(0) as u64
                                        })
                                        .unwrap_or(0)
                                };
                                area(b)
                                    .cmp(&area(a))
                                    .then_with(|| b.input_bytes.cmp(&a.input_bytes))
                            });
                            let items = cluster
                                .iter()
                                .map(|j| make_tab_dedupe_item(j, "review"))
                                .collect();
                            out_groups.push(TabDedupeGroup {
                                id: format!("dg-vis-{}", Uuid::new_v4().simple()),
                                match_type: grp.kind_label,
                                similarity: grp.similarity_pct,
                                items,
                            });
                        }
                    }
                }
            }

            // 2. Images: retain 2D-DCT pHash/dHash matching
            if image_candidates.len() >= 2 {
                let img_total = image_candidates.len();
                let img_step = (img_total / 100).max(1);
                let mut sigs: Vec<(JobRecord, Vec<(u64, u64)>)> = Vec::new();
                for (ridx, j) in image_candidates.into_iter().enumerate() {
                    let p = Path::new(&j.source_path);
                    let fname = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&j.source_rel_path);
                    if ridx == 0 || ridx + 1 == img_total || (ridx + 1) % img_step == 0 {
                        let frac = if img_total > 0 {
                            (ridx + 1) as f64 / img_total as f64
                        } else {
                            1.0
                        };
                        let _ = app.emit(
                            "tab_dedupe_progress",
                            serde_json::json!({
                                "queue_id": qid_ev,
                                "phase": "Perceptual images",
                                "done": ridx + 1,
                                "total": img_total,
                                "pct": 92.0 + frac * 5.0,
                                "current_file": fname
                            }),
                        );
                    }
                    if let Some(cached_sig) = cached_perceptual.remove(&j.id) {
                        sigs.push((j, cached_sig));
                        continue;
                    }
                    if let Ok(img) = image::open(p) {
                        let hashes = vec![crate::duplicates::compute_frame_phash_dhash(&img)];
                        if use_hash_cache {
                            if let Ok(fp) = capture_file_identity(p) {
                                if let Ok(pj) = serde_json::to_string(&hashes) {
                                    let existing_b3 = sched
                                        .db
                                        .get_cached_file_hash(
                                            &j.source_path,
                                            fp.size_bytes,
                                            fp.mtime_ns,
                                        )
                                        .ok()
                                        .flatten()
                                        .map(|(b3, _, _)| b3)
                                        .unwrap_or_else(|| fp.head_hash.clone());
                                    let _ = sched.db.upsert_cached_file_hash(
                                        &j.source_path,
                                        fp.size_bytes,
                                        fp.mtime_ns,
                                        &existing_b3,
                                        None,
                                        Some(&pj),
                                    );
                                }
                            }
                        }
                        sigs.push((j, hashes));
                    }
                }
                let mut used = vec![false; sigs.len()];
                for i in 0..sigs.len() {
                    if used[i] {
                        continue;
                    }
                    let mut cluster = vec![sigs[i].0.clone()];
                    let mut best_sim = 0.0f64;
                    for k in (i + 1)..sigs.len() {
                        if used[k] {
                            continue;
                        }
                        let pairs = sigs[i].1.len().min(sigs[k].1.len());
                        if pairs == 0 {
                            continue;
                        }
                        let mut total_dist = 0u32;
                        for idx in 0..pairs {
                            let d_p = (sigs[i].1[idx].0 ^ sigs[k].1[idx].0).count_ones();
                            let d_d = (sigs[i].1[idx].1 ^ sigs[k].1[idx].1).count_ones();
                            total_dist += d_p.min(d_d);
                        }
                        let avg_dist = total_dist as f64 / pairs as f64;
                        let sim = ((64.0 - avg_dist) / 64.0) * 100.0;
                        if sim >= threshold_pct {
                            used[k] = true;
                            cluster.push(sigs[k].0.clone());
                            best_sim = best_sim.max(sim);
                        }
                    }
                    if cluster.len() >= 2 {
                        used[i] = true;
                        cluster.sort_by(|a, b| b.input_bytes.cmp(&a.input_bytes));
                        let items = cluster
                            .iter()
                            .map(|j| make_tab_dedupe_item(j, "review"))
                            .collect();
                        out_groups.push(TabDedupeGroup {
                            id: format!("dg-vis-{}", Uuid::new_v4().simple()),
                            match_type: format!("Visual Match · {:.1}% similar", best_sim),
                            similarity: best_sim,
                            items,
                        });
                    }
                }
            }
        }
        let _ = app.emit(
            "tab_dedupe_progress",
            serde_json::json!({
                "queue_id": qid_ev,
                "phase": "Completed",
                "done": jobs.len(),
                "total": jobs.len(),
                "pct": 100.0,
                "current_file": ""
            }),
        );
        Ok(out_groups)
    })
    .await
    .map_err(|e| e.to_string())??;

    let mut all_map: HashMap<String, Vec<TabDedupeGroup>> = state
        .scheduler
        .db
        .get_workspace_json("ws_tab_dedupe_groups")?;
    all_map.insert(queue_id, groups.clone());
    state
        .scheduler
        .db
        .set_workspace_json("ws_tab_dedupe_groups", &all_map)?;
    state.scheduler.emit_snapshot_changed();
    Ok(groups)
}

fn make_tab_dedupe_item(j: &JobRecord, role: &str) -> TabDedupeItem {
    let vid = j
        .probe
        .as_ref()
        .and_then(|p| p.streams.iter().find(|s| s.codec_type == "video"));
    let res = vid
        .and_then(|v| Some(format!("{}×{}", v.width?, v.height?)))
        .unwrap_or_else(|| "—".to_string());
    let codec = vid
        .map(|v| v.codec_name.to_uppercase())
        .unwrap_or_else(|| "VIDEO".to_string());
    let dur = j
        .probe
        .as_ref()
        .and_then(|p| p.format.duration_secs)
        .unwrap_or(0.0);
    let mbps = j
        .probe
        .as_ref()
        .and_then(|p| p.format.bit_rate)
        .map(|b| b as f64 / 1_000_000.0)
        .unwrap_or_else(|| {
            if dur > 0.0 {
                (j.input_bytes as f64 * 8.0) / (dur * 1_000_000.0)
            } else {
                0.0
            }
        });
    TabDedupeItem {
        job_id: j.id.clone(),
        path: j.source_path.clone(),
        name: Path::new(&j.source_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| j.source_rel_path.clone()),
        rel_path: j.source_rel_path.clone(),
        input_bytes: j.input_bytes,
        resolution: res,
        bitrate_mbps: (mbps * 10.0).round() / 10.0,
        codec,
        duration_secs: dur,
        role: role.to_string(),
        trashed: false,
    }
}

#[tauri::command]
pub async fn preview_tab_trash(
    state: State<'_, AppState>,
    queue_id: Option<String>,
    item_ids: Vec<String>,
    removal_reason: RemovalReason,
) -> Result<TrashPreviewPlan, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = sched.cleanup_lock.lock();
        crate::cleanup::preview_guarded_trash(
            &sched.db,
            queue_id.as_deref(),
            &item_ids,
            removal_reason,
        )
    })
    .await
    .map_err(|e| format!("preview_tab_trash task failed: {e}"))?
}

#[tauri::command]
pub async fn execute_tab_trash_plan(
    state: State<'_, AppState>,
    plan_id: String,
) -> Result<TrashBatchResult, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = sched.cleanup_lock.lock();
        let res = crate::cleanup::execute_guarded_trash_plan(&sched.db, &plan_id)?;
        sched.emit_snapshot_changed();
        Ok(res)
    })
    .await
    .map_err(|e| format!("execute_tab_trash_plan task failed: {e}"))?
}

#[tauri::command]
pub fn run_tab_repair_diagnosis(
    state: State<'_, AppState>,
    queue_id: String,
    job_id: String,
) -> Result<(), String> {
    let job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| "Resource not found".to_string())?;
    let mut repair_map: HashMap<String, TabRepairItemState> = state
        .scheduler
        .db
        .get_workspace_json("ws_tab_repair_items")?;
    let rec = TabRepairItemState {
        job_id: job_id.clone(),
        queue_id: queue_id.clone(),
        status: "diagnosing".to_string(),
        diagnosis: None,
        report: None,
        error: None,
        output_path: None,
        output_bytes: None,
        preview_sheet_filename: None,
        updated_at: Utc::now().timestamp(),
    };
    repair_map.insert(job_id.clone(), rec.clone());
    state
        .scheduler
        .db
        .set_workspace_json("ws_tab_repair_items", &repair_map)?;
    state.scheduler.emit_snapshot_changed();

    let sched = state.scheduler.clone();
    std::thread::spawn(move || {
        let sched_ev = sched.clone();
        let qid_ev = queue_id.clone();
        let jid_ev = job_id.clone();
        let cb: crate::recovery::ProgressCallback = Arc::new(move |p| {
            sched_ev.emit_event(
                "repair_progress",
                serde_json::json!({ "queue_id": qid_ev, "job_id": jid_ev, "progress": p }),
            );
        });
        let res = crate::recovery::diagnose_file(Path::new(&job.source_path), Some(&cb));
        let mut repair_map: HashMap<String, TabRepairItemState> = sched
            .db
            .get_workspace_json("ws_tab_repair_items")
            .unwrap_or_default();
        let cur = repair_map.entry(job_id.clone()).or_insert_with(|| rec);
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
        let _ = sched
            .db
            .set_workspace_json("ws_tab_repair_items", &repair_map);
        sched.emit_snapshot_changed();
    });
    Ok(())
}

#[tauri::command]
pub fn run_tab_repair_execute(
    state: State<'_, AppState>,
    queue_id: String,
    job_ids: Vec<String>,
) -> Result<(), String> {
    let ts = state.scheduler.refresh_tools(false);
    let caps = ts
        .capabilities
        .ok_or_else(|| "FFmpeg and ffprobe are required before running recovery.".to_string())?;
    let ffmpeg = PathBuf::from(&caps.ffmpeg_path);
    let ffprobe = PathBuf::from(&caps.ffprobe_path);

    let meta_map: HashMap<String, TabWorkspaceMeta> =
        state.scheduler.db.get_workspace_json("ws_tab_meta")?;
    let tab_meta = meta_map.get(&queue_id).cloned().unwrap_or_default();

    let mut jobs_to_run = Vec::new();
    let mut repair_map: HashMap<String, TabRepairItemState> = state
        .scheduler
        .db
        .get_workspace_json("ws_tab_repair_items")?;
    for jid in job_ids {
        let Some(job) = state.scheduler.db.get_job(&jid)? else {
            continue;
        };
        let state_rec = repair_map
            .entry(jid.clone())
            .or_insert_with(|| TabRepairItemState {
                job_id: jid.clone(),
                queue_id: queue_id.clone(),
                status: "recovering".to_string(),
                diagnosis: None,
                report: None,
                error: None,
                output_path: None,
                output_bytes: None,
                preview_sheet_filename: None,
                updated_at: Utc::now().timestamp(),
            });
        state_rec.status = "recovering".to_string();
        state_rec.error = None;
        state_rec.updated_at = Utc::now().timestamp();
        jobs_to_run.push(job);
    }
    state
        .scheduler
        .db
        .set_workspace_json("ws_tab_repair_items", &repair_map)?;
    state.scheduler.emit_snapshot_changed();

    let sched = state.scheduler.clone();
    std::thread::spawn(move || {
        for job in jobs_to_run {
            let in_p = PathBuf::from(&job.source_path);
            let out_p = crate::recovery::reserve_collision_safe_recovery_output(&in_p, None);

            let opts = crate::recovery::RecoveryOptions {
                input_path: in_p,
                reference_paths: tab_meta.repair_refs.iter().map(PathBuf::from).collect(),
                output_path: out_p,
                video_only: tab_meta.repair_video_only,
                deep_scan: tab_meta.repair_deep_scan,
                timeout_secs: tab_meta.repair_timeout_secs.max(30),
                generate_contact_sheet: true,
            };

            let sched_ev = sched.clone();
            let qid_ev = queue_id.clone();
            let jid_ev = job.id.clone();
            let cb: crate::recovery::ProgressCallback = Arc::new(move |p| {
                sched_ev.emit_event(
                    "repair_progress",
                    serde_json::json!({ "queue_id": qid_ev, "job_id": jid_ev, "progress": p }),
                );
            });

            let res = crate::recovery::recover_file(&opts, &ffmpeg, &ffprobe, Some(&cb));
            let mut rmap: HashMap<String, TabRepairItemState> = sched
                .db
                .get_workspace_json("ws_tab_repair_items")
                .unwrap_or_default();
            if let Some(cur) = rmap.get_mut(&job.id) {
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
                            let _ = std::fs::create_dir_all(&sched.previews.preview_dir);
                            let dst = sched.previews.preview_dir.join(&preview_fname);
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
                let _ = sched.db.set_workspace_json("ws_tab_repair_items", &rmap);
                sched.emit_snapshot_changed();
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub fn export_tab_repair_report(
    state: State<'_, AppState>,
    job_id: String,
    dest_path: String,
    format: String,
) -> Result<(), String> {
    let rmap: HashMap<String, TabRepairItemState> = state
        .scheduler
        .db
        .get_workspace_json("ws_tab_repair_items")?;
    let rec = rmap
        .get(&job_id)
        .ok_or_else(|| "No repair record found for this item.".to_string())?;
    let report = rec
        .report
        .as_ref()
        .ok_or_else(|| "Run repair before exporting a recovery report.".to_string())?;
    crate::recovery::validate_report_destination(
        Path::new(&report.input_path),
        Path::new(&dest_path),
    )?;
    let content = if format == "json" {
        serde_json::to_string_pretty(report).map_err(|e| e.to_string())?
    } else {
        crate::recovery::format_recovery_human(report)
    };
    std::fs::write(&dest_path, content).map_err(|e| format!("Failed writing report: {e}"))?;
    Ok(())
}

// ============================================================================
// Organize Tab Sub-Capabilities (Hash Cache, Preview, Watermark OCR, Faces, Move by Tag)
// ============================================================================

#[tauri::command]
pub fn clear_hash_cache(state: State<'_, AppState>) -> Result<usize, String> {
    let deleted = state.scheduler.db.clear_hash_cache()?;
    state.scheduler.emit_snapshot_changed();
    Ok(deleted)
}

#[tauri::command]
pub fn read_local_media_preview(
    state: State<'_, AppState>,
    media_path: String,
) -> Result<Response, String> {
    let target = Path::new(&media_path);
    let canon = target.canonicalize().map_err(|e| e.to_string())?;
    let thumb_root = crate::analysis::analysis_cache_dir(&state.scheduler.db)
        .canonicalize()
        .ok();
    let face_crops_root = state
        .scheduler
        .db
        .app_data_dir
        .join("library")
        .join("face_crops")
        .canonicalize()
        .ok();
    let in_thumb = thumb_root.map(|r| canon.starts_with(r)).unwrap_or(false);
    let in_faces = face_crops_root
        .map(|r| canon.starts_with(r))
        .unwrap_or(false);
    let allowed = in_thumb
        || in_faces
        || state.scheduler.db.list_all_jobs()?.iter().any(|j| {
            Path::new(&j.source_path) == target || Path::new(&j.destination_path) == target
        });
    if !allowed {
        return Err("Unauthorized media preview path.".to_string());
    }
    let bytes = std::fs::read(&canon).map_err(|e| format!("Failed reading image preview: {e}"))?;
    Ok(Response::new(bytes))
}

#[tauri::command]
pub fn tab_get_organize_overview(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<TabOrganizeOverview, String> {
    crate::organize::tab_get_organize_overview_in_db(&state.scheduler.db, &queue_id)
}

#[tauri::command]
pub async fn tab_extract_watermarks(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    queue_id: String,
) -> Result<usize, String> {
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

#[tauri::command]
pub async fn tab_suggest_tags(
    state: State<'_, AppState>,
    queue_id: String,
    auto_index_visual: Option<bool>,
) -> Result<Vec<crate::intelligence::TagSuggestionRecord>, String> {
    let jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;
    let (ff_opt, fp_opt) = {
        let ts = state
            .scheduler
            .tool_status
            .lock()
            .map_err(|e| e.to_string())?;
        ts.capabilities
            .as_ref()
            .map(|c| {
                (
                    Some(PathBuf::from(&c.ffmpeg_path)),
                    Some(PathBuf::from(&c.ffprobe_path)),
                )
            })
            .unwrap_or((None, None))
    };
    let db = state.scheduler.db.clone();
    let auto_idx = auto_index_visual.unwrap_or(true);
    tokio::task::spawn_blocking(
        move || -> Result<Vec<crate::intelligence::TagSuggestionRecord>, String> {
            let mut fkeys = Vec::new();
            for j in jobs.into_iter().take(120) {
                let p = Path::new(&j.source_path);
                if !p.exists() {
                    continue;
                }
                if let Ok((fk, _)) =
                    crate::catalog::ensure_path_in_catalog(&db, p, fp_opt.as_deref())
                {
                    fkeys.push(fk);
                }
            }
            if fkeys.is_empty() {
                return Ok(Vec::new());
            }
            crate::intelligence::suggest_tags_from_user_history(
                &db,
                ff_opt.as_deref(),
                &fkeys,
                auto_idx,
                5,
            )
        },
    )
    .await
    .map_err(|e| format!("tab_suggest_tags task failed: {e}"))?
}

#[tauri::command]
pub fn tab_tag_resources(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    tag_names: Vec<String>,
) -> Result<usize, String> {
    let fp_opt = state.scheduler.tool_status.lock().ok().and_then(|t| {
        t.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffprobe_path))
    });
    let mut asset_ids = Vec::new();
    for jid in job_ids {
        if let Some(job) = state.scheduler.db.get_job(&jid)? {
            let p = Path::new(&job.source_path);
            if p.exists() {
                if let Ok((_, aid)) = crate::catalog::ensure_path_in_catalog(
                    &state.scheduler.db,
                    p,
                    fp_opt.as_deref(),
                ) {
                    asset_ids.push(aid);
                }
            }
        }
    }
    let clean_tags: Vec<String> = tag_names
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if asset_ids.is_empty() || clean_tags.is_empty() {
        return Ok(0);
    }
    let n = crate::organize::assign_tags_bulk(
        &state.scheduler.db,
        &asset_ids,
        &clean_tags,
        "manual",
        1.0,
    )?;
    state.scheduler.emit_snapshot_changed();
    Ok(n)
}

#[tauri::command]
pub fn tab_untag_resource(
    state: State<'_, AppState>,
    job_id: String,
    tag_name: String,
) -> Result<(), String> {
    crate::organize::tab_untag_resource_in_db(&state.scheduler.db, &job_id, &tag_name)?;
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub async fn tab_run_face_grouping(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<usize, String> {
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
    // Enable local face grouping explicitly when user launches it inside Organize -> People
    let _ = crate::intelligence::set_face_grouping_enabled(&db, true);

    let obs_count = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let mut fkeys = Vec::new();
        for j in jobs {
            let p = Path::new(&j.source_path);
            if p.exists() {
                if let Ok((fk, _)) =
                    crate::catalog::ensure_path_in_catalog(&db, p, fp_opt.as_deref())
                {
                    fkeys.push(fk);
                }
            }
        }
        if fkeys.is_empty() {
            return Ok(0);
        }
        crate::intelligence::run_face_grouping_for_files(&db, &ff, &fkeys)
    })
    .await
    .map_err(|e| e.to_string())??;
    state.scheduler.emit_snapshot_changed();
    Ok(obs_count)
}

#[tauri::command]
pub fn tab_label_face_and_tag(
    state: State<'_, AppState>,
    queue_id: String,
    group_id: String,
    label: String,
) -> Result<usize, String> {
    let clean = label.trim().to_string();
    if clean.is_empty() {
        return Err("Person name cannot be empty.".to_string());
    }
    crate::intelligence::label_face_group(&state.scheduler.db, &group_id, &clean)?;
    let obs = crate::intelligence::list_face_observations(&state.scheduler.db, &group_id)?;
    let obs_paths: HashSet<String> = obs.iter().map(|o| o.path.clone()).collect();
    let jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;
    let matched_job_ids: Vec<String> = jobs
        .into_iter()
        .filter(|j| {
            obs_paths.contains(&j.source_path)
                || obs_paths.contains(&crate::catalog::normalize_display_path(Path::new(
                    &j.source_path,
                )))
        })
        .map(|j| j.id)
        .collect();
    let tag = if clean.contains(':') {
        clean
    } else {
        format!("person:{clean}")
    };
    let tagged = tab_tag_resources(state, matched_job_ids, vec![tag])?;
    Ok(tagged)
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
    if dry_run {
        let overview = tab_get_organize_overview(state.clone(), queue_id.clone())?;
        let db = state.scheduler.db.clone();
        return tokio::task::spawn_blocking(move || {
            crate::organize::preview_tab_move_by_tag(
                &db,
                &queue_id,
                &tag_name,
                &dest_dir,
                copy_only,
                preserve_subfolders.unwrap_or(false),
                collision_policy.as_deref().unwrap_or("keep_existing"),
                &overview.job_tags,
            )
        })
        .await
        .map_err(|e| format!("tab_move_by_tag preview task failed: {e}"))?;
    }

    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = sched.cleanup_lock.lock();
        let pid = plan_id.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            "A reviewed preview plan is required before moving or copying files.".to_string()
        })?;
        let res = crate::organize::execute_tab_move_by_tag_plan(&sched.db, &pid)?;
        if res.moved_count > 0 || res.retained_count > 0 {
            sched.emit_snapshot_changed();
        }
        Ok(res)
    })
    .await
    .map_err(|e| format!("tab_move_by_tag execute task failed: {e}"))?
}

#[tauri::command]
pub async fn check_for_updates() -> Result<crate::updater::UpdateCheckResult, String> {
    let current = env!("CARGO_PKG_VERSION");
    tokio::task::spawn_blocking(move || {
        crate::updater::check_latest_release_for_product(
            current,
            crate::updater::UpdateTargetProduct::Tauri,
        )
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

    if self_install {
        let has_active = state.scheduler.has_active_encode();
        let any_running = state
            .scheduler
            .db
            .list_queues()?
            .iter()
            .filter(|q| q.is_running && !q.is_paused)
            .any(|q| {
                state
                    .scheduler
                    .db
                    .list_jobs_for_queue(&q.id)
                    .map(|jobs| {
                        jobs.iter().any(|j| {
                            matches!(
                                j.status,
                                crate::models::JobStatus::Queued
                                    | crate::models::JobStatus::Probing
                                    | crate::models::JobStatus::Ready
                                    | crate::models::JobStatus::Encoding
                                    | crate::models::JobStatus::Verifying
                                    | crate::models::JobStatus::Publishing
                            )
                        })
                    })
                    .unwrap_or(false)
            });
        if (has_active || any_running) && force_quit_active != Some(true) {
            return Err(
                "An encode or active queue is currently running. Pause or finish it before installing the update."
                    .to_string(),
            );
        }
        if force_quit_active == Some(true) {
            state.scheduler.cancel_active_job(None);
            for mut q in state.scheduler.db.list_queues()? {
                if q.is_running {
                    q.is_running = false;
                    q.is_paused = true;
                    q.waiting_reason = Some("Paused for update".to_string());
                    let _ = state.scheduler.db.upsert_queue(&q);
                }
            }
        }
    }

    let app_data_dir = state.scheduler.db.app_data_dir.clone();
    let app_emit = app.clone();
    let res = tokio::task::spawn_blocking(move || {
        if self_install {
            crate::updater::prepare_and_launch_self_update(
                &app_data_dir,
                &asset_url,
                &asset_name,
                |prog| {
                    let _ = app_emit.emit("update_download_progress", prog);
                },
            )
        } else {
            crate::updater::download_release_asset(
                &app_data_dir,
                &asset_url,
                &asset_name,
                launch,
                |prog| {
                    let _ = app_emit.emit("update_download_progress", prog);
                },
            )
        }
    })
    .await
    .map_err(|e| format!("Update download task failed: {e}"))??;

    if !res.downloaded_path.trim().is_empty() {
        let _ = state
            .scheduler
            .db
            .set_setting("pending_update_installer_path", &res.downloaded_path);
    }

    if res.requires_restart {
        let app_exit = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            app_exit.exit(0);
        });
    }

    Ok(res)
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    crate::updater::open_github_url(&url)
}

#[tauri::command]
pub async fn check_queue_preflight(
    state: State<'_, AppState>,
    queue_id: String,
    output_config_override: Option<OutputConfig>,
    destination_root_override: Option<String>,
) -> Result<QueuePreflightReport, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        crate::queue_ops::check_queue_preflight_in_db(
            &db,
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
) -> Result<StagedOutputInfo, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || crate::queue_ops::build_staged_output_info(&db, &job_id))
        .await
        .map_err(|e| format!("get_staged_output_info task failed: {e}"))?
}

#[tauri::command]
pub async fn reveal_staged_file(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let info = crate::queue_ops::build_staged_output_info(&db, &job_id)?;
        let Some(sp) = info.staged_path else {
            return Err("No staged output file recorded for this job.".to_string());
        };
        let p = Path::new(&sp);
        if p.exists() {
            reveal_in_file_manager(p)
        } else if let Some(parent) = p.parent().filter(|d| d.exists()) {
            reveal_folder(parent.to_string_lossy().to_string())
        } else {
            Err(format!("Staged file no longer exists at {sp}"))
        }
    })
    .await
    .map_err(|e| format!("reveal_staged_file task failed: {e}"))?
}

#[tauri::command]
pub fn reveal_folder(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    let target = if p.is_dir() {
        p.to_path_buf()
    } else if let Some(parent) = p.parent().filter(|d| d.exists()) {
        parent.to_path_buf()
    } else {
        return Err(format!("Folder does not exist: {path}"));
    };
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("Failed opening Finder: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("Failed opening Explorer: {e}"))?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Unsupported platform".to_string())
}

#[tauri::command]
pub async fn resolve_staged_publish(
    state: State<'_, AppState>,
    job_id: String,
    action: String,
    target_path: Option<String>,
    keep_original_backup: Option<bool>,
) -> Result<JobRecord, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = sched.cleanup_lock.lock();
        let job = crate::queue_ops::execute_single_job_resolution(
            &sched,
            &job_id,
            &action,
            target_path.as_deref(),
            keep_original_backup.unwrap_or(false),
        )?;
        sched.emit_snapshot_changed();
        Ok(job)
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
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = sched.cleanup_lock.lock();
        let keep_backup = keep_original_backup.unwrap_or(false);
        let custom_tmpl = path_template
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let custom_regex_find = regex_find
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let custom_cfg = OutputConfig {
            mode: if action == "fault_tolerant_replace" {
                OutputMode::ReplaceOriginal
            } else {
                OutputMode::TemplateFolder
            },
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            path_template: custom_tmpl.clone(),
            regex_find: custom_regex_find.clone(),
            regex_replace: regex_replace.clone(),
            ..OutputConfig::default()
        };
        if custom_regex_find.is_some() {
            apply_output_regex_to_stem("check", &custom_cfg)?;
        }

        let mut reserved: HashSet<String> = sched
            .db
            .list_all_jobs()?
            .into_iter()
            .map(|j| j.destination_path.to_ascii_lowercase())
            .collect();

        let total = job_ids.len();
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut results = Vec::with_capacity(total);

        for (idx, jid) in job_ids.iter().enumerate() {
            let job_opt = sched.db.get_job(jid)?;
            let current_file = job_opt
                .as_ref()
                .map(|j| {
                    Path::new(&j.source_path)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| j.source_rel_path.clone())
                })
                .unwrap_or_else(|| jid.clone());

            let _ = app.emit(
                "batch_resolve_progress",
                serde_json::json!({
                    "total": total,
                    "done": idx,
                    "succeeded": succeeded,
                    "failed": failed,
                    "current_file": current_file,
                    "phase": if action == "fault_tolerant_replace" {
                        "Replacing & verifying"
                    } else if action == "discard_staged" {
                        "Discarding staged file"
                    } else {
                        "Publishing & verifying"
                    },
                }),
            );

            let computed_target: Option<String> = match job_opt {
                Some(job) => {
                    reserved.remove(&job.destination_path.to_ascii_lowercase());
                    if custom_tmpl.is_some() || custom_regex_find.is_some() || target_dir.is_some()
                    {
                        let src_p = Path::new(&job.source_path);
                        let dest_root = target_dir
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(PathBuf::from)
                            .unwrap_or_else(|| {
                                src_p
                                    .parent()
                                    .unwrap_or_else(|| Path::new("."))
                                    .to_path_buf()
                            });
                        let rel_p = if target_dir.is_some() && custom_tmpl.is_none() {
                            src_p
                                .file_name()
                                .map(PathBuf::from)
                                .unwrap_or_else(|| PathBuf::from(&job.source_rel_path))
                        } else {
                            PathBuf::from(&job.source_rel_path)
                        };
                        match resolve_destination_path_with_config(
                            src_p,
                            &rel_p,
                            &dest_root,
                            &job.recipe,
                            &custom_cfg,
                            &mut reserved,
                        ) {
                            Ok(p) => Some(p.to_string_lossy().to_string()),
                            Err(e) => {
                                failed += 1;
                                results.push(BatchResolveItemResult {
                                    job_id: jid.clone(),
                                    ok: false,
                                    destination_path: None,
                                    error: Some(e),
                                });
                                let _ = app.emit(
                                    "batch_resolve_progress",
                                    serde_json::json!({
                                        "total": total,
                                        "done": idx + 1,
                                        "succeeded": succeeded,
                                        "failed": failed,
                                        "current_file": current_file,
                                        "phase": "Failed",
                                    }),
                                );
                                continue;
                            }
                        }
                    } else {
                        None
                    }
                }
                None => {
                    failed += 1;
                    results.push(BatchResolveItemResult {
                        job_id: jid.clone(),
                        ok: false,
                        destination_path: None,
                        error: Some("Job not found".to_string()),
                    });
                    let _ = app.emit(
                        "batch_resolve_progress",
                        serde_json::json!({
                            "total": total,
                            "done": idx + 1,
                            "succeeded": succeeded,
                            "failed": failed,
                            "current_file": current_file,
                            "phase": "Failed",
                        }),
                    );
                    continue;
                }
            };

            match crate::queue_ops::execute_single_job_resolution(
                &sched,
                jid,
                &action,
                computed_target.as_deref(),
                keep_backup,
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
            sched.emit_snapshot_changed();
            let _ = app.emit(
                "batch_resolve_progress",
                serde_json::json!({
                    "total": total,
                    "done": idx + 1,
                    "succeeded": succeeded,
                    "failed": failed,
                    "current_file": current_file,
                    "phase": "Completed item",
                }),
            );
        }

        Ok(BatchResolveResult {
            total,
            succeeded,
            failed,
            results,
        })
    })
    .await
    .map_err(|e| format!("batch_resolve_staged_publish task failed: {e}"))?
}

#[tauri::command]
pub async fn revert_jobs_to_original(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_ids: Vec<String>,
) -> Result<Vec<(String, Result<String, String>)>, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = sched.cleanup_lock.lock();
        let total = job_ids.len();
        let mut results = Vec::with_capacity(total);
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for (idx, jid) in job_ids.into_iter().enumerate() {
            let Some(job) = sched.db.get_job(&jid)? else {
                failed += 1;
                results.push((jid, Err("Job record not found.".to_string())));
                continue;
            };
            let current_file = Path::new(&job.source_path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| job.source_rel_path.clone());
            let _ = app.emit(
                "review_originals_progress",
                serde_json::json!({
                    "total": total,
                    "done": idx,
                    "succeeded": succeeded,
                    "failed": failed,
                    "current_file": current_file,
                }),
            );

            let res = crate::queue_ops::revert_single_job_in_db(&sched.db, &jid);

            if res.is_ok() {
                succeeded += 1;
            } else {
                failed += 1;
            }
            results.push((jid, res));
            sched.emit_snapshot_changed();
            let _ = app.emit(
                "review_originals_progress",
                serde_json::json!({
                    "total": total,
                    "done": idx + 1,
                    "succeeded": succeeded,
                    "failed": failed,
                    "current_file": current_file,
                }),
            );
        }
        Ok(results)
    })
    .await
    .map_err(|e| format!("revert_jobs_to_original task failed: {e}"))?
}

#[tauri::command]
pub async fn delete_job_outputs(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    move_to_trash: bool,
) -> Result<Vec<(String, Result<String, String>)>, String> {
    let sched = state.scheduler.clone();
    tokio::task::spawn_blocking(move || {
        crate::queue_ops::delete_job_outputs_in_scheduler(&sched, &job_ids, move_to_trash)
    })
    .await
    .map_err(|e| format!("delete_job_outputs task failed: {e}"))?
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
    let db = state.scheduler.db.clone();
    let sort_col = sort_by.unwrap_or_else(|| "position".to_string());
    let desc = sort_desc.unwrap_or(false);
    let off = offset.unwrap_or(0);
    let lim = limit.unwrap_or(100).clamp(1, 1000);
    tokio::task::spawn_blocking(move || {
        let (items, total_count, total_bytes) =
            db.list_jobs_for_queue_page(&queue_id, &sort_col, desc, search.as_deref(), off, lim)?;
        Ok(TabJobsPage {
            queue_id,
            total_count,
            total_bytes,
            offset: off,
            limit: lim,
            items,
        })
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
    let db = state.scheduler.db.clone();
    let sort_col = sort_by.unwrap_or_else(|| "position".to_string());
    let desc = sort_desc.unwrap_or(false);
    let off = offset.unwrap_or(0);
    let lim = limit.unwrap_or(1000).clamp(1, 5000);
    tokio::task::spawn_blocking(move || {
        let (items, total_count, total_bytes) = db.list_job_rows_for_queue_page(
            &queue_id,
            &sort_col,
            desc,
            search.as_deref(),
            off,
            lim,
        )?;
        Ok(TabJobRowsPage {
            queue_id,
            total_count,
            total_bytes,
            offset: off,
            limit: lim,
            items,
        })
    })
    .await
    .map_err(|e| format!("get_tab_job_rows_page task failed: {e}"))?
}

#[tauri::command]
pub async fn get_job_detail(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<Option<JobRecord>, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || db.get_job(&job_id))
        .await
        .map_err(|e| format!("get_job_detail task failed: {e}"))?
}

fn system_time_to_nanos(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, serde::Serialize)]
struct RescanProgressPayload {
    queue_id: String,
    root_path: Option<String>,
    dirs_checked: usize,
    percent: u8,
    current_dir: String,
    active: bool,
}

#[tauri::command]
pub async fn rescan_tab_folders(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    root_path: Option<String>,
) -> Result<RescanDeltaReport, String> {
    let db = state.scheduler.db.clone();
    let qid_clone = queue_id.clone();
    let app_for_emit = app.clone();
    let root_for_emit = root_path.clone();
    let report = tokio::task::spawn_blocking(move || -> Result<RescanDeltaReport, String> {
        let t0 = std::time::Instant::now();
        let queue = db
            .get_queue(&qid_clone)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let existing_jobs = db.list_jobs_for_queue(&qid_clone)?;
        let prev_dir_mtimes = db.get_tab_dir_mtimes(&qid_clone)?;

        let scoped_root = root_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("mock://"));

        let mut dedup_roots: Vec<PathBuf> = Vec::new();
        if let Some(rp) = scoped_root {
            let p = PathBuf::from(rp);
            if p.is_dir() {
                dedup_roots.push(p);
            } else if let Some(parent) = p.parent() {
                if parent.is_dir() {
                    dedup_roots.push(parent.to_path_buf());
                }
            }
        } else {
            // Collect unique real filesystem roots attached to this tab.
            let mut root_set: HashSet<PathBuf> = HashSet::new();
            for j in &existing_jobs {
                if let Some(ref sr) = j.source_root {
                    if sr.starts_with("mock://") || sr.trim().is_empty() {
                        continue;
                    }
                    let p = PathBuf::from(sr);
                    if p.is_dir() {
                        root_set.insert(p);
                        continue;
                    }
                }
                if !j.source_path.starts_with("mock://") {
                    if let Some(parent) = Path::new(&j.source_path).parent() {
                        if parent.is_dir() {
                            root_set.insert(parent.to_path_buf());
                        }
                    }
                }
            }

            // Collapse nested roots so we don't walk the same subtree twice.
            let mut roots: Vec<PathBuf> = root_set.into_iter().collect();
            roots.sort_by_key(|p| p.components().count());
            for r in roots {
                if !dedup_roots.iter().any(|anc| r.starts_with(anc)) {
                    dedup_roots.push(r);
                }
            }
        }

        if dedup_roots.is_empty() {
            return Ok(RescanDeltaReport {
                queue_id: qid_clone,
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

        let mut existing_by_path: HashMap<String, JobRecord> =
            HashMap::with_capacity(existing_jobs.len());
        let mut existing_by_dir: HashMap<String, Vec<String>> = HashMap::new();
        let mut reserved_dests: HashSet<String> = HashSet::new();
        for j in existing_jobs {
            reserved_dests.insert(j.destination_path.to_ascii_lowercase());
            if let Some(parent) = Path::new(&j.source_path).parent() {
                existing_by_dir
                    .entry(parent.to_string_lossy().to_string())
                    .or_default()
                    .push(j.source_path.clone());
            }
            existing_by_path.insert(j.source_path.clone(), j);
        }

        let dest_root = queue
            .destination_root
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| dedup_roots[0].clone());
        let recipe = queue.recipe.clone();
        let mut next_pos = db.next_job_position(&qid_clone)?;
        let batch_id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();

        let mut next_dir_mtimes: HashMap<String, i64> = HashMap::new();
        if scoped_root.is_some() {
            for (dir_str, mtime) in &prev_dir_mtimes {
                let dir_path = Path::new(dir_str);
                if !dedup_roots.iter().any(|r| dir_path.starts_with(r)) {
                    next_dir_mtimes.insert(dir_str.clone(), *mtime);
                }
            }
        }
        let mut visited_dirs: HashSet<String> = HashSet::new();
        let mut to_upsert: Vec<JobRecord> = Vec::new();
        let mut to_remove_ids: Vec<String> = Vec::new();
        let mut dirs_checked = 0usize;
        let mut dirs_skipped_unchanged = 0usize;
        let mut added_count = 0usize;
        let mut updated_count = 0usize;
        let mut removed_count = 0usize;
        let mut unchanged_count = 0usize;
        let total_roots = dedup_roots.len();
        let mut last_emit = std::time::Instant::now();
        let _ = app_for_emit.emit(
            "rescan_progress",
            RescanProgressPayload {
                queue_id: qid_clone.clone(),
                root_path: root_for_emit.clone(),
                dirs_checked: 0,
                percent: 5,
                current_dir: dedup_roots[0].to_string_lossy().to_string(),
                active: true,
            },
        );

        for (root_idx, root) in dedup_roots.iter().enumerate() {
            let root_str = root.to_string_lossy().to_string();
            let mut stack: Vec<PathBuf> = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                let dir_str = dir.to_string_lossy().to_string();
                if !visited_dirs.insert(dir_str.clone()) {
                    continue;
                }
                let dir_meta = match std::fs::metadata(&dir) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                let dir_mtime_ns = dir_meta.modified().map(system_time_to_nanos).unwrap_or(0);
                next_dir_mtimes.insert(dir_str.clone(), dir_mtime_ns);
                dirs_checked += 1;

                if last_emit.elapsed().as_millis() >= 100 {
                    last_emit = std::time::Instant::now();
                    let remaining = stack.len() + total_roots.saturating_sub(root_idx + 1);
                    let est_total = (dirs_checked + remaining).max(1);
                    let pct = ((dirs_checked * 90) / est_total + 5).clamp(5, 95) as u8;
                    let _ = app_for_emit.emit(
                        "rescan_progress",
                        RescanProgressPayload {
                            queue_id: qid_clone.clone(),
                            root_path: root_for_emit.clone(),
                            dirs_checked,
                            percent: pct,
                            current_dir: dir_str.clone(),
                            active: true,
                        },
                    );
                }

                let dir_unchanged = prev_dir_mtimes.get(&dir_str).copied() == Some(dir_mtime_ns);
                let entries = match std::fs::read_dir(&dir) {
                    Ok(rd) => rd,
                    Err(_) => continue,
                };

                if dir_unchanged {
                    dirs_skipped_unchanged += 1;
                    unchanged_count += existing_by_dir.get(&dir_str).map(|v| v.len()).unwrap_or(0);
                    for entry in entries.flatten() {
                        let ft = match entry.file_type() {
                            Ok(ft) => ft,
                            Err(_) => continue,
                        };
                        if ft.is_dir() && !ft.is_symlink() {
                            let name = entry.file_name().to_string_lossy().to_string();
                            if !name.starts_with('.')
                                && name != "node_modules"
                                && name != "$RECYCLE.BIN"
                            {
                                stack.push(entry.path());
                            }
                        }
                    }
                    continue;
                }

                let mut seen_in_dir: HashSet<String> = HashSet::new();
                for entry in entries.flatten() {
                    let ft = match entry.file_type() {
                        Ok(ft) => ft,
                        Err(_) => continue,
                    };
                    let path = entry.path();
                    if ft.is_dir() && !ft.is_symlink() {
                        let name = entry.file_name().to_string_lossy().to_string();
                        if !name.starts_with('.')
                            && name != "node_modules"
                            && name != "$RECYCLE.BIN"
                        {
                            stack.push(path);
                        }
                        continue;
                    }
                    if !ft.is_file() || !crate::planner::is_video_hint_ext(&path) {
                        continue;
                    }
                    let path_str = path.to_string_lossy().to_string();
                    seen_in_dir.insert(path_str.clone());
                    let meta = match entry.metadata() {
                        Ok(m) => m,
                        Err(_) => continue,
                    };
                    let file_size = meta.len();
                    let file_mtime_ns = meta.modified().map(system_time_to_nanos).unwrap_or(0);

                    if let Some(existing) = existing_by_path.get(&path_str) {
                        let prev_mtime = existing
                            .source_fingerprint
                            .as_ref()
                            .map(|fp| fp.mtime_ns)
                            .unwrap_or(0);
                        if existing.input_bytes == file_size
                            && (prev_mtime == 0 || prev_mtime == file_mtime_ns)
                        {
                            unchanged_count += 1;
                        } else {
                            let mut updated = existing.clone();
                            updated.input_bytes = file_size;
                            updated.source_fingerprint = capture_file_identity(&path).ok();
                            updated.probe = None;
                            updated.plan = None;
                            updated.status_reason = Some("Computing media stats…".to_string());
                            updated.updated_at = now;
                            to_upsert.push(updated);
                            updated_count += 1;
                        }
                    } else {
                        let rel = path
                            .strip_prefix(root)
                            .unwrap_or(&path)
                            .to_string_lossy()
                            .to_string();
                        let final_dest = resolve_destination_path_with_config(
                            &path,
                            Path::new(&rel),
                            &dest_root,
                            &recipe,
                            &queue.output_config,
                            &mut reserved_dests,
                        )
                        .unwrap_or_else(|_| dest_root.join(&rel));
                        let dest_vol_id =
                            disk_space_for_path(final_dest.parent().unwrap_or(&dest_root))
                                .ok()
                                .map(|v| v.volume_id);
                        let pos = next_pos;
                        next_pos += 1;
                        to_upsert.push(JobRecord {
                            id: Uuid::new_v4().to_string(),
                            queue_id: qid_clone.clone(),
                            batch_id: batch_id.clone(),
                            position: pos,
                            source_path: path_str,
                            source_rel_path: rel,
                            source_root: Some(root_str.clone()),
                            source_fingerprint: capture_file_identity(&path).ok(),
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
                        added_count += 1;
                    }
                }

                // Prune missing Listed files from this modified directory.
                if let Some(prev_files) = existing_by_dir.get(&dir_str) {
                    for p in prev_files {
                        if !seen_in_dir.contains(p) && !Path::new(p).exists() {
                            if let Some(ex) = existing_by_path.get(p) {
                                if ex.status == JobStatus::Listed {
                                    to_remove_ids.push(ex.id.clone());
                                    removed_count += 1;
                                }
                            }
                        }
                    }
                }
            }
        }

        // Also prune Listed files from directories that disappeared completely under scanned roots.
        for (dir_str, prev_files) in &existing_by_dir {
            if visited_dirs.contains(dir_str) {
                continue;
            }
            let dir_path = Path::new(dir_str);
            if dedup_roots.iter().any(|r| dir_path.starts_with(r)) && !dir_path.exists() {
                for p in prev_files {
                    if let Some(ex) = existing_by_path.get(p) {
                        if ex.status == JobStatus::Listed {
                            to_remove_ids.push(ex.id.clone());
                            removed_count += 1;
                        }
                    }
                }
            }
        }

        if !to_upsert.is_empty() {
            db.upsert_jobs_batch(&to_upsert)?;
        }
        if !to_remove_ids.is_empty() {
            db.delete_jobs_batch(&to_remove_ids)?;
        }
        db.replace_tab_dir_mtimes(&qid_clone, &next_dir_mtimes)?;
        let _ = app_for_emit.emit(
            "rescan_progress",
            RescanProgressPayload {
                queue_id: qid_clone.clone(),
                root_path: root_for_emit.clone(),
                dirs_checked,
                percent: 100,
                current_dir: String::new(),
                active: false,
            },
        );

        Ok(RescanDeltaReport {
            queue_id: qid_clone,
            roots_scanned: dedup_roots.len(),
            dirs_checked,
            dirs_skipped_unchanged,
            added_count,
            updated_count,
            removed_count,
            unchanged_count,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        })
    })
    .await
    .map_err(|e| format!("rescan_tab_folders task failed: {e}"))??;

    if report.added_count > 0 || report.updated_count > 0 {
        if let Ok(queue_jobs) = state.scheduler.db.list_jobs_for_queue(&queue_id) {
            enqueue_background_probes(app.clone(), state.scheduler.clone(), queue_jobs, 0);
        }
    }
    if report.added_count > 0 || report.updated_count > 0 || report.removed_count > 0 {
        let _ = app.emit("snapshot_changed", ());
    }
    Ok(report)
}

#[tauri::command]
pub async fn remove_tab_source(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    source_path: String,
    kind: String,
) -> Result<usize, String> {
    let db = state.scheduler.db.clone();
    let qid = queue_id.clone();
    let target = source_path.trim().to_string();
    let is_folder = kind == "folder";
    if target.is_empty() {
        return Ok(0);
    }
    let removed = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let existing_jobs = db.list_jobs_for_queue(&qid)?;
        let mut to_remove_ids: Vec<String> = Vec::new();
        let mut remaining_roots: Vec<String> = Vec::new();
        for j in &existing_jobs {
            let matches_target = if is_folder {
                j.source_root.as_deref().map(str::trim) == Some(target.as_str())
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
            if let Ok(prev_mtimes) = db.get_tab_dir_mtimes(&qid) {
                let target_p = Path::new(&target);
                let kept: HashMap<String, i64> = prev_mtimes
                    .into_iter()
                    .filter(|(dir_str, _)| !Path::new(dir_str).starts_with(target_p))
                    .collect();
                let _ = db.replace_tab_dir_mtimes(&qid, &kept);
            }
        }
        if let Ok(mut meta_map) =
            db.get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta")
        {
            if let Some(m) = meta_map.get_mut(&qid) {
                if m.resource_source.as_deref().map(str::trim) == Some(target.as_str()) {
                    m.resource_source = remaining_roots.into_iter().next();
                    let _ = db.set_workspace_json("ws_tab_meta", &meta_map);
                }
            }
        }
        Ok(to_remove_ids.len())
    })
    .await
    .map_err(|e| format!("remove_tab_source task failed: {e}"))??;

    if removed > 0 {
        let _ = app.emit("snapshot_changed", ());
    }
    Ok(removed)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DevSandboxState {
    pub is_dev_build: bool,
    pub sandbox_enabled: bool,
}

#[tauri::command]
pub fn get_dev_sandbox_state(state: State<'_, AppState>) -> Result<DevSandboxState, String> {
    let is_dev_build = cfg!(debug_assertions);
    if !is_dev_build {
        return Ok(DevSandboxState {
            is_dev_build: false,
            sandbox_enabled: false,
        });
    }
    let allow_external = state
        .scheduler
        .db
        .get_setting::<String>("dev_allow_external_files")?
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    Ok(DevSandboxState {
        is_dev_build: true,
        sandbox_enabled: !allow_external,
    })
}

#[tauri::command]
pub fn set_dev_sandbox_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<DevSandboxState, String> {
    let is_dev_build = cfg!(debug_assertions);
    if !is_dev_build {
        return Ok(DevSandboxState {
            is_dev_build: false,
            sandbox_enabled: false,
        });
    }
    let allow_val = if enabled { "0" } else { "1" }.to_string();
    state
        .scheduler
        .db
        .set_setting("dev_allow_external_files", &allow_val)?;
    Ok(DevSandboxState {
        is_dev_build: true,
        sandbox_enabled: enabled,
    })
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
    let cache_inline_enabled = crate::cache::get_cache_preferences(&db).inline_previews;

    tokio::task::spawn_blocking(move || -> Result<InlinePreviewResult, String> {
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
    ensure_smart_poster_cached, is_image_source_path, prune_poster_cache,
    try_get_cached_poster_offline, POSTER_PREEMPTED_ERR,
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
    let info = ensure_smart_poster_cached(
        ffmpeg_path,
        preview_dir,
        Path::new(&job.source_path),
        duration,
        prune_cache,
        should_cancel,
    )?;
    if register_in_db {
        crate::cache::register_cache_entry(
            db,
            &info.cache_key,
            "posters",
            &info.abs_path,
            Some("source"),
            Some(&job.source_path),
            info.size_bytes,
        );
        crate::cache::register_cache_entry(
            db,
            &info.cache_key,
            "posters",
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
    let cache_posters_enabled = crate::cache::get_cache_preferences(&db).posters;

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
                if !policy.previews_enabled {
                    return;
                }
                if !policy.previews_paused
                    && PRIORITY_POSTER_ACTIVE.load(Ordering::Relaxed) == 0
                    && !is_encode_active()
                {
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
                    job_files: job_files.clone(),
                },
            );

            let should_prune = extracted_count > 0 && extracted_count.is_multiple_of(40);
            let should_cancel = || {
                ACTIVE_POSTER_WARM_GEN.load(Ordering::Relaxed) != gen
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
                            job_files: job_files.clone(),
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
                            job_files: job_files.clone(),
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
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let rows = db.list_job_rows_for_queue(&queue_id)?;
        let paths: Vec<String> = rows.into_iter().map(|r| r.source_path).collect();
        Ok(media_shack_core::platform::check_paths_drive_status(&paths))
    })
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
