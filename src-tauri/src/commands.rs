use crate::cleanup::{
    build_cleanup_candidates, execute_cleanup_for_job_with_options, record_batch_cleanup_consent,
};
use crate::db::Database;
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, build_track_plan, derive_destination_root_from_job, probe_file,
    resolve_destination_path_with_config,
};
use crate::platform::{
    capture_file_identity, destination_capabilities, disk_space_for_path,
    fault_tolerant_replace_file, open_in_default_player, publish_staged_file,
    reveal_in_file_manager, PublishOutcome,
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

        let mut fp_opt = sched
            .tool_status
            .lock()
            .ok()
            .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffprobe_path)));
        if fp_opt.as_ref().map(|p| !p.is_file()).unwrap_or(true) {
            let refreshed = sched.refresh_tools(false);
            fp_opt = refreshed
                .capabilities
                .as_ref()
                .map(|c| PathBuf::from(&c.ffprobe_path));
        }

        for (qid, ids) in by_queue {
            let queue_jobs = sched.db.list_jobs_for_queue(&qid).unwrap_or_default();
            let already_probed = queue_jobs
                .iter()
                .filter(|j| j.probe.is_some() || j.error_message.is_some())
                .count();
            let grand_total = already_probed + ids.len();
            let mut last_prog_emit = std::time::Instant::now()
                .checked_sub(std::time::Duration::from_secs(1))
                .unwrap_or_else(std::time::Instant::now);

            for (idx, jid) in ids.iter().enumerate() {
                let done_overall = already_probed + idx;
                let Ok(Some(mut job)) = sched.db.get_job(jid) else {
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

                if idx == 0 || last_prog_emit.elapsed() >= std::time::Duration::from_millis(120) {
                    let _ = app.emit(
                        "probe_stats_progress",
                        ProbeStatsProgress {
                            queue_id: qid.clone(),
                            done: done_overall,
                            total: grand_total,
                            current_file: fname.clone(),
                        },
                    );
                    last_prog_emit = std::time::Instant::now();
                }

                if let Some(ref fp_bin) = fp_opt {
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
                                job.error_message = pl.issues.first().map(|i| i.summary.clone());
                            } else {
                                if !matches!(job.status, JobStatus::Queued | JobStatus::Ready) {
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
                let _ = sched.db.upsert_job(&job);
                if let Ok(mut set) = active_probe_set().lock() {
                    set.remove(jid);
                }
                let _ = app.emit(
                    "job_stats_updated",
                    serde_json::json!({ "job": job }),
                );
            }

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
        .and_then(|t| t.capabilities.as_ref().map(|c| Path::new(&c.ffprobe_path).is_file()))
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
                .map(|m| m.contains("Failed to run ffprobe") || m.contains("ffprobe not configured"))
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
pub fn resume_pending_probes(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<usize, String> {
    let mut all_jobs = state.scheduler.db.list_all_jobs()?;
    heal_stale_ffprobe_errors(&state.scheduler, &mut all_jobs);
    Ok(enqueue_background_probes(app, state.scheduler.clone(), all_jobs, 0))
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
        if matches!(
            j.error_stage.as_deref(),
            Some("probe" | "preflight")
        ) || matches!(j.status, JobStatus::NeedsAttention | JobStatus::Failed)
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
    let mut all: serde_json::Map<String, serde_json::Value> = state
        .scheduler
        .db
        .get_workspace_json("ws_ui_filters")?;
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
) -> Result<ToolStatus, String> {
    if let Some(ref ff) = ffmpeg_path {
        state.scheduler.db.set_setting("ffmpeg_path", ff)?;
    }
    if let Some(ref fp) = ffprobe_path {
        state.scheduler.db.set_setting("ffprobe_path", fp)?;
    }
    if let Some(ref dir) = tools_dir {
        state.scheduler.db.set_setting("tools_dir", dir)?;
    }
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

        let make_job = |
            pos: usize,
            rel_path: String,
            codec: &str,
            w: u32,
            h: u32,
            dur_secs: f64,
            bit_rate: u64,
            input_bytes: u64,
            head_hash: String,
            full_blake3: String,
        | -> JobRecord {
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
                jobs.push(make_job(pos, rel, codec, w, h, dur, br, bytes, hh.clone(), b3.clone()));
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
                let tag = if var_idx == 0 { "master" } else if var_idx == 1 { "1080p_reencode" } else { "720p_export" };
                let rel = format!("{}/SCENE_{:06}_{}.mp4", folder, visual_group_idx, tag);
                let b3 = format!("mock-b3-vis-{:06}-{}", visual_group_idx, var_idx);
                jobs.push(make_job(pos, rel, codec, w, h, dur, br, bytes, vis_key.clone(), b3));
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
    if let Ok(mut meta_map) = state.scheduler.db.get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta") {
        meta_map.remove(&queue_id);
        let _ = state.scheduler.db.set_workspace_json("ws_tab_meta", &meta_map);
    }
    if let Ok(mut dedupe_map) = state.scheduler.db.get_workspace_json::<HashMap<String, Vec<TabDedupeGroup>>>("ws_tab_dedupe_groups") {
        dedupe_map.remove(&queue_id);
        let _ = state.scheduler.db.set_workspace_json("ws_tab_dedupe_groups", &dedupe_map);
    }
    state.scheduler.emit_snapshot_changed();
    Ok(())
}

#[tauri::command]
pub fn select_queue_tab(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state.scheduler.db.set_setting("active_queue_id", &queue_id)?;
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
            existing.as_ref().map(|e| e.status.clone()).unwrap_or_else(|| "idle".to_string())
        },
        diagnosis: if input_changed { None } else { existing.as_ref().and_then(|e| e.diagnosis.clone()) },
        report: if input_changed { None } else { existing.as_ref().and_then(|e| e.report.clone()) },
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
        .unwrap_or_else(|| {
            let stem = in_p.file_stem().and_then(|s| s.to_str()).unwrap_or("recovered");
            let parent = in_p.parent().unwrap_or_else(|| Path::new("."));
            parent.join(format!("{stem}_recovered.mp4"))
        });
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
    if let Ok(guard) = state.scheduler.active_encode_pid.lock() {
        if let Some((ref active_qid, pid)) = *guard {
            if active_qid == &q.id {
                let _ = crate::platform::apply_process_group_priority(pid, q.priority);
            }
        }
    }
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
        let ffprobe_opt = sched
            .tool_status
            .lock()
            .ok()
            .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffprobe_path)));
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
            apply_queue_config_to_job(&q, &mut job, &mut reserved, ffprobe_opt.as_ref(), false, false)?;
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
    let existing = existing_profile_id
        .and_then(|pid| {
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
    let ffprobe_path = state
        .scheduler
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffprobe_path)));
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

        let (status, status_reason, error_stage, error_message) = if let Some(err) = it.unreadable_error {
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
        let mut meta_map: HashMap<String, TabWorkspaceMeta> =
            state.scheduler.db.get_workspace_json("ws_tab_meta").unwrap_or_default();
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
            let _ = state.scheduler.db.set_workspace_json("ws_tab_meta", &meta_map);
        }
    }

    state.scheduler.wake_scheduler();
    state.scheduler.emit_snapshot_changed();

    // Asynchronously probe any files that were loaded fast without stats yet
    enqueue_background_probes(app, state.scheduler.clone(), added.clone(), 0);

    Ok(added)
}

#[derive(Debug, serde::Deserialize)]
pub struct PendingJobPatch {
    pub recipe: Option<EncodeRecipe>,
    pub compat_overrides: Option<CompatOverrides>,
    pub destination_path: Option<String>,
}

#[tauri::command]
pub fn update_pending_job(
    state: State<'_, AppState>,
    job_id: String,
    patch: PendingJobPatch,
) -> Result<JobRecord, String> {
    let mut job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| "Job not found".to_string())?;
    if !job.status.is_pending_editable() {
        return Err("Only pending or needs-attention jobs can be modified.".to_string());
    }

    if let Some(mut r) = patch.recipe {
        if r.family == PresetFamily::Archive {
            let (min_crf, max_crf) = r.codec.crf_range();
            r.crf = r.crf.clamp(min_crf, max_crf);
        }
        // Update destination extension/tag if recipe changed and user didn't pass custom destination_path
        if patch.destination_path.is_none() && r != job.recipe {
            let mut reserved: HashSet<String> = state
                .scheduler
                .db
                .list_all_jobs()?
                .into_iter()
                .filter(|j| j.id != job.id)
                .map(|j| j.destination_path.to_ascii_lowercase())
                .collect();
            let q_opt = state.scheduler.db.get_queue(&job.queue_id)?;
            let out_cfg = q_opt
                .as_ref()
                .map(|q| q.output_config.clone())
                .unwrap_or_default();
            let q_root = q_opt
                .and_then(|q| q.destination_root)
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
                &q_root,
                &r,
                &out_cfg,
                &mut reserved,
            )?;
            job.destination_path = new_dest.to_string_lossy().to_string();
        }
        job.recipe = r;
        job.consent_id = None;
    }
    if let Some(ov) = patch.compat_overrides {
        job.compat_overrides = ov;
    }
    if let Some(dp) = patch.destination_path {
        let p = PathBuf::from(&dp);
        if p == Path::new(&job.source_path) && job.output_mode != OutputMode::ReplaceOriginal {
            return Err("Destination cannot be the same as source file unless Replace Original mode is enabled.".to_string());
        }
        job.destination_path = dp;
    }

    if let Some(parent) = Path::new(&job.destination_path).parent() {
        if let Ok(vs) = disk_space_for_path(parent) {
            job.dest_volume_id = Some(vs.volume_id);
        }
    }

    // Re-run preflight
    let ffprobe_opt = state
        .scheduler
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffprobe_path)));
    if let Some(fp_bin) = ffprobe_opt {
        match probe_file(&fp_bin, Path::new(&job.source_path)) {
            Ok(probe) => {
                let plan = build_track_plan(
                    Path::new(&job.source_path),
                    &probe,
                    &job.recipe,
                    &job.compat_overrides,
                );
                let was_listed = job.status == JobStatus::Listed
                    || (job.status == JobStatus::NeedsAttention
                        && matches!(
                            job.error_stage.as_deref(),
                            Some("probe" | "planning" | "preflight") | None
                        ));
                job.status = if plan.is_ready {
                    if was_listed {
                        JobStatus::Listed
                    } else {
                        JobStatus::Ready
                    }
                } else {
                    JobStatus::NeedsAttention
                };
                job.error_stage = None;
                job.error_message = plan.issues.first().map(|i| i.summary.clone());
                job.probe = Some(probe);
                job.plan = Some(plan);
            }
            Err(e) => {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(e);
            }
        }
    }

    state.scheduler.previews.mark_sample_stale_if_matching(&job.id);
    job.updated_at = Utc::now().timestamp();
    state.scheduler.db.upsert_job(&job)?;
    state.scheduler.emit_snapshot_changed();
    Ok(job)
}

#[tauri::command]
pub fn reorder_jobs(
    state: State<'_, AppState>,
    queue_id: String,
    ordered_job_ids: Vec<String>,
) -> Result<(), String> {
    state.scheduler.db.reorder_jobs(&queue_id, &ordered_job_ids)?;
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

#[derive(Debug, serde::Serialize)]
pub struct StartQueueResponse {
    pub started: bool,
    pub requires_cleanup_consent: bool,
    pub consent_batch_id: Option<String>,
    pub consent_jobs: Vec<JobRecord>,
    pub consent_total_bytes: u64,
    pub destination_root: Option<String>,
}

#[tauri::command]
pub fn start_queue(
    state: State<'_, AppState>,
    queue_id: String,
    consent_confirmed: Option<bool>,
    selected_job_ids: Option<Vec<String>>,
) -> Result<StartQueueResponse, String> {
    let _guard = state.scheduler.cleanup_lock.lock();
    let mut q = state
        .scheduler
        .db
        .get_queue(&queue_id)?
        .ok_or_else(|| "Queue not found".to_string())?;
    let mut jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;

    if let Some(sel_ids) = selected_job_ids {
        let sel_set: HashSet<String> = sel_ids.into_iter().collect();
        let mut changed = false;
        let mut next_pos = state.scheduler.db.next_job_position(&queue_id)?;
        for j in &mut jobs {
            if sel_set.contains(&j.id)
                && matches!(
                    j.status,
                    JobStatus::Listed | JobStatus::Canceled | JobStatus::Failed | JobStatus::Interrupted
                )
                && j.plan.as_ref().map(|p| p.is_ready).unwrap_or(false)
            {
                j.status = JobStatus::Ready;
                j.status_reason = None;
                j.error_stage = None;
                j.error_message = None;
                j.position = next_pos;
                next_pos += 1;
                j.updated_at = Utc::now().timestamp();
                state.scheduler.db.upsert_job(j)?;
                changed = true;
            }
        }
        if changed {
            state.scheduler.emit_snapshot_changed();
        }
        let selected_ready: Vec<JobRecord> = jobs
            .iter()
            .filter(|j| {
                sel_set.contains(&j.id)
                    && matches!(j.status, JobStatus::Ready | JobStatus::Queued)
            })
            .cloned()
            .collect();
        if selected_ready.is_empty() {
            return Err("No checked ready files selected to encode.".to_string());
        }
    }

    let ready_jobs: Vec<JobRecord> = jobs
        .iter()
        .filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued))
        .cloned()
        .collect();
    let ready_refs: Vec<&JobRecord> = ready_jobs.iter().collect();
    validate_preflight_before_run(&q, &ready_refs)?;

    if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && !ready_jobs.is_empty() {
        let unconsented: Vec<JobRecord> = ready_jobs
            .iter()
            .filter(|j| j.consent_id.is_none())
            .cloned()
            .collect();
        if !unconsented.is_empty() && consent_confirmed != Some(true) {
            let total_bytes = unconsented.iter().map(|j| j.input_bytes).sum();
            return Ok(StartQueueResponse {
                started: false,
                requires_cleanup_consent: true,
                consent_batch_id: Some(Uuid::new_v4().to_string()),
                consent_jobs: unconsented,
                consent_total_bytes: total_bytes,
                destination_root: q.destination_root.clone(),
            });
        }
        if !unconsented.is_empty() && consent_confirmed == Some(true) {
            let batch_id = Uuid::new_v4().to_string();
            let ids: Vec<String> = unconsented.iter().map(|j| j.id.clone()).collect();
            let _ = record_batch_cleanup_consent(&state.scheduler.db, &queue_id, &batch_id, &ids)?;
        }
    }

    q.is_running = true;
    q.is_paused = false;
    q.pause_after_current = false;
    q.waiting_reason = None;
    state.scheduler.db.upsert_queue(&q)?;
    state.scheduler.wake_scheduler();
    state.scheduler.emit_snapshot_changed();

    Ok(StartQueueResponse {
        started: true,
        requires_cleanup_consent: false,
        consent_batch_id: None,
        consent_jobs: Vec::new(),
        consent_total_bytes: 0,
        destination_root: q.destination_root,
    })
}

/// Add ONLY the explicitly selected video items from a tab's Video List to the Encode Queue,
/// and immediately ensure the ongoing Queue processor starts running them.
/// Unselected items stay untouched in the Video List (`JobStatus::Listed`).
pub fn enqueue_jobs_in_db(
    db: &Database,
    ffprobe_opt: Option<&PathBuf>,
    queue_id: &str,
    job_ids: &[String],
    consent_confirmed: Option<bool>,
) -> Result<(StartQueueResponse, Vec<String>), String> {
    let mut q = db
        .get_queue(queue_id)?
        .ok_or_else(|| "Tab not found".to_string())?;
    let mut jobs = db.list_jobs_for_queue(queue_id)?;
    let sel_set: HashSet<String> = job_ids.iter().cloned().collect();
    if sel_set.is_empty() {
        return Err("Select at least one video to add to the Queue.".to_string());
    }

    // Reject cross-tab IDs cleanly
    for jid in job_ids {
        if !jobs.iter().any(|j| &j.id == jid) {
            return Err(format!("Selected item '{jid}' does not belong to this tab."));
        }
    }

    apply_output_regex_to_stem("check", &q.output_config)?;
    let all_jobs = db.list_all_jobs()?;
    let mut reserved: HashSet<String> = all_jobs
        .iter()
        .map(|j| j.destination_path.to_ascii_lowercase())
        .collect();

    let now = Utc::now().timestamp();
    // Always snapshot the tab's CURRENT Queue Setup settings onto each selected item as it enters the Queue.
    // Finished items (`Completed` / `BelowSavingsTarget`) are cloned into new jobs so the previous run
    // stays intact for size, format, and encode-time comparison.
    let mut staged_candidates: Vec<(String, JobRecord)> = Vec::new();
    let mut blocked_reasons: Vec<String> = Vec::new();
    for jid in job_ids {
        let Some(existing) = jobs.iter().find(|j| &j.id == jid) else {
            continue;
        };
        let is_done_clone = matches!(
            existing.status,
            JobStatus::Completed | JobStatus::BelowSavingsTarget
        );
        if !is_done_clone
            && !matches!(
                existing.status,
                JobStatus::Listed
                    | JobStatus::Canceled
                    | JobStatus::Failed
                    | JobStatus::Interrupted
                    | JobStatus::NeedsAttention
            )
        {
            continue;
        }
        let mut updated = existing.clone();
        if is_done_clone {
            if !Path::new(&existing.source_path).is_file() {
                blocked_reasons.push(format!(
                    "Source file missing: {} (cannot re-queue without original).",
                    existing.source_rel_path
                ));
                continue;
            }
            updated.id = Uuid::new_v4().to_string();
            updated.compat_overrides = CompatOverrides::default();
            updated.status = JobStatus::Listed;
            updated.status_reason = None;
            updated.error_stage = None;
            updated.error_message = None;
            updated.diagnostics = None;
            updated.staged_path = None;
            updated.staged_bytes = None;
            updated.output_bytes = None;
            updated.output_fingerprint = None;
            updated.encode_elapsed_secs = None;
            updated.cleanup_outcome = CleanupOutcome::None;
            updated.cleanup_error = None;
            updated.consent_id = None;
            updated.full_decode_verified = false;
            updated.current_attempt_id = None;
            updated.created_at = now;
            updated.completed_at = None;
        }
        apply_queue_config_to_job(
            &q,
            &mut updated,
            &mut reserved,
            ffprobe_opt,
            true,
            is_done_clone,
        )?;
        if updated.status == JobStatus::Ready && updated.plan.as_ref().map(|p| p.is_ready).unwrap_or(false) {
            staged_candidates.push((jid.clone(), updated));
        } else if let Some(reason) = updated.error_message.or_else(|| updated.plan.as_ref().and_then(|p| p.issues.first().map(|i| i.summary.clone()))) {
            blocked_reasons.push(reason);
        }
    }

    let candidate_ids: Vec<String> = staged_candidates.iter().map(|(_, j)| j.id.clone()).collect();
    if candidate_ids.is_empty()
        && !jobs
            .iter()
            .any(|j| sel_set.contains(&j.id) && matches!(j.status, JobStatus::Ready | JobStatus::Queued))
    {
        return Err(blocked_reasons.into_iter().next().unwrap_or_else(|| {
            "No checked ready videos could be added to the Queue.".to_string()
        }));
    }

    // Check TrashAfterEachFile batch consent BEFORE moving Listed items into the Queue so
    // dismissing the prompt leaves them unselected in the Video List.
    if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && consent_confirmed != Some(true) {
        let mut unconsented: Vec<(String, JobRecord)> = staged_candidates
            .iter()
            .filter(|(_, j)| j.consent_id.is_none())
            .cloned()
            .chain(
                jobs.iter()
                    .filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued) && j.consent_id.is_none())
                    .map(|j| (j.id.clone(), j.clone())),
            )
            .collect();
        if !unconsented.is_empty() {
            // Preserve selection order
            unconsented.sort_by_key(|(orig_id, _)| {
                job_ids
                    .iter()
                    .position(|id| id == orig_id)
                    .unwrap_or(usize::MAX)
            });
            let consent_jobs: Vec<JobRecord> = unconsented.into_iter().map(|(_, j)| j).collect();
            let total_bytes = consent_jobs.iter().map(|j| j.input_bytes).sum();
            return Ok((
                StartQueueResponse {
                    started: false,
                    requires_cleanup_consent: true,
                    consent_batch_id: Some(Uuid::new_v4().to_string()),
                    consent_jobs,
                    consent_total_bytes: total_bytes,
                    destination_root: q.destination_root,
                },
                Vec::new(),
            ));
        }
    }

    let mut next_pos = db.next_job_position(queue_id)?;

    let preflight_targets: Vec<&JobRecord> = staged_candidates
        .iter()
        .map(|(_, j)| j)
        .chain(jobs.iter().filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued)))
        .collect();
    validate_preflight_before_run(&q, &preflight_targets)?;

    // Preserve explicit selection order when appending to Queue
    let mut updated_ids = Vec::with_capacity(staged_candidates.len());
    for (_, mut updated) in staged_candidates {
        updated.status = JobStatus::Ready;
        updated.status_reason = None;
        updated.error_stage = None;
        updated.error_message = None;
        updated.output_bytes = None;
        updated.output_fingerprint = None;
        updated.encode_elapsed_secs = None;
        updated.consent_id = None;
        updated.position = next_pos;
        next_pos += 1;
        updated.updated_at = now;
        db.upsert_job(&updated)?;
        updated_ids.push(updated.id.clone());
        if let Some(slot) = jobs.iter_mut().find(|x| x.id == updated.id) {
            *slot = updated;
        } else {
            jobs.push(updated);
        }
    }

    if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && consent_confirmed == Some(true) {
        let unconsented_ids: Vec<String> = jobs
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued) && j.consent_id.is_none())
            .map(|j| j.id.clone())
            .collect();
        if !unconsented_ids.is_empty() {
            let batch_id = Uuid::new_v4().to_string();
            let _ = record_batch_cleanup_consent(
                db,
                queue_id,
                &batch_id,
                &unconsented_ids,
            )?;
        }
    }

    q.is_running = true;
    q.is_paused = false;
    q.pause_after_current = false;
    q.waiting_reason = None;
    db.upsert_queue(&q)?;

    Ok((
        StartQueueResponse {
            started: true,
            requires_cleanup_consent: false,
            consent_batch_id: None,
            consent_jobs: Vec::new(),
            consent_total_bytes: 0,
            destination_root: q.destination_root,
        },
        updated_ids,
    ))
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
    let ffprobe_opt = state
        .scheduler
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffprobe_path)));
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

/// Remove items from the Encode Queue back to their tab's Video List (`JobStatus::Listed`)
/// without deleting the source video or completed output on disk.
#[tauri::command]
pub fn dequeue_jobs(state: State<'_, AppState>, job_ids: Vec<String>) -> Result<usize, String> {
    let _guard = state.scheduler.cleanup_lock.lock();
    let now = Utc::now().timestamp();
    let mut touched_queues = HashSet::new();
    let mut removed = 0usize;

    for jid in job_ids {
        let Some(mut job) = state.scheduler.db.get_job(&jid)? else {
            continue;
        };
        if matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        ) {
            return Err(format!(
                "Cannot remove '{}' while actively processing. Cancel it first.",
                job.source_rel_path
            ));
        }
        touched_queues.insert(job.queue_id.clone());
        let is_preflight_issue = job.status == JobStatus::NeedsAttention
            && matches!(
                job.error_stage.as_deref(),
                Some("probe" | "planning" | "preflight") | None
            );
        if is_preflight_issue {
            continue;
        }
        job.status = JobStatus::Listed;
        job.status_reason = None;
        job.error_stage = None;
        job.error_message = None;
        job.consent_id = None;
        job.output_bytes = None;
        job.output_fingerprint = None;
        job.full_decode_verified = false;
        job.cleanup_outcome = CleanupOutcome::None;
        job.cleanup_error = None;
        job.updated_at = now;
        state.scheduler.db.upsert_job(&job)?;
        removed += 1;
    }

    for qid in touched_queues {
        if let Ok(Some(mut q)) = state.scheduler.db.get_queue(&qid) {
            let still_ready = state
                .scheduler
                .db
                .list_jobs_for_queue(&qid)?
                .iter()
                .any(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued));
            if !still_ready && q.is_running {
                q.is_running = false;
                q.pause_after_current = false;
                q.waiting_reason = None;
                state.scheduler.db.upsert_queue(&q)?;
            }
        }
    }

    state.scheduler.emit_snapshot_changed();
    Ok(removed)
}

/// Resume processing for tabs that are paused with waiting/interrupted items in the Encode Queue.
#[tauri::command]
pub fn start_all_ready_queues(
    state: State<'_, AppState>,
    consent_confirmed: Option<bool>,
) -> Result<StartQueueResponse, String> {
    let _guard = state.scheduler.cleanup_lock.lock();
    let queues = state.scheduler.db.list_queues()?;

    // Re-queue Interrupted items on paused Encode tabs first so Resume continues cleanly
    for q in &queues {
        if q.tab_type == TabType::Encode && q.is_paused {
            for j in state.scheduler.db.list_jobs_for_queue(&q.id)? {
                if j.status == JobStatus::Interrupted {
                    let _ = state.scheduler.retry_job_with_fresh_preflight(&j.id);
                }
            }
        }
    }

    let all_jobs = state.scheduler.db.list_all_jobs()?;

    let mut candidate_queues: Vec<(QueueTab, Vec<JobRecord>)> = Vec::new();
    for q in queues {
        if q.tab_type != TabType::Encode {
            continue;
        }
        let q_ready: Vec<JobRecord> = all_jobs
            .iter()
            .filter(|j| {
                j.queue_id == q.id
                    && matches!(j.status, JobStatus::Ready | JobStatus::Queued)
                    && j.plan.as_ref().map(|p| p.is_ready).unwrap_or(false)
            })
            .cloned()
            .collect();
        if !q_ready.is_empty() {
            candidate_queues.push((q, q_ready));
        }
    }

    if candidate_queues.is_empty() {
        return Err("No items waiting in the Encode Queue.".to_string());
    }
    for (q, q_ready) in &candidate_queues {
        let refs: Vec<&JobRecord> = q_ready.iter().collect();
        validate_preflight_before_run(q, &refs)?;
    }

    let mut all_unconsented = Vec::new();
    for (q, q_ready) in &candidate_queues {
        if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile {
            for j in q_ready {
                if j.consent_id.is_none() {
                    all_unconsented.push(j.clone());
                }
            }
        }
    }
    if !all_unconsented.is_empty() && consent_confirmed != Some(true) {
        let total_bytes = all_unconsented.iter().map(|j| j.input_bytes).sum();
        return Ok(StartQueueResponse {
            started: false,
            requires_cleanup_consent: true,
            consent_batch_id: Some(Uuid::new_v4().to_string()),
            consent_jobs: all_unconsented,
            consent_total_bytes: total_bytes,
            destination_root: candidate_queues
                .first()
                .and_then(|(q, _)| q.destination_root.clone()),
        });
    }

    for (mut q, q_ready) in candidate_queues {
        if q.cleanup_policy == CleanupPolicy::TrashAfterEachFile && consent_confirmed == Some(true) {
            let ids: Vec<String> = q_ready
                .iter()
                .filter(|j| j.consent_id.is_none())
                .map(|j| j.id.clone())
                .collect();
            if !ids.is_empty() {
                let batch_id = Uuid::new_v4().to_string();
                let _ = record_batch_cleanup_consent(&state.scheduler.db, &q.id, &batch_id, &ids)?;
            }
        }
        q.is_running = true;
        q.is_paused = false;
        q.pause_after_current = false;
        q.waiting_reason = None;
        state.scheduler.db.upsert_queue(&q)?;
    }

    state.scheduler.wake_scheduler();
    state.scheduler.emit_snapshot_changed();
    Ok(StartQueueResponse {
        started: true,
        requires_cleanup_consent: false,
        consent_batch_id: None,
        consent_jobs: Vec::new(),
        consent_total_bytes: 0,
        destination_root: None,
    })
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
        q.pause_after_current = true;
        q.waiting_reason = Some("Pausing after current file".to_string());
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
pub fn cancel_current_file(state: State<'_, AppState>, job_id: Option<String>) -> Result<(), String> {
    if let Ok(cf) = state.scheduler.active_cancel_flag.lock() {
        if let Some((active_id, flag)) = cf.as_ref() {
            if job_id.as_ref().map(|id| id == active_id).unwrap_or(true) {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub fn retry_jobs(state: State<'_, AppState>, job_ids: Vec<String>) -> Result<usize, String> {
    let _guard = state.scheduler.cleanup_lock.lock();
    let mut count = 0usize;
    let mut errors = Vec::new();
    let mut touched_queues = HashSet::new();
    for id in job_ids {
        match state.scheduler.retry_job_with_fresh_preflight(&id) {
            Ok(job) => {
                if job.status == JobStatus::Ready {
                    touched_queues.insert(job.queue_id);
                }
                count += 1;
            }
            Err(e) => errors.push(e),
        }
    }
    for qid in touched_queues {
        if let Ok(Some(mut q)) = state.scheduler.db.get_queue(&qid) {
            let needs_consent = q.cleanup_policy == CleanupPolicy::TrashAfterEachFile
                && state
                    .scheduler
                    .db
                    .list_jobs_for_queue(&qid)
                    .map(|js| {
                        js.iter()
                            .any(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued) && j.consent_id.is_none())
                    })
                    .unwrap_or(false);
            if !needs_consent {
                q.is_running = true;
                q.is_paused = false;
                q.pause_after_current = false;
                q.waiting_reason = None;
                let _ = state.scheduler.db.upsert_queue(&q);
            }
        }
    }
    state.scheduler.wake_scheduler();
    state.scheduler.emit_snapshot_changed();
    if count == 0 && !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(count)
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

/// Replace the original source file with the completed output file from `job_id`,
/// moving the original safely to OS Trash (via `fault_tolerant_replace_file`).
pub fn replace_original_with_completed_output_in_db(
    db: &Database,
    job_id: &str,
) -> Result<JobRecord, String> {
    let mut job = db
        .get_job(job_id)?
        .ok_or_else(|| "Job not found.".to_string())?;
    if job.status != JobStatus::Completed {
        return Err("Only completed jobs can replace the original file.".to_string());
    }
    let src_p = PathBuf::from(&job.source_path);
    let cur_out_p = PathBuf::from(&job.destination_path);
    if src_p == cur_out_p {
        return Err("This output has already replaced the original file.".to_string());
    }
    if !src_p.is_file() {
        return Err(format!("Original source file not found: {}", src_p.display()));
    }
    if !cur_out_p.is_file() {
        return Err(format!(
            "Completed output file not found: {}",
            cur_out_p.display()
        ));
    }
    if crate::cleanup::is_file_protected(db, Some(&src_p), job.source_fingerprint.as_ref())? {
        return Err("Original source file is protected and cannot be replaced.".to_string());
    }
    let all_jobs = db.list_all_jobs()?;
    if let Some(reason) = crate::cleanup::find_blocking_job_reference(
        &all_jobs,
        Some(&job.id),
        None,
        &src_p,
        job.source_fingerprint.as_ref(),
        false,
        None,
    ) {
        return Err(reason);
    }

    let out_bytes = std::fs::metadata(&cur_out_p)
        .map(|m| m.len())
        .map_err(|e| format!("Failed inspecting completed output: {e}"))?;
    let src_dir = src_p
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let src_stem = src_p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "video".to_string());
    let replace_dest = src_dir.join(format!("{src_stem}.{}", job.recipe.container.ext()));
    if replace_dest != src_p && replace_dest.exists() {
        return Err(format!(
            "Target replacement path '{}' already exists on disk.",
            replace_dest.display()
        ));
    }

    let prefer_trash =
        matches!(destination_capabilities(&replace_dest), Ok(c) if c.supports_trash);
    let src_fp_fallback = job
        .source_fingerprint
        .clone()
        .or_else(|| capture_file_identity(&src_p).ok());
    fault_tolerant_replace_file(
        &cur_out_p,
        &src_p,
        &replace_dest,
        out_bytes,
        src_fp_fallback.as_ref(),
        prefer_trash,
        false,
    )?;

    job.destination_path = replace_dest.to_string_lossy().to_string();
    job.output_mode = OutputMode::ReplaceOriginal;
    job.cleanup_outcome = CleanupOutcome::Trashed;
    job.cleanup_error = None;
    job.output_bytes = Some(out_bytes);
    job.output_fingerprint =
        crate::platform::capture_file_identity_with_blake3(&replace_dest).ok();
    job.status_reason = Some(format!("Replaced original at {}", replace_dest.display()));
    job.updated_at = Utc::now().timestamp();
    db.upsert_job(&job)?;
    Ok(job)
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
        let ffmpeg_opt = sched
            .tool_status
            .lock()
            .ok()
            .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)));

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
            match crate::cleanup::is_file_protected(&sched.db, Some(src_p), job.source_fingerprint.as_ref()) {
                Ok(true) => {
                    failed += 1;
                    results.push((
                        jid,
                        Err("Protected source ★ — original is locked against cleanup across tabs.".to_string()),
                    ));
                    continue;
                }
                Ok(false) => {}
                Err(e) => {
                    failed += 1;
                    results.push((jid, Err(format!("Cannot verify protection state ({e}); kept safely."))));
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
    let active = state
        .scheduler
        .active_cancel_flag
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|(id, _)| id.clone()));

    let waiting_reason = active.map(|_| "Waiting for current encode to finish (shares single encoder)".to_string());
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
    let ffmpeg_opt = state
        .scheduler
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)));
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
        let cache_path = if !full_resolution {
            matched_job.map(|job| {
                let mut h = blake3::Hasher::new();
                h.update(media_path.as_bytes());
                h.update(&job.input_bytes.to_le_bytes());
                let ts_cs = (timestamp_secs * 100.0).round() as i64;
                h.update(&ts_cs.to_le_bytes());
                storyboards_dir.join(format!("{}.jpg", h.finalize().to_hex()))
            })
        } else {
            None
        };

        if let Some(ref cp) = cache_path {
            if cp.is_file() {
                if let Ok(cached) = std::fs::read(cp) {
                    if !cached.is_empty() {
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
        if let Some(ref cp) = cache_path {
            if !decoded.is_empty() {
                let _ = std::fs::create_dir_all(&storyboards_dir);
                let _ = std::fs::write(cp, &decoded);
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
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)))
        .ok_or_else(|| "ffmpeg is not configured".to_string())?;
    let cur_t = state
        .scheduler
        .active_progress
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|p| p.out_time_secs))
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
    Ok(state.scheduler.previews.get_live_comparison_bundle(
        include_delta.unwrap_or(false),
        delta_gain.unwrap_or(4.0),
    ))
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
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)))
        .ok_or_else(|| "ffmpeg is not configured".to_string())?;
    state.scheduler.previews.seek_live_preview(
        ffmpeg_path,
        job_id,
        timestamp_secs,
        include_delta.unwrap_or(false),
        delta_gain.unwrap_or(4.0),
    )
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
    let ffmpeg_path = state
        .scheduler
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)))
        .ok_or_else(|| "ffmpeg is not configured".to_string())?;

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

#[tauri::command]
pub fn check_close_status(state: State<'_, AppState>) -> Result<bool, String> {
    let has_active = state
        .scheduler
        .active_cancel_flag
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false);
    let any_running = state
        .scheduler
        .db
        .list_queues()?
        .iter()
        .any(|q| q.is_running && !q.is_paused);
    Ok(has_active || any_running)
}

#[tauri::command]
pub fn stop_and_quit(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<(), String> {
    if let Ok(cf) = state.scheduler.active_cancel_flag.lock() {
        if let Some((_, ref flag)) = *cf {
            flag.store(true, Ordering::Relaxed);
        }
    }
    for mut q in state.scheduler.db.list_queues()? {
        if q.is_running {
            q.is_running = false;
            q.is_paused = true;
            q.waiting_reason = Some("Stopped on quit".to_string());
            let _ = state.scheduler.db.upsert_queue(&q);
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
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
    let mut dec_map: HashMap<String, String> =
        state.scheduler.db.get_workspace_json_strict("ws_job_decisions")?;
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
    let _ = state.scheduler.db.invalidate_reviewed_plans_for_queue(&job.queue_id);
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
    let repair_map: HashMap<String, TabRepairItemState> =
        state.scheduler.db.get_workspace_json("ws_tab_repair_items")?;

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
    let mut existing_paths: HashSet<String> = existing_in_dest
        .iter()
        .map(|j| j.source_path.to_ascii_lowercase())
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
    let ffprobe_opt = state
        .scheduler
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffprobe_path)));

    for jid in job_ids {
        let Some(src_job) = state.scheduler.db.get_job(&jid)? else {
            continue;
        };
        let resolved_src_str = if use_output_file {
            if let Some(rep) = repair_map.get(&jid).and_then(|r| r.output_path.as_ref()) {
                rep.clone()
            } else if src_job.status == JobStatus::Completed && Path::new(&src_job.destination_path).exists() {
                src_job.destination_path.clone()
            } else {
                src_job.source_path.clone()
            }
        } else {
            src_job.source_path.clone()
        };

        if existing_paths.contains(&resolved_src_str.to_ascii_lowercase()) {
            continue;
        }
        existing_paths.insert(resolved_src_str.to_ascii_lowercase());

        let src_path = PathBuf::from(&resolved_src_str);
        let rel_path = Path::new(&resolved_src_str)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| src_job.source_rel_path.clone());
        let input_bytes = std::fs::metadata(&src_path)
            .map(|m| m.len())
            .unwrap_or(src_job.input_bytes);
        let fp = capture_file_identity(&src_path).ok().or(src_job.source_fingerprint.clone());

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
    let ffmpeg_opt = sched
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)));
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
                let frac = if total_jobs > 0 { (idx + 1) as f64 / total_jobs as f64 } else { 1.0 };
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
                if let Some(b3) = j.source_fingerprint.as_ref().and_then(|fp| fp.full_blake3.clone()) {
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

            let mut b3_val: Option<String> = None;
            if let Ok(Some((b3, sha_opt, perc_opt))) =
                sched.db.get_cached_file_hash(&j.source_path, size_b, mtime_ns)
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

            let final_b3 = if let Some(b) = b3_val {
                b
            } else if let Ok((b3, sha_opt)) = crate::duplicates::compute_file_hashes(p, also_sha256) {
                let _ = sched.db.upsert_cached_file_hash(
                    &j.source_path,
                    size_b,
                    mtime_ns,
                    &b3,
                    sha_opt.as_deref(),
                    None,
                );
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
                            mock_vis_groups.entry(hh.to_string()).or_default().push(j.clone());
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
                let sim = 91.5 + ((vis_key.bytes().fold(0u32, |a, b| a.wrapping_add(b as u32)) % 68) as f64) * 0.1;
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

            let remaining: Vec<JobRecord> = jobs
                .iter()
                .filter(|j| !grouped_ids.contains(&j.id) && !j.source_path.starts_with("mock://") && Path::new(&j.source_path).is_file())
                .cloned()
                .collect();
            let rem_total = remaining.len();
            let rem_step = (rem_total / 100).max(1);
            let mut sigs: Vec<(JobRecord, Vec<(u64, u64)>)> = Vec::new();
            for (ridx, j) in remaining.into_iter().enumerate() {
                let p = Path::new(&j.source_path);
                let fname = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&j.source_rel_path);
                if ridx == 0 || ridx + 1 == rem_total || (ridx + 1) % rem_step == 0 {
                    let frac = if rem_total > 0 { (ridx + 1) as f64 / rem_total as f64 } else { 1.0 };
                    let _ = app.emit(
                        "tab_dedupe_progress",
                        serde_json::json!({
                            "queue_id": qid_ev,
                            "phase": "Perceptual frames",
                            "done": ridx + 1,
                            "total": rem_total,
                            "pct": 55.0 + frac * 42.0,
                            "current_file": fname
                        }),
                    );
                }
                if let Some(cached_sig) = cached_perceptual.remove(&j.id) {
                    sigs.push((j, cached_sig));
                    continue;
                }
                let mut hashes = Vec::new();
                if crate::catalog::classify_media_type(p) == "image" {
                    if let Ok(img) = image::open(p) {
                        hashes.push(crate::duplicates::compute_frame_phash_dhash(&img));
                    }
                } else if let Some(ref ff) = ffmpeg_opt {
                    let dur = j
                        .probe
                        .as_ref()
                        .and_then(|pr| pr.format.duration_secs)
                        .unwrap_or(10.0)
                        .max(1.0);
                    for frac in [0.15, 0.35, 0.55, 0.75, 0.9] {
                        let ts = (dur * frac).min((dur - 0.1).max(0.0));
                        if let Ok(bytes) = sched.previews.decode_comparison_frame(ff, p, ts, false) {
                            if let Ok(img) = image::load_from_memory(&bytes) {
                                hashes.push(crate::duplicates::compute_frame_phash_dhash(&img));
                            }
                        }
                    }
                }
                if !hashes.is_empty() {
                    if let Ok(fp) = capture_file_identity(p) {
                        if let Ok(pj) = serde_json::to_string(&hashes) {
                            let _ = sched.db.upsert_cached_file_hash(
                                &j.source_path,
                                fp.size_bytes,
                                fp.mtime_ns,
                                &fp.head_hash,
                                None,
                                Some(&pj),
                            );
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
                    let is_img_a = crate::catalog::classify_media_type(Path::new(&sigs[i].0.source_path)) == "image";
                    let is_img_b = crate::catalog::classify_media_type(Path::new(&sigs[k].0.source_path)) == "image";
                    if is_img_a != is_img_b {
                        continue;
                    }
                    if !is_img_a {
                        let dur_a = sigs[i].0.probe.as_ref().and_then(|p| p.format.duration_secs).unwrap_or(0.0);
                        let dur_b = sigs[k].0.probe.as_ref().and_then(|p| p.format.duration_secs).unwrap_or(0.0);
                        if (dur_a - dur_b).abs() > 3.0 {
                            continue;
                        }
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
        let _ = sched.db.set_workspace_json("ws_tab_repair_items", &repair_map);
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
            let stem = in_p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("recovered");
            let parent = in_p.parent().unwrap_or_else(|| Path::new("."));
            let out_p = parent.join(format!("{stem}_recovered.mp4"));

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
    let in_thumb = thumb_root.map(|r| canon.starts_with(r)).unwrap_or(false);
    let allowed = in_thumb
        || state
            .scheduler
            .db
            .list_all_jobs()?
            .iter()
            .any(|j| Path::new(&j.source_path) == target || Path::new(&j.destination_path) == target);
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
    let hash_cache = state.scheduler.db.get_hash_cache_stats().unwrap_or_default();
    let mut job_tags: HashMap<String, Vec<String>> = HashMap::new();
    let mut avail_set: HashSet<String> = HashSet::new();
    let mut fkey_to_job: HashMap<String, String> = HashMap::new();
    let mut path_to_job: HashMap<String, String> = HashMap::new();

    {
        let conn = state.scheduler.db.lock_conn()?;
        let loc_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM file_locations WHERE is_current = 1", [], |r| r.get(0))
            .unwrap_or(0);
        if loc_count == 0 {
            return Ok(TabOrganizeOverview {
                job_tags,
                available_tags: Vec::new(),
                ocr_detections: Vec::new(),
                face_groups: Vec::new(),
                hash_cache,
            });
        }
        let mut jstmt = conn
            .prepare("SELECT id, source_path FROM jobs WHERE queue_id = ?1")
            .map_err(|e| e.to_string())?;
        for (jid, sp) in jstmt
            .query_map(rusqlite::params![&queue_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .flatten()
        {
            if !sp.starts_with("mock://") {
                path_to_job.insert(crate::catalog::normalize_display_path(Path::new(&sp)), jid.clone());
            }
            path_to_job.insert(sp, jid);
        }
        drop(jstmt);

        let mut stmt = conn
            .prepare(
                "SELECT fl.path, fl.file_key, mf.asset_id FROM file_locations fl
                 JOIN media_files mf ON mf.file_key = fl.file_key
                 WHERE fl.is_current = 1",
            )
            .map_err(|e| e.to_string())?;
        let mut asset_to_jobs: HashMap<String, Vec<String>> = HashMap::new();
        for (p, fk, aid) in stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
            .map_err(|e| e.to_string())?
            .flatten()
        {
            if let Some(jid) = path_to_job.get(&p) {
                fkey_to_job.insert(fk, jid.clone());
                asset_to_jobs.entry(aid).or_default().push(jid.clone());
            }
        }
        drop(stmt);

        if !asset_to_jobs.is_empty() {
            let mut tstmt = conn
                .prepare(
                    "SELECT mt.asset_id, t.name FROM media_tags mt
                     JOIN tags t ON t.id = mt.tag_id
                     WHERE mt.status = 'active'",
                )
                .map_err(|e| e.to_string())?;
            for (aid, tname) in tstmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?
                .flatten()
            {
                if let Some(jids) = asset_to_jobs.get(&aid) {
                    avail_set.insert(tname.clone());
                    for jid in jids {
                        let list = job_tags.entry(jid.clone()).or_default();
                        if !list.contains(&tname) {
                            list.push(tname.clone());
                        }
                    }
                }
            }
        }
    }

    let ocr_detections: Vec<crate::intelligence::OcrDetectionRecord> =
        crate::intelligence::list_ocr_detections(&state.scheduler.db, None)
            .unwrap_or_default()
            .into_iter()
            .filter(|o| fkey_to_job.contains_key(&o.file_key) || path_to_job.contains_key(&o.path))
            .collect();

    let mut face_groups = Vec::new();
    if let Ok(all_groups) = crate::intelligence::list_face_groups(&state.scheduler.db) {
        for g in all_groups {
            let obs = crate::intelligence::list_face_observations(&state.scheduler.db, &g.id).unwrap_or_default();
            let matched: Vec<String> = obs
                .iter()
                .filter_map(|o| fkey_to_job.get(&o.file_key).cloned().or_else(|| path_to_job.get(&o.path).cloned()))
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            if !matched.is_empty() {
                face_groups.push(TabFaceGroupView {
                    group_id: g.id,
                    label: g.label,
                    sample_crop_path: g.sample_crop_path,
                    observation_count: obs.len(),
                    matched_job_ids: matched,
                });
            }
        }
    }

    let mut available_tags: Vec<String> = avail_set.into_iter().collect();
    available_tags.sort();

    Ok(TabOrganizeOverview {
        job_tags,
        available_tags,
        ocr_detections,
        face_groups,
        hash_cache,
    })
}

#[tauri::command]
pub async fn tab_extract_watermarks(
    state: State<'_, AppState>,
    queue_id: String,
) -> Result<usize, String> {
    let jobs = state.scheduler.db.list_jobs_for_queue(&queue_id)?;
    let (ff, fp_opt) = {
        let ts = state.scheduler.tool_status.lock().map_err(|e| e.to_string())?;
        let caps = ts.capabilities.as_ref().ok_or_else(|| "FFmpeg not configured.".to_string())?;
        (PathBuf::from(&caps.ffmpeg_path), Some(PathBuf::from(&caps.ffprobe_path)))
    };
    let db = state.scheduler.db.clone();
    let count = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let mut hits = 0usize;
        for j in jobs {
            let p = Path::new(&j.source_path);
            if !p.exists() {
                continue;
            }
            if let Ok((fk, _)) = crate::catalog::ensure_path_in_catalog(&db, p, fp_opt.as_deref()) {
                if let Ok(recs) = crate::intelligence::run_ocr_and_watermark_analysis(&db, &ff, &fk) {
                    hits += recs.len();
                }
            }
        }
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
        let ts = state.scheduler.tool_status.lock().map_err(|e| e.to_string())?;
        ts.capabilities
            .as_ref()
            .map(|c| (Some(PathBuf::from(&c.ffmpeg_path)), Some(PathBuf::from(&c.ffprobe_path))))
            .unwrap_or((None, None))
    };
    let db = state.scheduler.db.clone();
    let auto_idx = auto_index_visual.unwrap_or(true);
    tokio::task::spawn_blocking(move || -> Result<Vec<crate::intelligence::TagSuggestionRecord>, String> {
        let mut fkeys = Vec::new();
        for j in jobs.into_iter().take(120) {
            let p = Path::new(&j.source_path);
            if !p.exists() {
                continue;
            }
            if let Ok((fk, _)) = crate::catalog::ensure_path_in_catalog(&db, p, fp_opt.as_deref()) {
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
    })
    .await
    .map_err(|e| format!("tab_suggest_tags task failed: {e}"))?
}

#[tauri::command]
pub fn tab_tag_resources(
    state: State<'_, AppState>,
    job_ids: Vec<String>,
    tag_names: Vec<String>,
) -> Result<usize, String> {
    let fp_opt = state
        .scheduler
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffprobe_path)));
    let mut asset_ids = Vec::new();
    for jid in job_ids {
        if let Some(job) = state.scheduler.db.get_job(&jid)? {
            let p = Path::new(&job.source_path);
            if p.exists() {
                if let Ok((_, aid)) = crate::catalog::ensure_path_in_catalog(&state.scheduler.db, p, fp_opt.as_deref()) {
                    asset_ids.push(aid);
                }
            }
        }
    }
    let clean_tags: Vec<String> = tag_names.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if asset_ids.is_empty() || clean_tags.is_empty() {
        return Ok(0);
    }
    let n = crate::organize::assign_tags_bulk(&state.scheduler.db, &asset_ids, &clean_tags, "manual", 1.0)?;
    state.scheduler.emit_snapshot_changed();
    Ok(n)
}

#[tauri::command]
pub fn tab_untag_resource(
    state: State<'_, AppState>,
    job_id: String,
    tag_name: String,
) -> Result<(), String> {
    let Some(job) = state.scheduler.db.get_job(&job_id)? else {
        return Ok(());
    };
    let norm = crate::catalog::normalize_display_path(Path::new(&job.source_path));
    let conn = state.scheduler.db.lock_conn()?;
    let asset_id: Option<String> = conn
        .query_row(
            "SELECT mf.asset_id FROM file_locations fl JOIN media_files mf ON mf.file_key = fl.file_key WHERE (fl.path = ?1 OR fl.path = ?2) AND fl.is_current = 1 LIMIT 1",
            rusqlite::params![norm, job.source_path],
            |r| r.get(0),
        )
        .ok();
    let tag_id: Option<String> = conn
        .query_row("SELECT id FROM tags WHERE LOWER(name) = LOWER(?1)", rusqlite::params![tag_name.trim()], |r| r.get(0))
        .ok();
    drop(conn);
    if let (Some(aid), Some(tid)) = (asset_id, tag_id) {
        let _ = crate::organize::remove_tags_bulk(&state.scheduler.db, &[aid], &[tid], false)?;
    }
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
        let ts = state.scheduler.tool_status.lock().map_err(|e| e.to_string())?;
        let caps = ts.capabilities.as_ref().ok_or_else(|| "FFmpeg not configured.".to_string())?;
        (PathBuf::from(&caps.ffmpeg_path), Some(PathBuf::from(&caps.ffprobe_path)))
    };
    let db = state.scheduler.db.clone();
    // Enable local face grouping explicitly when user launches it inside Organize -> People
    let _ = crate::intelligence::set_face_grouping_enabled(&db, true);

    let obs_count = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let mut fkeys = Vec::new();
        for j in jobs {
            let p = Path::new(&j.source_path);
            if p.exists() {
                if let Ok((fk, _)) = crate::catalog::ensure_path_in_catalog(&db, p, fp_opt.as_deref()) {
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
        .filter(|j| obs_paths.contains(&j.source_path) || obs_paths.contains(&crate::catalog::normalize_display_path(Path::new(&j.source_path))))
        .map(|j| j.id)
        .collect();
    let tag = if clean.contains(':') { clean } else { format!("person:{clean}") };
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
        let pid = plan_id
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "A reviewed preview plan is required before moving or copying files.".to_string())?;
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
    tokio::task::spawn_blocking(move || crate::updater::check_latest_release_for_version(current))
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
        let has_active = state
            .scheduler
            .active_cancel_flag
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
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
            if let Ok(cf) = state.scheduler.active_cancel_flag.lock() {
                if let Some((_, ref flag)) = *cf {
                    flag.store(true, Ordering::Relaxed);
                }
            }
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

fn validate_preflight_before_run(q: &QueueTab, jobs: &[&JobRecord]) -> Result<(), String> {
    apply_output_regex_to_stem("check", &q.output_config)?;
    let mut seen_dirs: HashMap<PathBuf, DestinationCapabilities> = HashMap::new();
    for j in jobs {
        let src = Path::new(&j.source_path);
        if !src.is_file() {
            return Err(format!("Source file missing before start: {}", j.source_path));
        }
        let dst = Path::new(&j.destination_path);
        if j.output_mode == OutputMode::TemplateFolder && dst == src {
            return Err(format!(
                "Output path aliases source for '{}'. Switch to Replace Original mode or adjust template.",
                j.source_rel_path
            ));
        }
        let parent = dst.parent().unwrap_or_else(|| Path::new("."));
        let caps = if let Some(c) = seen_dirs.get(parent) {
            Some(c.clone())
        } else if let Ok(c) = destination_capabilities(parent) {
            seen_dirs.insert(parent.to_path_buf(), c.clone());
            Some(c)
        } else {
            None
        };
        if let Some(c) = caps {
            if c.is_read_only || !c.is_writable {
                return Err(format!(
                    "Destination '{}' on {} ({}) is read-only or not writable.",
                    parent.display(),
                    c.mount_point,
                    c.fs_type
                ));
            }
        }
    }
    Ok(())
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
        let q = db
            .get_queue(&queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let cfg = output_config_override.unwrap_or_else(|| q.output_config.clone());
        let dest_root_opt = destination_root_override.or_else(|| q.destination_root.clone());

        if let Err(regex_err) = apply_output_regex_to_stem("check", &cfg) {
            return Ok(QueuePreflightReport {
                ok: false,
                regex_error: Some(regex_err.clone()),
                blocking_errors: vec![regex_err],
                warnings: Vec::new(),
                previews: Vec::new(),
            });
        }

        let queue_jobs = db.list_jobs_for_queue(&queue_id)?;
        let pending: Vec<JobRecord> = queue_jobs
            .into_iter()
            .filter(|j| !matches!(j.status, JobStatus::Completed | JobStatus::BelowSavingsTarget))
            .collect();
        let mut reserved: HashSet<String> = HashSet::new();
        let mut blocking_errors = Vec::new();
        let mut warnings_set: HashSet<String> = HashSet::new();
        let mut previews = Vec::new();
        let mut dir_caps: HashMap<PathBuf, Result<DestinationCapabilities, String>> = HashMap::new();

        for (idx, j) in pending.iter().enumerate() {
            let src_path = Path::new(&j.source_path);
            let root = dest_root_opt
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    src_path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or_else(|| Path::new("."))
                        .to_path_buf()
                });
            let resolved_res = resolve_destination_path_with_config(
                src_path,
                Path::new(&j.source_rel_path),
                &root,
                &j.recipe,
                &cfg,
                &mut reserved,
            );
            let mut item_warnings = Vec::new();
            let mut item_error: Option<String> = None;

            let dest_path = match resolved_res {
                Ok(p) => p,
                Err(e) => {
                    item_error = Some(e.clone());
                    if !blocking_errors.contains(&e) {
                        blocking_errors.push(e);
                    }
                    PathBuf::from(&j.destination_path)
                }
            };

            let collides_with_source = cfg.mode == OutputMode::TemplateFolder && dest_path == src_path;
            if collides_with_source {
                let msg = "Output path matches source path in Folder/Template mode.".to_string();
                item_error = Some(msg.clone());
                if !blocking_errors.contains(&msg) {
                    blocking_errors.push(msg);
                }
            }
            let target_exists = dest_path.exists();
            if target_exists && cfg.mode == OutputMode::ReplaceOriginal {
                item_warnings.push("Original will be replaced via fault-tolerant staging".to_string());
            } else if target_exists {
                item_warnings.push("Target file already exists; next free suffix will be used".to_string());
            }

            let parent = dest_path.parent().unwrap_or_else(|| Path::new("."));
            let caps_res = dir_caps
                .entry(parent.to_path_buf())
                .or_insert_with(|| destination_capabilities(parent));

            let (fs_type, atomic_no_replace_supported, trash_supported) = match caps_res {
                Ok(c) => {
                    if c.is_read_only || !c.is_writable {
                        let msg = format!(
                            "Destination '{}' on {} ({}) is read-only or not writable.",
                            parent.display(),
                            c.mount_point,
                            c.fs_type
                        );
                        item_error = Some(msg.clone());
                        if !blocking_errors.contains(&msg) {
                            blocking_errors.push(msg);
                        }
                    }
                    if !c.supports_atomic_no_replace {
                        let w = format!(
                            "Filesystem '{}' ({}) does not support atomic no-replace rename — fault-tolerant safe publish will be used instead.",
                            c.fs_type, c.mount_point
                        );
                        item_warnings.push(w.clone());
                        warnings_set.insert(w);
                    }
                    if (cfg.mode == OutputMode::ReplaceOriginal
                        || q.cleanup_policy == CleanupPolicy::TrashAfterEachFile)
                        && !c.supports_trash
                    {
                        let note = c
                            .trash_note
                            .clone()
                            .unwrap_or_else(|| "OS Trash unavailable on destination filesystem.".to_string());
                        let w = format!(
                            "{note} Replacement will keep or permanently delete original only after verification."
                        );
                        item_warnings.push(w.clone());
                        warnings_set.insert(w);
                    }
                    (
                        Some(c.fs_type.clone()),
                        Some(c.supports_atomic_no_replace),
                        Some(c.supports_trash),
                    )
                }
                Err(e) => {
                    let w = format!("Destination check warning: {e}");
                    item_warnings.push(w.clone());
                    warnings_set.insert(w);
                    (None, None, None)
                }
            };

            if idx < 25 {
                previews.push(OutputPathPreviewItem {
                    job_id: j.id.clone(),
                    source_path: j.source_path.clone(),
                    destination_path: dest_path.to_string_lossy().to_string(),
                    collides_with_source,
                    target_exists,
                    fs_type,
                    atomic_no_replace_supported,
                    trash_supported,
                    warnings: item_warnings,
                    error: item_error,
                });
            }
        }

        let mut warnings: Vec<String> = warnings_set.into_iter().collect();
        warnings.sort();

        Ok(QueuePreflightReport {
            ok: blocking_errors.is_empty(),
            regex_error: None,
            blocking_errors,
            warnings,
            previews,
        })
    })
    .await
    .map_err(|e| format!("check_queue_preflight task failed: {e}"))?
}

fn build_staged_output_info(
    db: &crate::db::Database,
    job_id: &str,
) -> Result<StagedOutputInfo, String> {
    let job = db
        .get_job(job_id)?
        .ok_or_else(|| "Job not found".to_string())?;
    let intent = db.get_latest_publish_intent_for_job(job_id)?;

    let staged_path = job
        .staged_path
        .clone()
        .or_else(|| intent.as_ref().map(|i| i.staged_path.clone()));
    let staged_exists = staged_path
        .as_deref()
        .map(|p| Path::new(p).is_file())
        .unwrap_or(false);
    let staged_bytes = staged_path
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()))
        .or(job.staged_bytes)
        .or_else(|| intent.as_ref().map(|i| i.staged_size))
        .unwrap_or(0);

    let dest_p = Path::new(&job.destination_path);
    let caps = destination_capabilities(dest_p.parent().unwrap_or(dest_p)).ok();

    Ok(StagedOutputInfo {
        job_id: job.id,
        source_path: job.source_path.clone(),
        destination_path: job.destination_path.clone(),
        staged_path,
        staged_exists,
        staged_bytes,
        target_exists: dest_p.exists(),
        source_exists: Path::new(&job.source_path).exists(),
        error_stage: job.error_stage,
        error_message: job.error_message,
        capabilities: caps,
    })
}

#[tauri::command]
pub async fn get_staged_output_info(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<StagedOutputInfo, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || build_staged_output_info(&db, &job_id))
        .await
        .map_err(|e| format!("get_staged_output_info task failed: {e}"))?
}

#[tauri::command]
pub async fn reveal_staged_file(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let info = build_staged_output_info(&db, &job_id)?;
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

fn execute_single_job_resolution(
    sched: &Scheduler,
    job_id: &str,
    action: &str,
    target_path: Option<&str>,
    keep_original_backup: bool,
) -> Result<JobRecord, String> {
    let mut job = sched
        .db
        .get_job(job_id)?
        .ok_or_else(|| "Job not found".to_string())?;
    let intent = sched.db.get_latest_publish_intent_for_job(job_id)?;

    let staged_str = job
        .staged_path
        .clone()
        .or_else(|| intent.as_ref().map(|i| i.staged_path.clone()));
    let ffprobe_opt = sched
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffprobe_path)));
    let ffmpeg_opt = sched
        .tool_status
        .lock()
        .ok()
        .and_then(|t| t.capabilities.as_ref().map(|c| PathBuf::from(&c.ffmpeg_path)));

    let final_dest = target_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&job.destination_path));
    let full_decode_verified = job.full_decode_verified;

    match action {
        "publish_no_replace" => {
            let Some(sp_str) = staged_str else {
                return Err("No staged output file found to move.".to_string());
            };
            let staged_p = Path::new(&sp_str);
            if !staged_p.is_file() {
                return Err(format!("Staged output file missing: {sp_str}"));
            }
            let out_bytes = std::fs::metadata(staged_p).map(|m| m.len()).unwrap_or(0);
            match publish_staged_file(staged_p, &final_dest, true) {
                PublishOutcome::Published => {
                    if let Some(ref it) = intent {
                        let _ = sched.db.update_publish_intent_state(
                            &it.intent_id,
                            "published",
                            Some(&final_dest.to_string_lossy()),
                        );
                    }
                    if let Some(sd) = staged_p
                        .parent()
                        .filter(|p| p.to_string_lossy().contains(".ffq-staging"))
                    {
                        let _ = std::fs::remove_dir_all(sd);
                    }
                    sched.complete_published_job(
                        &mut job,
                        ffprobe_opt.as_deref(),
                        ffmpeg_opt.as_deref(),
                        &final_dest,
                        out_bytes,
                        full_decode_verified,
                        format!("Saved to {}", final_dest.display()),
                        "",
                        false,
                    );
                    Ok(job)
                }
                PublishOutcome::DestinationExists => Err(format!(
                    "Destination already exists at {}. Choose another filename or use Fault-Tolerant Replace.",
                    final_dest.display()
                )),
                PublishOutcome::Error(e) => Err(e),
            }
        }
        "fault_tolerant_replace" => {
            let Some(sp_str) = staged_str else {
                return Err("No staged output file found to replace with.".to_string());
            };
            let staged_p = Path::new(&sp_str);
            if !staged_p.is_file() {
                return Err(format!("Staged output file missing: {sp_str}"));
            }
            let out_bytes = std::fs::metadata(staged_p).map(|m| m.len()).unwrap_or(0);
            let prefer_trash =
                matches!(destination_capabilities(&final_dest), Ok(c) if c.supports_trash);
            let src_p = Path::new(&job.source_path);
            let bak_opt = fault_tolerant_replace_file(
                staged_p,
                src_p,
                &final_dest,
                out_bytes,
                job.source_fingerprint.as_ref(),
                prefer_trash,
                keep_original_backup,
            )?;
            if let Some(ref it) = intent {
                let _ = sched.db.update_publish_intent_state(
                    &it.intent_id,
                    "published",
                    Some(&final_dest.to_string_lossy()),
                );
            }
            if let Some(sd) = staged_p
                .parent()
                .filter(|p| p.to_string_lossy().contains(".ffq-staging"))
            {
                let _ = std::fs::remove_dir_all(sd);
            }
            let summary = if let Some(ref bak) = bak_opt {
                format!("Replaced output; original kept at {}", bak.display())
            } else {
                "Verified fault-tolerant replacement".to_string()
            };
            sched.complete_published_job(
                &mut job,
                ffprobe_opt.as_deref(),
                ffmpeg_opt.as_deref(),
                &final_dest,
                out_bytes,
                full_decode_verified,
                summary,
                "",
                !keep_original_backup,
            );
            Ok(job)
        }
        "confirm_delete_original" => {
            if !final_dest.is_file() {
                return Err(format!(
                    "Published output not found at {}",
                    final_dest.display()
                ));
            }
            let out_bytes = std::fs::metadata(&final_dest).map(|m| m.len()).unwrap_or(0);
            let src_p = Path::new(&job.source_path);
            let mut deleted = false;
            if src_p != final_dest && src_p.exists() {
                let prefer_trash =
                    matches!(destination_capabilities(src_p), Ok(c) if c.supports_trash);
                if prefer_trash {
                    if let Some(ref fp) = job.source_fingerprint {
                        if crate::platform::move_to_recoverable_trash_verified(src_p, fp).is_ok() {
                            deleted = true;
                        }
                    }
                }
                if !deleted && !keep_original_backup {
                    std::fs::remove_file(src_p)
                        .map_err(|e| format!("Failed removing original file: {e}"))?;
                    deleted = true;
                }
            }
            sched.complete_published_job(
                &mut job,
                ffprobe_opt.as_deref(),
                ffmpeg_opt.as_deref(),
                &final_dest,
                out_bytes,
                full_decode_verified,
                if deleted {
                    "Verified & original removed after comparison".to_string()
                } else {
                    "Verified & kept original".to_string()
                },
                "",
                deleted,
            );
            Ok(job)
        }
        "keep_both" => {
            if let Some(ref sp_str) = staged_str {
                let staged_p = Path::new(sp_str);
                if staged_p.is_file() {
                    let out_bytes = std::fs::metadata(staged_p).map(|m| m.len()).unwrap_or(0);
                    let mut chosen = final_dest.clone();
                    if chosen == Path::new(&job.source_path) || chosen.exists() {
                        let parent = chosen
                            .parent()
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf();
                        let stem = chosen
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "video".to_string());
                        let ext = chosen
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or(job.recipe.container.ext());
                        for n in 1u32..1000 {
                            let cand = if n == 1 {
                                parent.join(format!("{stem}.encoded.{ext}"))
                            } else {
                                parent.join(format!("{stem}.encoded ({n}).{ext}"))
                            };
                            if !cand.exists() && cand != Path::new(&job.source_path) {
                                chosen = cand;
                                break;
                            }
                        }
                    }
                    match publish_staged_file(staged_p, &chosen, true) {
                        PublishOutcome::Published => {
                            if let Some(ref it) = intent {
                                let _ = sched.db.update_publish_intent_state(
                                    &it.intent_id,
                                    "published",
                                    Some(&chosen.to_string_lossy()),
                                );
                            }
                            if let Some(sd) = staged_p
                                .parent()
                                .filter(|p| p.to_string_lossy().contains(".ffq-staging"))
                            {
                                let _ = std::fs::remove_dir_all(sd);
                            }
                            sched.complete_published_job(
                                &mut job,
                                ffprobe_opt.as_deref(),
                                ffmpeg_opt.as_deref(),
                                &chosen,
                                out_bytes,
                                full_decode_verified,
                                "Saved encoded copy alongside original".to_string(),
                                "",
                                false,
                            );
                            return Ok(job);
                        }
                        PublishOutcome::DestinationExists => {
                            return Err(
                                "Could not find free filename; choose location manually."
                                    .to_string(),
                            )
                        }
                        PublishOutcome::Error(e) => return Err(e),
                    }
                }
            }
            if final_dest.is_file() {
                let out_bytes = std::fs::metadata(&final_dest).map(|m| m.len()).unwrap_or(0);
                sched.complete_published_job(
                    &mut job,
                    ffprobe_opt.as_deref(),
                    ffmpeg_opt.as_deref(),
                    &final_dest,
                    out_bytes,
                    full_decode_verified,
                    "Completed (kept both original & encoded)".to_string(),
                    "",
                    false,
                );
                return Ok(job);
            }
            Err("Neither staged nor published output file was found.".to_string())
        }
        "mark_completed_manual" => {
            if !final_dest.is_file() {
                return Err(format!(
                    "No output file found at {}. Pick its path or place it there first.",
                    final_dest.display()
                ));
            }
            let out_bytes = std::fs::metadata(&final_dest).map(|m| m.len()).unwrap_or(0);
            if let Some(ref it) = intent {
                let _ = sched.db.update_publish_intent_state(
                    &it.intent_id,
                    "published",
                    Some(&final_dest.to_string_lossy()),
                );
            }
            sched.complete_published_job(
                &mut job,
                ffprobe_opt.as_deref(),
                ffmpeg_opt.as_deref(),
                &final_dest,
                out_bytes,
                full_decode_verified,
                "Finalized manually by user".to_string(),
                "",
                false,
            );
            Ok(job)
        }
        "discard_staged" => {
            if let Some(ref sp_str) = staged_str {
                let p = Path::new(sp_str);
                if p.is_file() {
                    let _ = std::fs::remove_file(p);
                }
                if let Some(sd) = p
                    .parent()
                    .filter(|d| d.to_string_lossy().contains(".ffq-staging"))
                {
                    let _ = std::fs::remove_dir_all(sd);
                }
            }
            if let Some(ref it) = intent {
                let _ = sched
                    .db
                    .update_publish_intent_state(&it.intent_id, "discarded", None);
            }
            job.status = JobStatus::Listed;
            job.staged_path = None;
            job.staged_bytes = None;
            job.output_bytes = None;
            job.error_stage = None;
            job.error_message = None;
            job.status_reason = Some("Staged output discarded; ready to re-encode".to_string());
            job.updated_at = Utc::now().timestamp();
            sched.db.upsert_job(&job)?;
            Ok(job)
        }
        other => Err(format!("Unknown resolution action: {other}")),
    }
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
        let job = execute_single_job_resolution(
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

#[derive(Debug, Clone, serde::Serialize)]
pub struct BatchResolveItemResult {
    pub job_id: String,
    pub ok: bool,
    pub destination_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BatchResolveResult {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub results: Vec<BatchResolveItemResult>,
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
                    if custom_tmpl.is_some() || custom_regex_find.is_some() || target_dir.is_some() {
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

            match execute_single_job_resolution(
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
            let Some(mut job) = sched.db.get_job(&jid)? else {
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

            let res: Result<String, String> = (|| {
                if job.cleanup_outcome == CleanupOutcome::Trashed {
                    return Err("Original was already deleted/trashed; cannot switch back.".to_string());
                }
                let src_p = Path::new(&job.source_path);
                let dst_p = Path::new(&job.destination_path);
                if !src_p.is_file() {
                    return Err("Original source file is missing on disk; keeping encoded file safely.".to_string());
                }
                if src_p == dst_p {
                    return Err("Original and destination paths are identical; refusing to remove file.".to_string());
                }
                if let (Ok(sc), Ok(dc)) = (src_p.canonicalize(), dst_p.canonicalize()) {
                    if sc == dc {
                        return Err("Original and destination resolve to the same file; keeping file safely.".to_string());
                    }
                }
                if dst_p.is_file() {
                    if let (Ok(sfp), Ok(dfp)) = (
                        crate::platform::capture_file_identity(src_p),
                        crate::platform::capture_file_identity(dst_p),
                    ) {
                        if sfp.file_id == dfp.file_id && sfp.volume_id == dfp.volume_id {
                            return Err("Original and encoded file share the same file identity (hardlink/alias); keeping file safely.".to_string());
                        }
                    }
                    std::fs::remove_file(dst_p).map_err(|e| {
                        format!("Failed removing encoded output {}: {e}", dst_p.display())
                    })?;
                }
                job.status = JobStatus::BelowSavingsTarget;
                job.cleanup_outcome = CleanupOutcome::Declined;
                job.cleanup_error = None;
                job.status_reason = Some("Switched back to original · encoded output removed".to_string());
                job.updated_at = Utc::now().timestamp();
                sched.db.upsert_job(&job)?;
                Ok("Kept original & removed encoded output".to_string())
            })();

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
                apply_vibrancy(&window, NSVisualEffectMaterial::UnderWindowBackground, None, None)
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
                apply_vibrancy(&window, NSVisualEffectMaterial::UnderWindowBackground, None, None)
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
    Some(tauri::image::Image::new_owned(rgba.into_raw(), width, height))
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

        let _ = window.run_on_main_thread(move || {
            unsafe {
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
            }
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
        let (items, total_count, total_bytes) = db.list_jobs_for_queue_page(
            &queue_id,
            &sort_col,
            desc,
            search.as_deref(),
            off,
            lim,
        )?;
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

#[tauri::command]
pub async fn rescan_tab_folders(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    queue_id: String,
    root_path: Option<String>,
) -> Result<RescanDeltaReport, String> {
    let db = state.scheduler.db.clone();
    let qid_clone = queue_id.clone();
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

        let mut existing_by_path: HashMap<String, JobRecord> = HashMap::with_capacity(existing_jobs.len());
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

        for root in &dedup_roots {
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
                let dir_mtime_ns = dir_meta
                    .modified()
                    .map(system_time_to_nanos)
                    .unwrap_or(0);
                next_dir_mtimes.insert(dir_str.clone(), dir_mtime_ns);
                dirs_checked += 1;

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
                            if !name.starts_with('.') && name != "node_modules" && name != "$RECYCLE.BIN" {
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
                        if !name.starts_with('.') && name != "node_modules" && name != "$RECYCLE.BIN" {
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
                        if existing.input_bytes == file_size && (prev_mtime == 0 || prev_mtime == file_mtime_ns) {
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
                        let dest_vol_id = disk_space_for_path(final_dest.parent().unwrap_or(&dest_root))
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

    if report.added_count > 0 || report.updated_count > 0 || report.removed_count > 0 {
        let _ = app.emit("snapshot-changed", ());
    }
    Ok(report)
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
        let mut all_map: HashMap<String, Vec<TabDedupeGroup>> = db.get_workspace_json("ws_tab_dedupe_groups")?;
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
        let mut all_map: HashMap<String, Vec<TabDedupeGroup>> = db.get_workspace_json("ws_tab_dedupe_groups")?;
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

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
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
            if now.duration_since(modified).map(|d| d.as_secs() > 600).unwrap_or(false) {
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
        let ts = state.scheduler.tool_status.lock().map_err(|e| e.to_string())?;
        ts.capabilities
            .as_ref()
            .map(|c| PathBuf::from(&c.ffmpeg_path))
            .ok_or_else(|| "FFmpeg is not configured.".to_string())?
    };
    let preview_dir = state.scheduler.previews.preview_dir.clone();

    tokio::task::spawn_blocking(move || -> Result<InlinePreviewResult, String> {
        let meta = std::fs::metadata(&source_path)
            .map_err(|e| format!("Cannot read source metadata: {e}"))?;
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key_input = format!(
            "{}|{}|{}|v1_480p",
            source_path.to_string_lossy(),
            meta.len(),
            mtime_secs
        );
        let hash = fnv1a_64(key_input.as_bytes());
        let cache_dir = preview_dir.join("inline_cache");
        std::fs::create_dir_all(&cache_dir)
            .map_err(|e| format!("Cannot create inline preview cache dir: {e}"))?;

        let fname = format!("preview_{hash:016x}_480p.mp4");
        let final_path = cache_dir.join(&fname);
        let rel_path = format!("inline_cache/{fname}");

        if let Ok(existing) = std::fs::metadata(&final_path) {
            if existing.is_file() && existing.len() > 1024 {
                return Ok(InlinePreviewResult {
                    rel_path,
                    size_bytes: existing.len(),
                    cached: true,
                });
            }
        }

        let tmp_path = cache_dir.join(format!("preview_{hash:016x}_{}.tmp.mp4", Uuid::new_v4()));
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

        // Keep inline preview cache compact (250 MiB LRU cap)
        prune_inline_preview_cache(&cache_dir, &final_path, 250 * 1024 * 1024);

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

fn is_image_source_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif" | "tif" | "tiff" | "heic" | "heif")
    )
}

fn prune_poster_cache(cache_dir: &Path, keep_file: &Path, max_total_bytes: u64) {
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
        if name.ends_with(".tmp.jpg") {
            if now.duration_since(modified).map(|d| d.as_secs() > 300).unwrap_or(false) {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        if !name.ends_with(".jpg") {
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

static PRIORITY_POSTER_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PRIORITY_POSTER_ACTIVE: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
const POSTER_PREEMPTED_ERR: &str = "__POSTER_PREEMPTED__";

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
}

fn poster_cache_target(
    preview_dir: &Path,
    source_path: &Path,
) -> Result<(PathBuf, PathBuf, String, u64), String> {
    let meta = std::fs::metadata(source_path)
        .map_err(|e| format!("Cannot read source metadata: {e}"))?;
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key_input = format!(
        "{}|{}|{}|poster_480w_v1",
        source_path.to_string_lossy(),
        meta.len(),
        mtime_secs
    );
    let hash = fnv1a_64(key_input.as_bytes());
    let cache_dir = preview_dir.join("posters");
    let fname = format!("poster_{hash:016x}.jpg");
    let final_path = cache_dir.join(&fname);
    let rel_path = format!("posters/{fname}");
    Ok((cache_dir, final_path, rel_path, hash))
}

fn try_get_cached_poster(preview_dir: &Path, job: &JobRecord) -> Option<InlinePreviewResult> {
    if job.source_path.starts_with("mock://") {
        return None;
    }
    let source_path = PathBuf::from(&job.source_path);
    if !source_path.is_file() || is_image_source_path(&source_path) {
        return None;
    }
    let (_, final_path, rel_path, _) = poster_cache_target(preview_dir, &source_path).ok()?;
    let existing = std::fs::metadata(&final_path).ok()?;
    if existing.is_file() && existing.len() >= 256 {
        return Some(InlinePreviewResult {
            rel_path,
            size_bytes: existing.len(),
            cached: true,
        });
    }
    None
}

fn extract_poster_jpeg_ffmpeg(
    ffmpeg_path: &Path,
    source_path: &Path,
    out_path: &Path,
    seek_secs: f64,
    should_cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if should_cancel() {
        return Err(POSTER_PREEMPTED_ERR.to_string());
    }
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-v".into(),
        "error".into(),
        "-y".into(),
    ];
    if seek_secs > 0.05 {
        args.push("-ss".into());
        args.push(format!("{seek_secs:.2}"));
    }
    args.extend([
        "-i".into(),
        source_path.to_string_lossy().to_string(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        "scale='min(480,iw)':-2,format=yuvj420p".into(),
        "-q:v".into(),
        "5".into(),
        out_path.to_string_lossy().to_string(),
    ]);

    let mut cmd = std::process::Command::new(ffmpeg_path);
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed launching FFmpeg for poster: {e}"))?;

    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if should_cancel() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(POSTER_PREEMPTED_ERR.to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Failed waiting for FFmpeg poster: {e}"));
            }
        }
    };

    if !status.success() {
        let mut stderr_buf = String::new();
        if let Some(mut se) = child.stderr.take() {
            use std::io::Read;
            let _ = se.read_to_string(&mut stderr_buf);
        }
        let tail = stderr_buf
            .lines()
            .rev()
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(if tail.is_empty() {
            "FFmpeg poster extraction failed.".to_string()
        } else {
            tail
        });
    }
    let len = std::fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);
    if len < 256 {
        return Err("Extracted poster image was empty.".to_string());
    }
    Ok(())
}

fn ensure_job_poster_cached(
    ffmpeg_path: &Path,
    preview_dir: &Path,
    job: &JobRecord,
    prune_cache: bool,
    should_cancel: &dyn Fn() -> bool,
) -> Result<InlinePreviewResult, String> {
    if job.source_path.starts_with("mock://") {
        return Err("Mock media has no poster image.".to_string());
    }
    let source_path = PathBuf::from(&job.source_path);
    if !source_path.is_file() {
        return Err("Source media file does not exist on disk.".to_string());
    }
    if is_image_source_path(&source_path) {
        return Err("Source file is already an image.".to_string());
    }

    let (cache_dir, final_path, rel_path, hash) = poster_cache_target(preview_dir, &source_path)?;
    std::fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("Cannot create poster cache dir: {e}"))?;

    if let Ok(existing) = std::fs::metadata(&final_path) {
        if existing.is_file() && existing.len() >= 256 {
            return Ok(InlinePreviewResult {
                rel_path,
                size_bytes: existing.len(),
                cached: true,
            });
        }
    }

    if should_cancel() {
        return Err(POSTER_PREEMPTED_ERR.to_string());
    }

    let duration = job
        .probe
        .as_ref()
        .and_then(|p| p.format.duration_secs)
        .unwrap_or(0.0);
    let seek_secs = if duration > 10.0 {
        (duration * 0.15).min(30.0)
    } else if duration > 2.0 {
        duration * 0.25
    } else {
        0.0
    };

    let tmp_path = cache_dir.join(format!("poster_{hash:016x}_{}.tmp.jpg", Uuid::new_v4()));
    let res = extract_poster_jpeg_ffmpeg(ffmpeg_path, &source_path, &tmp_path, seek_secs, should_cancel)
        .or_else(|err| {
            if err == POSTER_PREEMPTED_ERR {
                return Err(err);
            }
            if seek_secs > 0.05 {
                let _ = std::fs::remove_file(&tmp_path);
                extract_poster_jpeg_ffmpeg(ffmpeg_path, &source_path, &tmp_path, 0.0, should_cancel)
            } else {
                Err(err)
            }
        });
    if let Err(err) = res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    let size_bytes = std::fs::metadata(&tmp_path).map(|m| m.len()).unwrap_or(0);
    if let Err(e) = std::fs::rename(&tmp_path, &final_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Failed finalizing poster image: {e}"));
    }

    if prune_cache {
        prune_poster_cache(&cache_dir, &final_path, 150 * 1024 * 1024);
    }

    Ok(InlinePreviewResult {
        rel_path,
        size_bytes,
        cached: false,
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
    let job = state
        .scheduler
        .db
        .get_job(&job_id)?
        .ok_or_else(|| "Video job not found.".to_string())?;
    let preview_dir = state.scheduler.previews.preview_dir.clone();

    if let Some(cached) = try_get_cached_poster(&preview_dir, &job) {
        return Ok(cached);
    }

    let ffmpeg_path = {
        let ts = state.scheduler.tool_status.lock().map_err(|e| e.to_string())?;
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
        ensure_job_poster_cached(&ffmpeg_path, &preview_dir, &job, true, &should_cancel)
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
    let ffmpeg_opt = {
        let ts = state.scheduler.tool_status.lock().map_err(|e| e.to_string())?;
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
    let sched = state.scheduler.clone();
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
        let mut last_emit = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .unwrap_or_else(std::time::Instant::now);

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
            // Yield whenever a clicked preview or an active encode needs disk/CPU
            while PRIORITY_POSTER_ACTIVE.load(Ordering::Relaxed) > 0 || is_encode_active() {
                if ACTIVE_POSTER_WARM_GEN.load(Ordering::Relaxed) != gen {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(120));
            }

            if try_get_cached_poster(&preview_dir, &job).is_some() {
                done_count += 1;
                continue;
            }

            let fname = Path::new(&job.source_path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| job.source_rel_path.clone());

            if !guard.emitted || last_emit.elapsed() >= std::time::Duration::from_millis(180) {
                guard.emitted = true;
                let _ = app.emit(
                    "poster_warm_progress",
                    PosterWarmProgress {
                        queue_id: queue_id.clone(),
                        done: done_count,
                        total: count,
                        current_file: fname,
                        active: true,
                    },
                );
                last_emit = std::time::Instant::now();
            }

            let should_prune = extracted_count > 0 && extracted_count % 40 == 0;
            let should_cancel = || {
                ACTIVE_POSTER_WARM_GEN.load(Ordering::Relaxed) != gen
                    || PRIORITY_POSTER_ACTIVE.load(Ordering::Relaxed) > 0
                    || is_encode_active()
            };
            match ensure_job_poster_cached(&ffmpeg_path, &preview_dir, &job, should_prune, &should_cancel) {
                Ok(res) => {
                    done_count += 1;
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
                Err(_) => {
                    done_count += 1;
                }
            }
        }
    });

    Ok(count)
}



