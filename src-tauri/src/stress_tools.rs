use crate::commands::AppState;
use crate::models::{
    CleanupPolicy, CompatOverrides, DispositionInfo, EncodeRecipe, ErrorPolicy, FormatInfo,
    JobRecord, JobStatus, OutputConfig, OutputMode, ProbeResult, ProcessPriority, QueueTab,
    ReplaceBehavior, SourceFingerprint, StreamInfo, TabType, TabWorkspaceMeta, CleanupOutcome,
};
use chrono::Utc;
use std::collections::HashMap;
use tauri::State;
use uuid::Uuid;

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
            let qid_prefix: String = q.id.chars().take(8).collect();
            JobRecord {
                id: format!("mock-{}-{:06}", qid_prefix, pos),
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
                    sampled_blake3: None,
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
                original_probe: None,
                original_source_path: None,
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
