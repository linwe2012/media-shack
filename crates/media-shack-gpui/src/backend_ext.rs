use crate::backend::Backend;
use chrono::Utc;
use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use media_shack_core::analysis::{
    clear_analysis_cache, detect_black_and_frozen_frames, evict_cache_to_budget, get_cache_stats,
    BlackFrozenReport, CacheStats,
};
use media_shack_core::catalog::{
    add_library_root, ensure_path_in_catalog, get_asset_detail, get_catalog_stats,
    list_library_roots, load_entries_by_file_keys, normalize_display_path, query_catalog,
    refresh_catalog_volumes, remove_library_root, scan_library_root, update_asset_metadata_fields,
    AssetDetail, CatalogFilter, CatalogPage, CatalogStats, LibraryRoot, VolumeRecord,
};
use media_shack_core::cleanup::{
    build_cleanup_candidates, build_cleanup_candidates_for_jobs, execute_guarded_trash_plan,
    preview_guarded_trash,
};
use media_shack_core::duplicates::{
    compute_file_hashes, compute_frame_phash_dhash, dismiss_similarity_edge,
    get_perceptual_match_threshold, list_duplicate_groups, merge_tags_from_copies,
    set_perceptual_match_threshold, DuplicateGroup, DuplicateProgressCb, DuplicateScanSummary,
};
use media_shack_core::integrity::{
    create_par2_parity_if_available, export_checksum_manifest_file, list_integrity_history,
    verify_file_integrity, IntegrityCheckRecord,
};
use media_shack_core::intelligence::{
    dismiss_tag_suggestion, download_face_models, download_vision_model, exclude_face_observation,
    generate_llm_organization_proposal, get_creator_aliases, get_face_engine_status,
    get_llm_config, get_vision_engine_status, index_semantic_embeddings, is_face_grouping_enabled,
    label_face_group, list_face_groups, list_face_observations, list_ocr_detections,
    merge_face_groups, purge_all_biometric_data, review_ocr_detections_batch,
    run_face_grouping_for_files, run_ocr_and_watermark_analysis, save_creator_alias,
    save_llm_config, semantic_media_search, set_face_engine_mode, set_face_grouping_enabled,
    set_vision_engine_mode, split_face_observation, suggest_tags_from_user_history,
    FaceEngineStatus, FaceGroupRecord, FaceObservationRecord, LlmConfig, LlmOrganizationProposal,
    OcrDetectionRecord, SemanticSearchHit, TagSuggestionRecord, VisionEngineStatus,
};
use media_shack_core::metadata_interop::{
    export_sidecars_for_file, sync_os_tags_for_file, ConflictPolicy, MetadataSyncReport,
};
use media_shack_core::models::*;
use media_shack_core::organize::{
    add_tag_alias, assign_tags_bulk, delete_collection, evaluate_collection,
    execute_batch_plan_by_id, execute_tab_move_by_tag_plan, list_collections,
    list_operation_history, list_tags, merge_tags, preview_batch_move_or_copy,
    preview_batch_rename, preview_tab_move_by_tag, save_collection,
    tab_get_organize_overview_in_db, tab_untag_resource_in_db, undo_operation, BatchOpExecResult,
    CollectionRecord, FileOpPreviewResult, OperationHistoryRecord, RenameOptions, TagRecord,
};
use media_shack_core::planner::{
    build_track_plan, probe_file, resolve_destination_path_with_config,
};
use media_shack_core::platform::{
    capture_file_identity, disk_space_for_path, reveal_in_file_manager,
};
use media_shack_core::preview::compute_frame_delta_jpeg;
use media_shack_core::queue_ops::{
    batch_resolve_staged_publish_in_scheduler, build_staged_output_info,
    check_queue_preflight_in_db, delete_job_outputs_in_scheduler, dequeue_jobs_in_db,
    dequeue_jobs_with_cleanup_in_db, enqueue_jobs_in_db, execute_single_job_resolution,
    replace_original_with_completed_output_in_db, retry_job_with_preset_in_scheduler,
    retry_jobs_in_scheduler, retry_jobs_tolerant_in_scheduler,
    revert_jobs_to_original_in_scheduler, start_all_ready_queues_in_scheduler,
    trash_selected_originals_in_scheduler, update_pending_job_in_scheduler, BatchResolveResult,
    PendingJobPatch, StartQueueResponse,
};
use media_shack_core::recovery::{self, RecoveryOptions};
use media_shack_core::scheduler::PendingSampleRequest;
use media_shack_core::tasks::{ResourceBudgets, TaskRecord};
use media_shack_core::updater::{
    open_github_url, prepare_and_launch_self_update, UpdateCheckResult, UpdateDownloadProgress,
    UpdateDownloadResult,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrganizeOpKind {
    TabDuplicates,
    Watermarks,
    TagSuggestions,
    Faces,
    CatalogDuplicates,
}

#[derive(Debug, Clone)]
pub struct LiveExtractedTag {
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct LiveFeedEntry {
    pub filename: String,
    pub tags: Vec<LiveExtractedTag>,
    pub from_cache: bool,
}

#[derive(Debug, Clone)]
pub struct OrganizeOpProgress {
    pub kind: OrganizeOpKind,
    pub label: String,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub pct: Option<f64>,
    pub current_file: String,
    pub paused: bool,
    pub started_at: std::time::Instant,
    pub completed_items: usize,
    pub active_elapsed_secs: f64,
    pub live_feed: Vec<LiveFeedEntry>,
    pub items_completed_rev: u64,
    pub cached_count: usize,
}

impl OrganizeOpProgress {
    pub fn initial(
        kind: OrganizeOpKind,
        label: impl Into<String>,
        phase: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            label: label.into(),
            phase: phase.into(),
            done: 0,
            total: 0,
            pct: Some(2.0),
            current_file: String::new(),
            paused: false,
            started_at: std::time::Instant::now(),
            completed_items: 0,
            active_elapsed_secs: 0.0,
            live_feed: Vec::new(),
            items_completed_rev: 0,
            cached_count: 0,
        }
    }
}

fn update_org_progress(
    prog: &Option<Arc<Mutex<OrganizeOpProgress>>>,
    phase: impl Into<String>,
    done: usize,
    total: usize,
    pct: Option<f64>,
    current_file: impl Into<String>,
) {
    if let Some(p) = prog {
        if let Ok(mut g) = p.lock() {
            g.phase = phase.into();
            g.done = done;
            g.total = total;
            g.pct = pct.map(|v| v.clamp(0.0, 100.0));
            g.current_file = current_file.into();
        }
    }
}

pub type BatchJobOutcomes = Vec<(String, Result<String, String>)>;

#[derive(Debug, Clone)]
pub struct DecodedComparisonFrames {
    pub info: Option<LivePreviewInfo>,
    pub matched_ts_secs: Option<f64>,
    pub orig_bgra: Option<Arc<RgbaImage>>,
    pub enc_bgra: Option<Arc<RgbaImage>>,
    pub orig_image: Option<Arc<RenderImage>>,
    pub enc_image: Option<Arc<RenderImage>>,
    pub delta_image: Option<Arc<RenderImage>>,
    pub mae_pct: Option<f64>,
    pub psnr_db: Option<f64>,
}

impl DecodedComparisonFrames {
    /// Recomputes the delta visualization image in memory from cached BGRA frames
    /// without re-decoding video (instant response for gain or RGB/Heatmap switches).
    pub fn recompute_delta(&mut self, gain: f64, viz_mode: crate::mpv_player::DeltaVizMode) {
        if let (Some(orig), Some(enc)) = (self.orig_bgra.as_ref(), self.enc_bgra.as_ref()) {
            let (d_img, mae, psnr) =
                crate::mpv_player::compute_frame_delta_bgra(orig, enc, gain, viz_mode);
            self.delta_image = Some(d_img);
            self.mae_pct = Some(mae);
            self.psnr_db = Some(psnr);
        }
    }
}

#[derive(Debug, Clone)]
pub struct JobComparisonAvailability {
    pub job_id: String,
    pub is_encoding: bool,
    pub source_path: String,
    pub encoded_path: Option<String>,
    pub original_available: bool,
    pub encoded_available: bool,
    pub can_compare: bool,
    pub duration_secs: f64,
    pub reason: Option<String>,
}

/// Decodes JPEG/PNG bytes into a BGRA `RgbaImage` matching GPUI `RenderImage` pixel order.
pub fn decode_image_bytes_to_bgra(bytes: &[u8]) -> Option<RgbaImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let mut rgba: RgbaImage = img.to_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(rgba)
}

/// Decodes JPEG/PNG bytes into a GPUI BGRA `RenderImage`.
pub fn decode_image_bytes_to_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let bgra = decode_image_bytes_to_bgra(bytes)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(bgra)])))
}

fn decode_data_url_to_bgra(data_url: &str) -> Option<RgbaImage> {
    let b64 = data_url.split_once("base64,")?.1;
    let bytes = decode_base64_str(b64).ok()?;
    decode_image_bytes_to_bgra(&bytes)
}

fn decode_data_url_to_render_image(data_url: &str) -> Option<Arc<RenderImage>> {
    let bgra = decode_data_url_to_bgra(data_url)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(bgra)])))
}

fn build_frames_from_live_bundle(
    b: LiveComparisonBundle,
    include_delta: bool,
    delta_gain: f64,
    viz_mode: crate::mpv_player::DeltaVizMode,
) -> DecodedComparisonFrames {
    let orig_bgra = b.orig_data_url.as_deref().and_then(decode_data_url_to_bgra).map(Arc::new);
    let enc_bgra = b.enc_data_url.as_deref().and_then(decode_data_url_to_bgra).map(Arc::new);
    let orig_image = orig_bgra
        .as_ref()
        .map(|img| crate::mpv_player::render_image_from_bgra((**img).clone()));
    let enc_image = enc_bgra
        .as_ref()
        .map(|img| crate::mpv_player::render_image_from_bgra((**img).clone()));
    let (delta_image, mae_pct, psnr_db) = if include_delta {
        if let (Some(orig), Some(enc)) = (orig_bgra.as_ref(), enc_bgra.as_ref()) {
            let (d_img, mae, psnr) =
                crate::mpv_player::compute_frame_delta_bgra(orig, enc, delta_gain, viz_mode);
            (Some(d_img), Some(mae), Some(psnr))
        } else {
            (
                b.delta_data_url
                    .as_deref()
                    .and_then(decode_data_url_to_render_image),
                b.mae_pct,
                b.psnr_db,
            )
        }
    } else {
        (None, b.mae_pct, b.psnr_db)
    };
    DecodedComparisonFrames {
        info: b.info,
        matched_ts_secs: b.matched_ts_secs,
        orig_bgra,
        enc_bgra,
        orig_image,
        enc_image,
        delta_image,
        mae_pct,
        psnr_db,
    }
}

fn decode_base64_str(input: &str) -> Result<Vec<u8>, ()> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(()),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

impl Backend {
    fn tool_paths(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        self.scheduler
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
            .unwrap_or((None, None))
    }

    // =========================================================================
    // Phase 1: Queue, Tabs, Presets, Profiles, Filters, Preflight & Staging
    // =========================================================================

    pub fn rename_queue_tab(&self, queue_id: &str, name: &str) -> Result<(), String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Tab name cannot be empty.".to_string());
        }
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        q.name = trimmed.to_string();
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn get_ui_filters(&self) -> Result<serde_json::Value, String> {
        self.scheduler.db.get_workspace_json("ws_ui_filters")
    }

    pub fn save_ui_filters(&self, section: &str, value: serde_json::Value) -> Result<(), String> {
        let mut all: serde_json::Map<String, serde_json::Value> =
            self.scheduler.db.get_workspace_json("ws_ui_filters")?;
        all.insert(section.to_string(), value);
        self.scheduler
            .db
            .set_workspace_json("ws_ui_filters", &serde_json::Value::Object(all))
    }

    pub fn enqueue_jobs(
        &self,
        queue_id: &str,
        job_ids: &[String],
        consent_confirmed: Option<bool>,
    ) -> Result<StartQueueResponse, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let (_, ffprobe_opt) = self.tool_paths();
        let (resp, updated_ids) = enqueue_jobs_in_db(
            &self.scheduler.db,
            ffprobe_opt.as_ref(),
            queue_id,
            job_ids,
            consent_confirmed,
        )?;
        for id in &updated_ids {
            self.scheduler.previews.mark_sample_stale_if_matching(id);
        }
        if resp.started {
            self.scheduler.wake_scheduler();
            self.scheduler.emit_snapshot_changed();
        }
        Ok(resp)
    }

    pub fn dequeue_jobs(&self, job_ids: &[String]) -> Result<usize, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let removed = dequeue_jobs_in_db(&self.scheduler.db, job_ids)?;
        self.scheduler.emit_snapshot_changed();
        Ok(removed)
    }

    /// Computes external/network drive availability directly from already-loaded row summaries
    /// without re-querying SQLite or cloning 100k path vectors.
    pub fn check_rows_drive_status(
        rows: &[crate::db::JobRowSummary],
    ) -> media_shack_core::platform::TabDriveStatus {
        media_shack_core::platform::check_paths_drive_status_iter(
            rows.iter().map(|r| r.source_path.as_str()),
        )
    }

    pub fn check_tab_drive_status(
        &self,
        queue_id: &str,
    ) -> Result<media_shack_core::platform::TabDriveStatus, String> {
        let rows = self.scheduler.db.list_job_rows_for_queue(queue_id)?;
        Ok(Self::check_rows_drive_status(&rows))
    }

    pub fn start_all_ready_queues(
        &self,
        consent_confirmed: Option<bool>,
    ) -> Result<StartQueueResponse, String> {
        start_all_ready_queues_in_scheduler(&self.scheduler, consent_confirmed)
    }

    pub fn reorder_jobs(&self, queue_id: &str, ordered_job_ids: &[String]) -> Result<(), String> {
        self.scheduler.db.reorder_jobs(queue_id, ordered_job_ids)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn remove_pending_jobs(&self, job_ids: &[String]) -> Result<usize, String> {
        let mut removed = 0usize;
        for jid in job_ids {
            if let Some(job) = self.scheduler.db.get_job(jid)? {
                if !matches!(
                    job.status,
                    JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                ) {
                    self.scheduler.db.delete_job(jid)?;
                    removed += 1;
                }
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok(removed)
    }

    pub fn retry_jobs(&self, job_ids: &[String]) -> Result<usize, String> {
        retry_jobs_in_scheduler(&self.scheduler, job_ids)
    }

    pub fn retry_jobs_tolerant(&self, job_ids: &[String]) -> Result<usize, String> {
        retry_jobs_tolerant_in_scheduler(&self.scheduler, job_ids)
    }

    pub fn retry_job_with_preset(
        &self,
        job_id: &str,
        preset_id: &str,
        preset_kind: Option<&str>,
    ) -> Result<JobRecord, String> {
        retry_job_with_preset_in_scheduler(&self.scheduler, job_id, preset_id, preset_kind)
    }

    pub fn update_pending_job(
        &self,
        job_id: &str,
        patch: PendingJobPatch,
    ) -> Result<JobRecord, String> {
        update_pending_job_in_scheduler(&self.scheduler, job_id, patch)
    }

    pub fn save_named_preset(
        &self,
        name: &str,
        recipe: &EncodeRecipe,
    ) -> Result<NamedPreset, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Preset name cannot be empty.".to_string());
        }
        let p = self.scheduler.db.save_named_preset(trimmed, recipe)?;
        self.scheduler.emit_snapshot_changed();
        Ok(p)
    }

    pub fn delete_named_preset(&self, id: &str) -> Result<(), String> {
        self.scheduler.db.delete_named_preset(id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn save_profile_from_queue(
        &self,
        queue_id: &str,
        name: &str,
        existing_profile_id: Option<&str>,
    ) -> Result<Profile, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Profile name cannot be empty.".to_string());
        }
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let now = Utc::now().timestamp();
        let existing = existing_profile_id.and_then(|pid| {
            self.scheduler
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
            name: trimmed.to_string(),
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

        self.scheduler.db.save_profile(&profile)?;
        q.profile_id = Some(profile.id.clone());
        q.profile_name = Some(profile.name.clone());
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(profile)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<(), String> {
        self.scheduler.db.delete_profile(profile_id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn check_queue_preflight(
        &self,
        queue_id: &str,
        output_config_override: Option<OutputConfig>,
        destination_root_override: Option<String>,
    ) -> Result<QueuePreflightReport, String> {
        check_queue_preflight_in_db(
            &self.scheduler.db,
            queue_id,
            output_config_override,
            destination_root_override,
        )
    }

    pub fn get_staged_output_info(&self, job_id: &str) -> Result<StagedOutputInfo, String> {
        build_staged_output_info(&self.scheduler.db, job_id)
    }

    pub fn resolve_staged_publish(
        &self,
        job_id: &str,
        action: &str,
        target_path: Option<&str>,
        keep_original_backup: bool,
    ) -> Result<JobRecord, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let job = execute_single_job_resolution(
            &self.scheduler,
            job_id,
            action,
            target_path,
            keep_original_backup,
        )?;
        self.scheduler.emit_snapshot_changed();
        Ok(job)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn batch_resolve_staged_publish(
        &self,
        job_ids: &[String],
        action: &str,
        target_dir: Option<&str>,
        path_template: Option<&str>,
        regex_find: Option<&str>,
        regex_replace: Option<&str>,
        keep_original_backup: bool,
    ) -> Result<BatchResolveResult, String> {
        batch_resolve_staged_publish_in_scheduler(
            &self.scheduler,
            job_ids,
            action,
            target_dir,
            path_template,
            regex_find,
            regex_replace,
            keep_original_backup,
        )
    }

    pub fn replace_original_with_completed_output(
        &self,
        job_id: &str,
    ) -> Result<JobRecord, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let job = replace_original_with_completed_output_in_db(&self.scheduler.db, job_id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(job)
    }

    pub fn trash_selected_originals(
        &self,
        job_ids: &[String],
        allow_permanent_delete: bool,
    ) -> Result<BatchJobOutcomes, String> {
        trash_selected_originals_in_scheduler(&self.scheduler, job_ids, allow_permanent_delete)
    }

    pub fn revert_jobs_to_original(&self, job_ids: &[String]) -> Result<BatchJobOutcomes, String> {
        revert_jobs_to_original_in_scheduler(&self.scheduler, job_ids)
    }

    pub fn delete_job_outputs(
        &self,
        job_ids: &[String],
        move_to_trash: bool,
    ) -> Result<BatchJobOutcomes, String> {
        delete_job_outputs_in_scheduler(&self.scheduler, job_ids, move_to_trash)
    }

    pub fn dequeue_jobs_with_cleanup(
        &self,
        job_ids: &[String],
        delete_outputs: Option<bool>,
    ) -> Result<usize, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let removed = dequeue_jobs_with_cleanup_in_db(&self.scheduler.db, job_ids, delete_outputs)?;
        self.scheduler.emit_snapshot_changed();
        Ok(removed)
    }

    pub fn get_cleanup_candidates(&self, queue_id: &str) -> Result<Vec<CleanupCandidate>, String> {
        build_cleanup_candidates(&self.scheduler.db, queue_id)
    }

    pub fn get_cleanup_candidates_for_jobs(
        &self,
        queue_id: &str,
        selected_job_ids: Option<&[String]>,
    ) -> Result<Vec<CleanupCandidate>, String> {
        build_cleanup_candidates_for_jobs(&self.scheduler.db, queue_id, selected_job_ids)
    }

    pub fn locate_ffmpeg_tools(
        &self,
        ffmpeg_path: Option<&str>,
        ffprobe_path: Option<&str>,
        tools_dir: Option<&str>,
    ) -> Result<ToolStatus, String> {
        media_shack_core::tools::apply_tool_location_settings(
            &self.scheduler.db,
            ffmpeg_path,
            ffprobe_path,
            tools_dir,
            false,
        )?;
        let ts = self.scheduler.refresh_tools(true);
        self.scheduler.emit_snapshot_changed();
        Ok(ts)
    }

    pub fn reset_ffmpeg_tools_to_auto(&self) -> Result<ToolStatus, String> {
        media_shack_core::tools::apply_tool_location_settings(
            &self.scheduler.db,
            None,
            None,
            None,
            true,
        )?;
        let ts = self.scheduler.refresh_tools(true);
        self.scheduler.emit_snapshot_changed();
        Ok(ts)
    }

    pub fn set_volume_reserve(
        &self,
        volume_id: &str,
        mount_hint: &str,
        reserve_bytes: u64,
    ) -> Result<(), String> {
        self.scheduler
            .db
            .set_volume_reserve(volume_id, mount_hint, reserve_bytes)?;
        self.scheduler.recheck_volumes_and_resume();
        Ok(())
    }

    pub fn recheck_volumes(&self) {
        self.scheduler.recheck_volumes_and_resume();
    }

    pub fn reveal_output(&self, path: &str) -> Result<(), String> {
        reveal_in_file_manager(Path::new(path))
    }

    pub fn reveal_folder(&self, path: &str) -> Result<(), String> {
        let p = Path::new(path);
        let target = if p.is_file() {
            p.parent().unwrap_or(p)
        } else {
            p
        };
        reveal_in_file_manager(target)
    }

    pub fn reveal_staged_file(&self, job_id: &str) -> Result<(), String> {
        let info = self.get_staged_output_info(job_id)?;
        if let Some(ref sp) = info.staged_path {
            let p = Path::new(sp);
            if p.exists() {
                return reveal_in_file_manager(p);
            }
            if let Some(parent) = p.parent() {
                if parent.exists() {
                    return reveal_in_file_manager(parent);
                }
            }
        }
        Err("Staged file no longer exists on disk.".to_string())
    }

    pub fn open_external_url(&self, url: &str) -> Result<(), String> {
        open_github_url(url)
    }

    pub fn clear_hash_cache(&self) -> Result<usize, String> {
        self.scheduler.db.clear_hash_cache()
    }

    // =========================================================================
    // Phase 2: Sample Preview, Live Comparison & Storyboard Frames
    // =========================================================================

    pub fn request_sample_preview(
        &self,
        job_id: &str,
        start_secs: Option<f64>,
    ) -> Result<SamplePreviewState, String> {
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| "Job not found".to_string())?;
        let waiting_reason = if self.scheduler.has_active_encode() {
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
        if let Ok(mut st) = self.scheduler.previews.sample_state.lock() {
            *st = Some(pending_state.clone());
        }
        if let Ok(mut ps) = self.scheduler.pending_sample.lock() {
            *ps = Some(PendingSampleRequest {
                job_id: job_id.to_string(),
                start_secs,
            });
        }
        self.scheduler.wake_scheduler();
        self.scheduler.emit_snapshot_changed();
        Ok(pending_state)
    }

    pub fn get_sample_preview_state(&self) -> Option<SamplePreviewState> {
        self.scheduler
            .previews
            .sample_state
            .lock()
            .ok()
            .and_then(|s| s.clone())
    }

    fn live_encode_elapsed_secs(&self, job_id: &str) -> f64 {
        self.scheduler
            .active_progresses
            .lock()
            .ok()
            .and_then(|m| m.get(job_id).map(|p| p.out_time_secs))
            .or_else(|| {
                self.scheduler.active_progress.lock().ok().and_then(|ap| {
                    ap.as_ref()
                        .filter(|p| p.job_id == job_id)
                        .map(|p| p.out_time_secs)
                })
            })
            .unwrap_or(0.0)
    }

    pub fn release_compare_decoders(&self) {
        self.frame_grabber.release();
    }

    pub fn set_compare_pair_playing(&self, playing: bool) {
        self.frame_grabber.set_pair_playing(playing);
    }

    pub fn poll_compare_pair_playback(
        &self,
        full_resolution: bool,
        include_delta: bool,
        delta_gain: f64,
        viz_mode: crate::mpv_player::DeltaVizMode,
        force_render: bool,
    ) -> Result<Option<(DecodedComparisonFrames, f64, f64, bool)>, String> {
        let max_w = if full_resolution { 1280 } else { 640 };
        let poll = self.frame_grabber.poll_pair_playback(max_w, force_render)?;
        if !poll.ready {
            return Ok(None);
        }
        let (Some(orig_raw), Some(enc_raw)) = (poll.orig_bgra, poll.enc_bgra) else {
            return Ok(None);
        };
        let orig_arc = Arc::new(orig_raw);
        let enc_arc = Arc::new(enc_raw);
        let (delta_image, mae_pct, psnr_db) = if include_delta {
            let (d_img, mae, psnr) = crate::mpv_player::compute_frame_delta_bgra(
                &orig_arc,
                &enc_arc,
                delta_gain,
                viz_mode,
            );
            (Some(d_img), Some(mae), Some(psnr))
        } else {
            (None, None, None)
        };
        let frames = DecodedComparisonFrames {
            info: None,
            matched_ts_secs: Some(poll.time_pos),
            orig_image: Some(crate::mpv_player::render_image_from_bgra((*orig_arc).clone())),
            enc_image: Some(crate::mpv_player::render_image_from_bgra((*enc_arc).clone())),
            orig_bgra: Some(orig_arc),
            enc_bgra: Some(enc_arc),
            delta_image,
            mae_pct,
            psnr_db,
        };
        Ok(Some((frames, poll.time_pos, poll.duration, poll.eof)))
    }

    pub fn start_live_preview(&self, job_id: &str) -> Result<LivePreviewInfo, String> {
        let cur_time = self.live_encode_elapsed_secs(job_id);
        let (partial_opt, _, _) = self
            .scheduler
            .previews
            .active_encode_preview_sources(job_id);
        let is_mkv_staging = partial_opt
            .as_ref()
            .map(|(_, container)| *container == ContainerFormat::Mkv)
            .unwrap_or_else(|| {
                self.scheduler
                    .db
                    .get_job(job_id)
                    .ok()
                    .flatten()
                    .map(|j| j.recipe.container == ContainerFormat::Mkv)
                    .unwrap_or(false)
            });
        // Use libmpv_direct for MKV staging files; route active MP4 encodes to
        // PreviewManager's FIFO packet-buffer live preview path so MP4 works live too.
        if is_mkv_staging && self.frame_grabber.ensure_ready().is_ok() {
            self.scheduler.previews.stop_live_preview();
            let sid = self
                .gpui_live_session_seq
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            if let Ok(mut g) = self.gpui_live_state.lock() {
                *g = Some(crate::backend::GpuiLiveMpvState {
                    session_id: sid,
                    job_id: job_id.to_string(),
                    seek_target_secs: None,
                    frame_seq: 0,
                });
            }
            return Ok(LivePreviewInfo {
                job_id: job_id.to_string(),
                active: true,
                mode: "libmpv_direct".to_string(),
                media_time_secs: cur_time,
                encoded_secs: cur_time,
                seek_target_secs: None,
                waiting_first_frame: true,
                frame_seq: 0,
                worker_pid: None,
                limitation: None,
            });
        }
        // Clear any stale gpui_live_state before starting the FIFO/ffmpeg live preview path.
        if let Ok(mut g) = self.gpui_live_state.lock() {
            *g = None;
        }
        self.frame_grabber.release();
        let (ffmpeg_opt, _) = self.tool_paths();
        let ffmpeg_path = ffmpeg_opt.ok_or_else(|| "ffmpeg not configured".to_string())?;
        self.scheduler
            .previews
            .start_live_preview(ffmpeg_path, job_id.to_string(), cur_time);
        self.scheduler
            .previews
            .live_info
            .lock()
            .ok()
            .and_then(|l| l.clone())
            .ok_or_else(|| "Unable to start live preview".to_string())
    }

    pub fn current_live_session_id(&self) -> u64 {
        if let Ok(g) = self.gpui_live_state.lock() {
            if let Some(ref st) = *g {
                return st.session_id;
            }
        }
        self.scheduler.previews.current_live_session_id()
    }

    pub fn stop_live_preview_if_session(&self, session_id: u64) -> bool {
        let mut stopped_gpui = false;
        if session_id != 0 {
            if let Ok(mut g) = self.gpui_live_state.lock() {
                if g.as_ref().is_some_and(|s| s.session_id == session_id) {
                    *g = None;
                    stopped_gpui = true;
                }
            }
        }
        if stopped_gpui {
            self.frame_grabber.release();
        }
        self.scheduler
            .previews
            .stop_live_preview_if_session(session_id)
            || stopped_gpui
    }

    pub fn stop_live_preview(&self) {
        if let Ok(mut g) = self.gpui_live_state.lock() {
            *g = None;
        }
        self.frame_grabber.release();
        self.scheduler.previews.stop_live_preview();
    }

    fn capture_live_frame_via_libmpv(
        &self,
        state: crate::backend::GpuiLiveMpvState,
        target_override: Option<Option<f64>>,
        include_delta: bool,
        delta_gain: f64,
        viz_mode: crate::mpv_player::DeltaVizMode,
    ) -> DecodedComparisonFrames {
        let (partial_opt, orig_src_opt, buf_enc_ts) = self
            .scheduler
            .previews
            .active_encode_preview_sources(&state.job_id);
        let cur_enc_ts = self.live_encode_elapsed_secs(&state.job_id).max(buf_enc_ts);

        let Some((partial_path, _container)) = partial_opt else {
            return DecodedComparisonFrames {
                info: Some(LivePreviewInfo {
                    job_id: state.job_id,
                    active: false,
                    mode: "libmpv_direct".to_string(),
                    media_time_secs: cur_enc_ts,
                    encoded_secs: cur_enc_ts,
                    seek_target_secs: state.seek_target_secs,
                    waiting_first_frame: false,
                    frame_seq: state.frame_seq,
                    worker_pid: None,
                    limitation: None,
                }),
                matched_ts_secs: None,
                orig_bgra: None,
                enc_bgra: None,
                orig_image: None,
                enc_image: None,
                delta_image: None,
                mae_pct: None,
                psnr_db: None,
            };
        };

        let effective_seek = target_override.unwrap_or(state.seek_target_secs);
        let seek_ts = effective_seek
            .map(|t| t.clamp(0.0, cur_enc_ts.max(0.0)))
            .unwrap_or_else(|| (cur_enc_ts - 1.5).max(0.0));

        let enc_decoded = if partial_path.is_file() {
            self.frame_grabber
                .decode_live_enc_oneshot(&partial_path, seek_ts, 640)
                .or_else(|_| {
                    if effective_seek.is_none() && state.frame_seq == 0 && seek_ts > 0.5 {
                        self.frame_grabber
                            .decode_live_enc_oneshot(&partial_path, 0.0, 640)
                    } else {
                        Err("Waiting for first decodable frame".to_string())
                    }
                })
                .ok()
        } else {
            None
        };

        if let Some((enc_bgra, matched_ts)) = enc_decoded {
            let orig_bgra_opt = orig_src_opt
                .as_ref()
                .filter(|p| p.is_file())
                .and_then(|sp| {
                    self.frame_grabber
                        .decode_orig_keep_open(sp, matched_ts, 640)
                        .ok()
                })
                .map(|(img, _)| Arc::new(img));
            let enc_arc = Arc::new(enc_bgra);

            let (delta_image, mae_pct, psnr_db) = match (include_delta, orig_bgra_opt.as_ref()) {
                (true, Some(orig_bgra)) => {
                    let (d_img, mae, psnr) = crate::mpv_player::compute_frame_delta_bgra(
                        orig_bgra,
                        &enc_arc,
                        delta_gain,
                        viz_mode,
                    );
                    (Some(d_img), Some(mae), Some(psnr))
                }
                _ => (None, None, None),
            };

            let mut next_seq = state.frame_seq + 1;
            if let Ok(mut g) = self.gpui_live_state.lock() {
                if let Some(ref mut cur) = *g {
                    if cur.session_id == state.session_id {
                        cur.frame_seq += 1;
                        next_seq = cur.frame_seq;
                    }
                }
            }

            DecodedComparisonFrames {
                info: Some(LivePreviewInfo {
                    job_id: state.job_id,
                    active: true,
                    mode: "libmpv_direct".to_string(),
                    media_time_secs: matched_ts,
                    encoded_secs: cur_enc_ts.max(matched_ts),
                    seek_target_secs: effective_seek,
                    waiting_first_frame: false,
                    frame_seq: next_seq,
                    worker_pid: None,
                    limitation: None,
                }),
                matched_ts_secs: Some(matched_ts),
                orig_image: orig_bgra_opt
                    .as_ref()
                    .map(|img| crate::mpv_player::render_image_from_bgra((**img).clone())),
                enc_image: Some(crate::mpv_player::render_image_from_bgra((*enc_arc).clone())),
                orig_bgra: orig_bgra_opt,
                enc_bgra: Some(enc_arc),
                delta_image,
                mae_pct,
                psnr_db,
            }
        } else {
            DecodedComparisonFrames {
                info: Some(LivePreviewInfo {
                    job_id: state.job_id,
                    active: true,
                    mode: "libmpv_direct".to_string(),
                    media_time_secs: cur_enc_ts,
                    encoded_secs: cur_enc_ts,
                    seek_target_secs: effective_seek,
                    waiting_first_frame: true,
                    frame_seq: state.frame_seq,
                    worker_pid: None,
                    limitation: None,
                }),
                matched_ts_secs: None,
                orig_bgra: None,
                enc_bgra: None,
                orig_image: None,
                enc_image: None,
                delta_image: None,
                mae_pct: None,
                psnr_db: None,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn seek_live_preview_for_session(
        &self,
        job_id: &str,
        session_id: u64,
        request_id: u64,
        ts_secs: Option<f64>,
        include_delta: bool,
        delta_gain: f64,
        viz_mode: crate::mpv_player::DeltaVizMode,
    ) -> Result<DecodedComparisonFrames, String> {
        let gpui_state = self.gpui_live_state.lock().ok().and_then(|mut g| {
            if let Some(ref mut st) = *g {
                if session_id == 0 || st.session_id == session_id {
                    st.seek_target_secs = ts_secs.map(|t| t.max(0.0));
                    return Some(st.clone());
                }
            }
            None
        });
        if let Some(st) = gpui_state {
            return Ok(self.capture_live_frame_via_libmpv(
                st,
                Some(ts_secs.map(|t| t.max(0.0))),
                include_delta,
                delta_gain,
                viz_mode,
            ));
        }

        let (ffmpeg_opt, _) = self.tool_paths();
        let ffmpeg_path = ffmpeg_opt.ok_or_else(|| "ffmpeg not configured".to_string())?;
        let b = self.scheduler.previews.seek_live_preview_for_session(
            ffmpeg_path,
            job_id.to_string(),
            Some(session_id),
            Some(request_id),
            ts_secs,
            include_delta,
            delta_gain,
        )?;
        Ok(build_frames_from_live_bundle(b, include_delta, delta_gain, viz_mode))
    }

    pub fn get_live_comparison_bundle(
        &self,
        include_delta: bool,
        delta_gain: f64,
        viz_mode: crate::mpv_player::DeltaVizMode,
    ) -> DecodedComparisonFrames {
        let gpui_state = self.gpui_live_state.lock().ok().and_then(|g| g.clone());
        if let Some(st) = gpui_state {
            return self.capture_live_frame_via_libmpv(
                st,
                None,
                include_delta,
                delta_gain,
                viz_mode,
            );
        }

        let b = self
            .scheduler
            .previews
            .get_live_comparison_bundle(include_delta, delta_gain);
        build_frames_from_live_bundle(b, include_delta, delta_gain, viz_mode)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn get_sample_comparison_pair(
        &self,
        source_path: &str,
        encoded_path: &str,
        orig_ts: f64,
        enc_ts: f64,
        full_resolution: bool,
        include_delta: bool,
        delta_gain: f64,
        viz_mode: crate::mpv_player::DeltaVizMode,
    ) -> Result<DecodedComparisonFrames, String> {
        let max_w = if full_resolution { 1280 } else { 640 };
        if let Ok((orig_bgra, matched_orig, enc_bgra, _matched_enc)) = self
            .frame_grabber
            .decode_pair_keep_open(
                Path::new(source_path),
                Path::new(encoded_path),
                orig_ts,
                enc_ts,
                max_w,
            )
        {
            let orig_arc = Arc::new(orig_bgra);
            let enc_arc = Arc::new(enc_bgra);
            let (delta_image, mae_pct, psnr_db) = if include_delta {
                let (d_img, mae, psnr) = crate::mpv_player::compute_frame_delta_bgra(
                    &orig_arc,
                    &enc_arc,
                    delta_gain,
                    viz_mode,
                );
                (Some(d_img), Some(mae), Some(psnr))
            } else {
                (None, None, None)
            };
            return Ok(DecodedComparisonFrames {
                info: None,
                matched_ts_secs: Some(matched_orig),
                orig_image: Some(crate::mpv_player::render_image_from_bgra((*orig_arc).clone())),
                enc_image: Some(crate::mpv_player::render_image_from_bgra((*enc_arc).clone())),
                orig_bgra: Some(orig_arc),
                enc_bgra: Some(enc_arc),
                delta_image,
                mae_pct,
                psnr_db,
            });
        }

        let (ffmpeg_opt, _) = self.tool_paths();
        let ffmpeg_path = ffmpeg_opt.ok_or_else(|| "ffmpeg is not configured".to_string())?;
        let orig_bytes = self.scheduler.previews.decode_comparison_frame(
            &ffmpeg_path,
            Path::new(source_path),
            orig_ts,
            full_resolution,
        )?;
        let enc_bytes = self.scheduler.previews.decode_comparison_frame(
            &ffmpeg_path,
            Path::new(encoded_path),
            enc_ts,
            full_resolution,
        )?;
        let orig_bgra = decode_image_bytes_to_bgra(&orig_bytes).map(Arc::new);
        let enc_bgra = decode_image_bytes_to_bgra(&enc_bytes).map(Arc::new);
        let (delta_image, mae_pct, psnr_db) = if include_delta {
            if let (Some(orig), Some(enc)) = (orig_bgra.as_ref(), enc_bgra.as_ref()) {
                let (d_img, mae, psnr) =
                    crate::mpv_player::compute_frame_delta_bgra(orig, enc, delta_gain, viz_mode);
                (Some(d_img), Some(mae), Some(psnr))
            } else {
                match compute_frame_delta_jpeg(&orig_bytes, &enc_bytes, delta_gain) {
                    Ok((dj, mae, psnr)) => (
                        decode_image_bytes_to_render_image(&dj),
                        Some(mae),
                        Some(psnr),
                    ),
                    Err(_) => (None, None, None),
                }
            }
        } else {
            (None, None, None)
        };
        Ok(DecodedComparisonFrames {
            info: None,
            matched_ts_secs: Some(orig_ts),
            orig_image: orig_bgra
                .as_ref()
                .map(|img| crate::mpv_player::render_image_from_bgra((**img).clone())),
            enc_image: enc_bgra
                .as_ref()
                .map(|img| crate::mpv_player::render_image_from_bgra((**img).clone())),
            orig_bgra,
            enc_bgra,
            delta_image,
            mae_pct,
            psnr_db,
        })
    }

    pub fn get_job_comparison_availability(
        &self,
        job_id: &str,
    ) -> Result<JobComparisonAvailability, String> {
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| format!("Job not found: {job_id}"))?;
        let is_encoding = job.status == crate::models::JobStatus::Encoding;
        let is_mock = job.source_path.starts_with("mock://");
        let source_exists = !is_mock && Path::new(&job.source_path).is_file();
        let encoded_path = job
            .staged_path
            .as_ref()
            .filter(|p| !p.is_empty() && Path::new(p).is_file())
            .cloned()
            .or_else(|| {
                if job.status == crate::models::JobStatus::Completed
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
        Ok(JobComparisonAvailability {
            job_id: job.id,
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

    /// Extracts 6 cached storyboard thumbnails for `source_path` across its duration.
    pub fn extract_storyboard_frames(
        &self,
        source_path: &str,
        duration_secs: f64,
    ) -> Result<Vec<(f64, PathBuf)>, String> {
        if source_path.starts_with("mock://") {
            return Err("Mock media has no frames on disk.".to_string());
        }
        let dur = duration_secs.max(1.0);
        let mut out = Vec::with_capacity(6);
        for i in 0..6 {
            let ts = (dur * ((i as f64) + 0.5) / 6.0).min((dur - 0.1).max(0.0));
            let path = self.extract_inline_preview_frame(source_path, ts)?;
            out.push((ts, path));
        }
        Ok(out)
    }

    // =========================================================================
    // Phase 3: Repair & Archival Integrity
    // =========================================================================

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
    ) -> Result<recovery::DiagnosisReport, String> {
        recovery::diagnose_file(Path::new(input_path), None)
    }

    pub fn run_standalone_repair_execute(
        &self,
        input_path: &str,
        reference_paths: &[String],
        video_only: bool,
        deep_scan: bool,
        timeout_secs: u64,
    ) -> Result<recovery::RecoveryReport, String> {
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

    // =========================================================================
    // Phase 4: Dedupe/Trash, Organize, Catalog, Intelligence, Tasks & Updates
    // =========================================================================

    pub fn run_tab_dedupe_scan(
        &self,
        queue_id: &str,
        also_sha256: bool,
        include_perceptual: bool,
        min_similarity_pct: Option<f64>,
    ) -> Result<Vec<TabDedupeGroup>, String> {
        self.run_tab_dedupe_scan_with_progress(
            queue_id,
            also_sha256,
            include_perceptual,
            min_similarity_pct,
            None,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_tab_dedupe_scan_with_progress(
        &self,
        queue_id: &str,
        also_sha256: bool,
        include_perceptual: bool,
        min_similarity_pct: Option<f64>,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
        pause_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<Vec<TabDedupeGroup>, String> {
        let cancel =
            cancel_flag.unwrap_or_else(|| Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let threshold_pct = match min_similarity_pct {
            Some(pct) => set_perceptual_match_threshold(&self.scheduler.db, pct)?,
            None => get_perceptual_match_threshold(&self.scheduler.db).unwrap_or(88.0),
        };
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (ffmpeg_opt, ffprobe_opt) = self.tool_paths();
        let total_jobs = jobs.len();
        let hash_weight = if include_perceptual { 50.0 } else { 96.0 };

        let mut by_hash: HashMap<String, Vec<JobRecord>> = HashMap::new();
        let mut cached_perceptual: HashMap<String, Vec<(u64, u64)>> = HashMap::new();

        update_org_progress(
            &progress,
            "Hashing files",
            0,
            total_jobs,
            Some(2.0),
            String::new(),
        );

        for (idx, j) in jobs.iter().enumerate() {
            if media_shack_core::duplicates::wait_while_paused(&cancel, pause_flag.as_deref()) {
                break;
            }
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct = if total_jobs > 0 {
                ((idx + 1) as f64 / total_jobs as f64) * hash_weight
            } else {
                hash_weight
            };
            update_org_progress(
                &progress,
                "Hashing files",
                idx + 1,
                total_jobs,
                Some(pct),
                fname,
            );
            let p = Path::new(&j.source_path);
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
            let mut b3_val: Option<String> = None;
            if let Ok(Some((b3, sha_opt, perc_opt))) =
                self.scheduler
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
            let final_b3 = if let Some(b) = b3_val {
                b
            } else if let Ok((b3, sha_opt)) = compute_file_hashes(p, also_sha256) {
                let _ = self.scheduler.db.upsert_cached_file_hash(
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
            members.sort_by_key(|a| a.position);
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

        if include_perceptual {
            let mut video_candidates: Vec<JobRecord> = Vec::new();
            let mut image_candidates: Vec<JobRecord> = Vec::new();
            for j in jobs {
                if grouped_ids.contains(&j.id)
                    || j.source_path.starts_with("mock://")
                    || !Path::new(&j.source_path).is_file()
                {
                    continue;
                }
                if media_shack_core::catalog::classify_media_type(Path::new(&j.source_path))
                    == "image"
                {
                    image_candidates.push(j);
                } else {
                    video_candidates.push(j);
                }
            }

            let use_hash_cache =
                media_shack_core::cache::get_cache_preferences(&self.scheduler.db).file_hashes;

            // 1. Videos: powered by similario_core (3D-DCT 1000-bit hashes + letterbox cropdetect + sub-clip detection)
            if video_candidates.len() >= 2 {
                if let Some(ref ff) = ffmpeg_opt {
                    let video_paths: Vec<PathBuf> = video_candidates
                        .iter()
                        .map(|j| PathBuf::from(&j.source_path))
                        .collect();
                    let prog_ref = progress.clone();
                    if let Ok(sim_groups) =
                        media_shack_core::duplicates::find_similar_videos_with_similario_controlled(
                            &self.scheduler.db,
                            ff,
                            ffprobe_opt.as_deref(),
                            &video_paths,
                            threshold_pct,
                            use_hash_cache,
                            &cancel,
                            pause_flag.as_ref(),
                            move |done, total, fname| {
                                let pct = 50.0
                                    + if total > 0 {
                                        (done as f64 / total as f64) * 42.0
                                    } else {
                                        42.0
                                    };
                                update_org_progress(
                                    &prog_ref,
                                    "Perceptual 3D-DCT (similario)",
                                    done,
                                    total,
                                    Some(pct),
                                    fname.to_string(),
                                );
                            },
                        )
                    {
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
                let mut sigs: Vec<(JobRecord, Vec<(u64, u64)>)> = Vec::new();
                for (pidx, j) in image_candidates.into_iter().enumerate() {
                    let fname = Path::new(&j.source_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&j.source_path)
                        .to_string();
                    let pct = 92.0
                        + if img_total > 0 {
                            ((pidx + 1) as f64 / img_total as f64) * 5.0
                        } else {
                            5.0
                        };
                    update_org_progress(
                        &progress,
                        "Perceptual images",
                        pidx + 1,
                        img_total,
                        Some(pct),
                        fname,
                    );
                    if let Some(cached_sig) = cached_perceptual.remove(&j.id) {
                        sigs.push((j, cached_sig));
                        continue;
                    }
                    let p = Path::new(&j.source_path);
                    if let Ok(img) = image::open(p) {
                        let hashes = vec![compute_frame_phash_dhash(&img)];
                        if use_hash_cache {
                            if let Ok(fp) = capture_file_identity(p) {
                                if let Ok(pj) = serde_json::to_string(&hashes) {
                                    let existing_b3 = self
                                        .scheduler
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
                                    let _ = self.scheduler.db.upsert_cached_file_hash(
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
                        cluster.sort_by_key(|a| std::cmp::Reverse(a.input_bytes));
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

        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(out_groups);
        }

        update_org_progress(
            &progress,
            "Saving results",
            total_jobs,
            total_jobs,
            Some(99.0),
            String::new(),
        );
        let mut all_map: HashMap<String, Vec<TabDedupeGroup>> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_dedupe_groups")?;
        all_map.insert(queue_id.to_string(), out_groups.clone());
        self.scheduler
            .db
            .set_workspace_json("ws_tab_dedupe_groups", &all_map)?;
        self.scheduler.emit_snapshot_changed();
        Ok(out_groups)
    }

    pub fn preview_tab_trash(
        &self,
        queue_id: Option<&str>,
        item_ids: &[String],
        removal_reason: RemovalReason,
    ) -> Result<TrashPreviewPlan, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        preview_guarded_trash(&self.scheduler.db, queue_id, item_ids, removal_reason)
    }

    pub fn execute_tab_trash_plan(&self, plan_id: &str) -> Result<TrashBatchResult, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let res = execute_guarded_trash_plan(&self.scheduler.db, plan_id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(res)
    }

    pub fn tab_get_organize_overview(&self, queue_id: &str) -> Result<TabOrganizeOverview, String> {
        tab_get_organize_overview_in_db(&self.scheduler.db, queue_id)
    }

    pub fn tab_extract_watermarks(&self, queue_id: &str) -> Result<usize, String> {
        let (ocr_hits, vis_hits) =
            self.tab_extract_watermarks_with_progress(queue_id, None, None, None)?;
        Ok(ocr_hits + vis_hits)
    }

    pub fn tab_extract_watermarks_with_progress(
        &self,
        queue_id: &str,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
        pause_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<(usize, usize), String> {
        let cancel =
            cancel_flag.unwrap_or_else(|| Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (ff_opt, fp_opt) = self.tool_paths();
        let ff = ff_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        let total = jobs.len();
        let mut ocr_hits = 0usize;
        let mut visual_hits = 0usize;
        let mut completed_count = 0usize;
        let mut cached_count = 0usize;
        let mut active_elapsed = 0.0f64;
        for (idx, j) in jobs.into_iter().enumerate() {
            if media_shack_core::duplicates::wait_while_paused(&cancel, pause_flag.as_deref()) {
                break;
            }
            let file_t0 = std::time::Instant::now();
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct = if total > 0 {
                (idx as f64 / total as f64) * 98.0
            } else {
                98.0
            };
            update_org_progress(
                &progress,
                "Running OCR + SigLIP 2 visual tagging",
                idx + 1,
                total,
                Some(pct),
                fname.clone(),
            );
            let mut video_tags: Vec<LiveExtractedTag> = Vec::new();
            let mut seen_lower: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            let mut from_cache = false;
            let p = Path::new(&j.source_path);
            if p.is_file() {
                if let Ok((fk, aid)) =
                    ensure_path_in_catalog(&self.scheduler.db, p, fp_opt.as_deref())
                {
                    from_cache = media_shack_core::intelligence::is_file_ai_extraction_cached(
                        &self.scheduler.db,
                        &fk,
                        5,
                    );
                    if from_cache {
                        cached_count += 1;
                    }
                    if let Ok(recs) = run_ocr_and_watermark_analysis(&self.scheduler.db, &ff, &fk) {
                        ocr_hits += recs.len();
                        for r in &recs {
                            let t = if !r.normalized_text.trim().is_empty() {
                                r.normalized_text.trim().to_string()
                            } else {
                                r.raw_text.trim().to_string()
                            };
                            let kind = if r.classification == "watermark" {
                                "ocr_watermark".to_string()
                            } else {
                                "ocr_text".to_string()
                            };
                            if !t.is_empty() && seen_lower.insert(t.to_ascii_lowercase()) {
                                video_tags.push(LiveExtractedTag { name: t, kind });
                            }
                        }
                    }
                    if !cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        if let Ok(vh) = media_shack_core::intelligence::extract_visual_tags_for_file(
                            &self.scheduler.db,
                            &ff,
                            &fk,
                            5,
                        ) {
                            visual_hits += vh;
                        }
                        for (t, src) in media_shack_core::intelligence::list_extracted_tags_with_sources_for_asset(
                            &self.scheduler.db,
                            &aid,
                            8,
                        ) {
                            if seen_lower.insert(t.to_ascii_lowercase()) {
                                video_tags.push(LiveExtractedTag {
                                    name: t,
                                    kind: src,
                                });
                            }
                        }
                    }
                }
            }
            completed_count += 1;
            active_elapsed += file_t0.elapsed().as_secs_f64();
            let done_pct = if total > 0 {
                (completed_count as f64 / total as f64) * 98.0
            } else {
                98.0
            };
            if let Some(ref prog) = progress {
                if let Ok(mut g) = prog.lock() {
                    g.done = completed_count;
                    g.total = total;
                    g.pct = Some(done_pct.clamp(0.0, 100.0));
                    g.completed_items = completed_count;
                    g.active_elapsed_secs = active_elapsed;
                    g.cached_count = cached_count;
                    let has_tags = !video_tags.is_empty();
                    g.live_feed.insert(
                        0,
                        LiveFeedEntry {
                            filename: fname,
                            tags: video_tags,
                            from_cache,
                        },
                    );
                    g.live_feed.truncate(6);
                    if has_tags {
                        g.items_completed_rev = g.items_completed_rev.wrapping_add(1);
                    }
                }
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok((ocr_hits, visual_hits))
    }

    pub fn get_visual_tag_custom_vocab(&self) -> Vec<String> {
        media_shack_core::intelligence::get_visual_tag_custom_vocab(&self.scheduler.db)
    }

    pub fn set_visual_tag_custom_vocab(&self, tags: &[String]) -> Result<Vec<String>, String> {
        media_shack_core::intelligence::set_visual_tag_custom_vocab(&self.scheduler.db, tags)
    }

    pub fn accept_candidate_tag(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        media_shack_core::organize::accept_candidate_tag(&self.scheduler.db, asset_id, tag_name)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn dismiss_candidate_tag(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        media_shack_core::organize::dismiss_candidate_tag(&self.scheduler.db, asset_id, tag_name)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn tab_suggest_tags(
        &self,
        queue_id: &str,
        auto_index_visual: bool,
    ) -> Result<Vec<TagSuggestionRecord>, String> {
        self.tab_suggest_tags_with_progress(queue_id, auto_index_visual, None)
    }

    pub fn tab_suggest_tags_with_progress(
        &self,
        queue_id: &str,
        auto_index_visual: bool,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
    ) -> Result<Vec<TagSuggestionRecord>, String> {
        let jobs: Vec<JobRecord> = self
            .scheduler
            .db
            .list_jobs_for_queue(queue_id)?
            .into_iter()
            .take(120)
            .collect();
        let (ff_opt, fp_opt) = self.tool_paths();
        let total = jobs.len();
        let mut fkeys = Vec::new();
        for (idx, j) in jobs.into_iter().enumerate() {
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct = if total > 0 {
                ((idx + 1) as f64 / total as f64) * 65.0
            } else {
                65.0
            };
            update_org_progress(
                &progress,
                "Preparing files",
                idx + 1,
                total,
                Some(pct),
                fname,
            );
            let p = Path::new(&j.source_path);
            if !p.is_file() {
                continue;
            }
            if let Ok((fk, _)) = ensure_path_in_catalog(&self.scheduler.db, p, fp_opt.as_deref()) {
                fkeys.push(fk);
            }
        }
        if fkeys.is_empty() {
            return Ok(Vec::new());
        }
        update_org_progress(
            &progress,
            "Scoring learned tag suggestions",
            fkeys.len(),
            total,
            Some(82.0),
            format!("{} file(s)", fkeys.len()),
        );
        suggest_tags_from_user_history(
            &self.scheduler.db,
            ff_opt.as_deref(),
            &fkeys,
            auto_index_visual,
            5,
        )
    }

    pub fn tab_tag_resources(
        &self,
        job_ids: &[String],
        tag_names: &[String],
    ) -> Result<usize, String> {
        self.tab_tag_resources_with_source(job_ids, tag_names, "manual")
    }

    pub fn tab_tag_resources_with_source(
        &self,
        job_ids: &[String],
        tag_names: &[String],
        source: &str,
    ) -> Result<usize, String> {
        let (_, fp_opt) = self.tool_paths();
        let mut asset_ids = Vec::new();
        for jid in job_ids {
            if let Some(job) = self.scheduler.db.get_job(jid)? {
                let p = Path::new(&job.source_path);
                if p.is_file() {
                    if let Ok((_, aid)) =
                        ensure_path_in_catalog(&self.scheduler.db, p, fp_opt.as_deref())
                    {
                        asset_ids.push(aid);
                    }
                }
            }
        }
        let clean_tags: Vec<String> = tag_names
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if asset_ids.is_empty() || clean_tags.is_empty() {
            return Ok(0);
        }
        let n = assign_tags_bulk(&self.scheduler.db, &asset_ids, &clean_tags, source, 1.0)?;
        self.scheduler.emit_snapshot_changed();
        Ok(n)
    }

    pub fn tab_untag_resource(&self, job_id: &str, tag_name: &str) -> Result<(), String> {
        tab_untag_resource_in_db(&self.scheduler.db, job_id, tag_name)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn tab_run_face_grouping(&self, queue_id: &str) -> Result<usize, String> {
        self.tab_run_face_grouping_with_progress(queue_id, None)
    }

    pub fn tab_run_face_grouping_with_progress(
        &self,
        queue_id: &str,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
    ) -> Result<usize, String> {
        if !is_face_grouping_enabled(&self.scheduler.db)? {
            return Err(
                "Anonymous Face Grouping is disabled. Enable opt-in Face Grouping in Settings first."
                    .to_string(),
            );
        }
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (ff_opt, fp_opt) = self.tool_paths();
        let ff = ff_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        let total = jobs.len();
        let mut fkeys = Vec::new();
        for (idx, j) in jobs.into_iter().enumerate() {
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct = if total > 0 {
                ((idx + 1) as f64 / total as f64) * 45.0
            } else {
                45.0
            };
            update_org_progress(
                &progress,
                "Preparing files",
                idx + 1,
                total,
                Some(pct),
                fname,
            );
            let p = Path::new(&j.source_path);
            if p.is_file() {
                if let Ok((fk, _)) =
                    ensure_path_in_catalog(&self.scheduler.db, p, fp_opt.as_deref())
                {
                    fkeys.push(fk);
                }
            }
        }
        if fkeys.is_empty() {
            return Ok(0);
        }
        update_org_progress(
            &progress,
            "Detecting & clustering faces",
            fkeys.len(),
            total,
            Some(65.0),
            format!("{} file(s)", fkeys.len()),
        );
        let obs = run_face_grouping_for_files(&self.scheduler.db, &ff, &fkeys)?;
        self.scheduler.emit_snapshot_changed();
        Ok(obs)
    }

    pub fn tab_label_face_and_tag(
        &self,
        queue_id: &str,
        group_id: &str,
        label: &str,
    ) -> Result<usize, String> {
        let clean = label.trim().to_string();
        if clean.is_empty() {
            return Err("Person name cannot be empty.".to_string());
        }
        label_face_group(&self.scheduler.db, group_id, &clean)?;
        let obs = list_face_observations(&self.scheduler.db, group_id)?;
        let obs_paths: HashSet<String> = obs.iter().map(|o| o.path.clone()).collect();
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let matched_job_ids: Vec<String> = jobs
            .into_iter()
            .filter(|j| {
                obs_paths.contains(&j.source_path)
                    || obs_paths.contains(&normalize_display_path(Path::new(&j.source_path)))
            })
            .map(|j| j.id)
            .collect();
        let tag = if clean.contains(':') {
            clean
        } else {
            format!("person:{clean}")
        };
        self.tab_tag_resources(&matched_job_ids, &[tag])
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tab_move_by_tag(
        &self,
        queue_id: &str,
        tag_name: &str,
        dest_dir: &str,
        copy_only: bool,
        dry_run: bool,
        preserve_subfolders: bool,
        collision_policy: &str,
        plan_id: Option<&str>,
    ) -> Result<MoveByTagResult, String> {
        if dry_run {
            let overview = self.tab_get_organize_overview(queue_id)?;
            return preview_tab_move_by_tag(
                &self.scheduler.db,
                queue_id,
                tag_name,
                dest_dir,
                copy_only,
                preserve_subfolders,
                collision_policy,
                &overview.job_tags,
            );
        }
        let _guard = self.scheduler.cleanup_lock.lock();
        let pid = plan_id
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "Preview plan required before moving/copying files.".to_string())?;
        let res = execute_tab_move_by_tag_plan(&self.scheduler.db, pid)?;
        if res.moved_count > 0 || res.retained_count > 0 {
            self.scheduler.emit_snapshot_changed();
        }
        Ok(res)
    }

    // Catalog, Tags, Collections, Batch Rename/Move, Undo & Metadata Interop
    pub fn catalog_add_root(&self, path: &str, label: Option<&str>) -> Result<LibraryRoot, String> {
        self.catalog_add_root_with_options(path, label, true, Vec::new(), false, 1)
    }

    pub fn catalog_add_root_with_options(
        &self,
        path: &str,
        label: Option<&str>,
        recursive: bool,
        exclusions: Vec<String>,
        follow_symlinks: bool,
        target_level: i32,
    ) -> Result<LibraryRoot, String> {
        add_library_root(
            &self.scheduler.db,
            Path::new(path),
            label,
            recursive,
            exclusions,
            follow_symlinks,
            target_level,
        )
    }

    pub fn catalog_list_roots(&self) -> Result<Vec<LibraryRoot>, String> {
        list_library_roots(&self.scheduler.db)
    }

    pub fn catalog_remove_root(&self, root_id: &str, remove_entries: bool) -> Result<(), String> {
        remove_library_root(&self.scheduler.db, root_id, remove_entries)
    }

    pub fn catalog_scan_root(&self, root_id: &str) -> Result<TaskRecord, String> {
        let task = self.task_manager.enqueue_task(
            "scan_library_root",
            "scan",
            vec![root_id.to_string()],
            2,
            "disk_io",
            serde_json::json!({ "root_id": root_id }),
        )?;
        let (cancel, pause) = self.task_manager.register_control_flags(&task.id);
        let db = self.scheduler.db.clone();
        let tm = self.task_manager.clone();
        let (_, ffprobe_opt) = self.tool_paths();
        let rid = root_id.to_string();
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
            let _ = tm.update_task_progress_for_attempt(
                &tid,
                attempt_gen,
                "running",
                5.0,
                Some("Scanning filesystem…"),
                None,
            );
            sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
            match scan_library_root(
                &db,
                &rid,
                ffprobe_opt.as_deref(),
                None,
                &cancel,
                Some(&pause),
            ) {
                Ok(rep) => {
                    let summary = format!(
                        "{} files ({} added, {} moved)",
                        rep.discovered_files, rep.added_files, rep.moved_or_renamed_files
                    );
                    let st = if rep.canceled {
                        "canceled"
                    } else {
                        "completed"
                    };
                    let _ = tm.update_task_progress_for_attempt(
                        &tid,
                        attempt_gen,
                        st,
                        100.0,
                        Some(&summary),
                        None,
                    );
                    sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                    sched.emit_snapshot_changed();
                }
                Err(e) => {
                    let _ = tm.update_task_progress_for_attempt(
                        &tid,
                        attempt_gen,
                        "failed",
                        0.0,
                        None,
                        Some(&e),
                    );
                    sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                }
            }
        });
        Ok(task)
    }

    pub fn catalog_refresh_volumes(&self) -> Result<Vec<VolumeRecord>, String> {
        refresh_catalog_volumes(&self.scheduler.db)
    }

    pub fn catalog_query(&self, filter: &CatalogFilter) -> Result<CatalogPage, String> {
        query_catalog(&self.scheduler.db, filter)
    }

    pub fn catalog_get_asset_detail(&self, file_key: &str) -> Result<AssetDetail, String> {
        get_asset_detail(&self.scheduler.db, file_key)
    }

    pub fn catalog_get_stats(&self) -> Result<CatalogStats, String> {
        get_catalog_stats(&self.scheduler.db)
    }

    pub fn catalog_update_asset_metadata(
        &self,
        asset_id: &str,
        title: Option<&str>,
        description: Option<&str>,
        creator: Option<&str>,
        recorded_at: Option<&str>,
    ) -> Result<(), String> {
        update_asset_metadata_fields(
            &self.scheduler.db,
            asset_id,
            title,
            description,
            creator,
            recorded_at,
        )
    }

    pub fn list_tags(&self) -> Result<Vec<TagRecord>, String> {
        list_tags(&self.scheduler.db)
    }

    pub fn add_tag_alias(&self, tag_id: &str, alias: &str) -> Result<(), String> {
        add_tag_alias(&self.scheduler.db, tag_id, alias)
    }

    pub fn merge_tags(&self, source_tag_id: &str, target_tag_id: &str) -> Result<usize, String> {
        merge_tags(&self.scheduler.db, source_tag_id, target_tag_id)
    }

    pub fn assign_tags_bulk(&self, asset_ids: &[String], tags: &[String]) -> Result<usize, String> {
        assign_tags_bulk(&self.scheduler.db, asset_ids, tags, "manual", 1.0)
    }

    pub fn collections_list(&self) -> Result<Vec<CollectionRecord>, String> {
        list_collections(&self.scheduler.db)
    }

    pub fn collections_save(
        &self,
        id: Option<&str>,
        name: &str,
        description: Option<&str>,
        filter: &CatalogFilter,
    ) -> Result<CollectionRecord, String> {
        save_collection(&self.scheduler.db, id, name, description, filter)
    }

    pub fn collections_delete(&self, id: &str) -> Result<(), String> {
        delete_collection(&self.scheduler.db, id)
    }

    pub fn collections_evaluate(&self, id: &str) -> Result<CatalogPage, String> {
        evaluate_collection(&self.scheduler.db, id)
    }

    pub fn organize_preview_rename(
        &self,
        file_keys: &[String],
        opts: &RenameOptions,
    ) -> Result<FileOpPreviewResult, String> {
        preview_batch_rename(&self.scheduler.db, file_keys, opts)
    }

    pub fn organize_preview_move_copy(
        &self,
        file_keys: &[String],
        dest_root: &str,
        folder_template: Option<&str>,
        is_copy: bool,
    ) -> Result<FileOpPreviewResult, String> {
        preview_batch_move_or_copy(
            &self.scheduler.db,
            file_keys,
            Path::new(dest_root),
            folder_template,
            is_copy,
            None,
        )
    }

    pub fn organize_execute_batch(
        &self,
        plan_id: &str,
        summary: &str,
    ) -> Result<BatchOpExecResult, String> {
        execute_batch_plan_by_id(&self.scheduler.db, plan_id, summary)
    }

    pub fn organize_list_history(&self) -> Result<Vec<OperationHistoryRecord>, String> {
        list_operation_history(&self.scheduler.db)
    }

    pub fn organize_undo(&self, operation_id: &str) -> Result<BatchOpExecResult, String> {
        undo_operation(&self.scheduler.db, operation_id)
    }

    pub fn get_similario_settings(&self) -> media_shack_core::duplicates::SimilarioSettings {
        media_shack_core::duplicates::get_similario_settings(&self.scheduler.db)
    }

    pub fn set_similario_settings(
        &self,
        settings: &media_shack_core::duplicates::SimilarioSettings,
    ) -> Result<media_shack_core::duplicates::SimilarioSettings, String> {
        media_shack_core::duplicates::set_similario_settings(&self.scheduler.db, settings)
    }

    pub fn duplicates_run_scan(
        &self,
        also_sha256: bool,
        include_perceptual: bool,
    ) -> Result<DuplicateScanSummary, String> {
        self.duplicates_run_scan_with_progress(also_sha256, include_perceptual, None, None, None)
    }

    pub fn duplicates_run_scan_with_progress(
        &self,
        also_sha256: bool,
        include_perceptual: bool,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel_override: Option<Arc<std::sync::atomic::AtomicBool>>,
        pause_override: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<DuplicateScanSummary, String> {
        let (ff, _) = self.tool_paths();
        let task = self.task_manager.enqueue_task(
            "duplicate_scan",
            "analysis",
            Vec::new(),
            3,
            "cpu",
            serde_json::json!({ "also_sha256": also_sha256, "include_perceptual": include_perceptual }),
        )?;
        let (tm_cancel, tm_pause) = self.task_manager.register_control_flags(&task.id);
        let cancel = cancel_override.unwrap_or(tm_cancel);
        let pause = pause_override.unwrap_or(tm_pause);
        let attempt_gen = task.attempt_generation;
        let tid = task.id.clone();
        self.scheduler
            .emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        let Some(_permit) = self
            .task_manager
            .acquire_resource_permit("cpu", Some(&cancel))
        else {
            let _ = self.task_manager.update_task_progress_for_attempt(
                &tid,
                attempt_gen,
                "canceled",
                0.0,
                Some("Canceled before start"),
                None,
            );
            self.scheduler
                .emit_event("task_updated", serde_json::json!({ "task_id": tid }));
            return Err("Duplicate scan canceled.".to_string());
        };
        let _ = self.task_manager.update_task_progress_for_attempt(
            &tid,
            attempt_gen,
            "running",
            5.0,
            Some("Scanning catalog for duplicates…"),
            None,
        );
        self.scheduler
            .emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        let prog_cb: Option<DuplicateProgressCb> = progress.as_ref().map(|p| {
            let p_cl = p.clone();
            Arc::new(
                move |phase: &str, pct: f64, done: usize, total: usize, cur: &str| {
                    if let Ok(mut g) = p_cl.lock() {
                        g.phase = phase.to_string();
                        g.done = done;
                        g.total = total;
                        g.pct = Some(pct.clamp(0.0, 100.0));
                        g.current_file = cur.to_string();
                    }
                },
            ) as DuplicateProgressCb
        });
        let res = media_shack_core::duplicates::run_full_duplicate_scan_with_progress_controlled(
            &self.scheduler.db,
            ff.as_deref(),
            also_sha256,
            include_perceptual,
            &cancel,
            Some(&pause),
            prog_cb.as_ref(),
        );
        match &res {
            Ok(sum) => {
                let (state, label) = if sum.canceled {
                    (
                        "canceled",
                        "Stopped by user (partial cache saved)".to_string(),
                    )
                } else {
                    (
                        "completed",
                        format!(
                            "{} exact group(s), {} perceptual pair(s)",
                            sum.exact_groups_found, sum.perceptual_pairs_found
                        ),
                    )
                };
                let _ = self.task_manager.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    state,
                    if sum.canceled { 0.0 } else { 100.0 },
                    Some(&label),
                    None,
                );
            }
            Err(e) => {
                let _ = self.task_manager.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    "failed",
                    0.0,
                    None,
                    Some(e),
                );
            }
        }
        self.scheduler
            .emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        res
    }

    pub fn duplicates_list_groups(
        &self,
        match_kind: Option<&str>,
    ) -> Result<Vec<DuplicateGroup>, String> {
        list_duplicate_groups(&self.scheduler.db, match_kind)
    }

    pub fn duplicates_dismiss_edge(&self, edge_id: &str) -> Result<(), String> {
        dismiss_similarity_edge(&self.scheduler.db, edge_id)
    }

    pub fn duplicates_merge_tags(
        &self,
        from_asset_ids: &[String],
        into_asset_id: &str,
    ) -> Result<usize, String> {
        merge_tags_from_copies(&self.scheduler.db, from_asset_ids, into_asset_id)
    }

    pub fn metadata_sync_os_tags(
        &self,
        file_keys: &[String],
        mode: &str,
    ) -> Result<Vec<MetadataSyncReport>, String> {
        let mut out = Vec::with_capacity(file_keys.len());
        for fk in file_keys {
            out.push(sync_os_tags_for_file(
                &self.scheduler.db,
                fk,
                mode,
                ConflictPolicy::Merge,
            )?);
        }
        Ok(out)
    }

    pub fn metadata_export_sidecars(&self, file_keys: &[String]) -> Result<usize, String> {
        let mut count = 0usize;
        for fk in file_keys {
            if export_sidecars_for_file(&self.scheduler.db, fk, true, true).is_ok() {
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn transcode_enqueue_from_catalog(
        &self,
        queue_id: &str,
        file_keys: &[String],
    ) -> Result<usize, String> {
        let q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Target transcode queue not found.".to_string())?;
        let entries = load_entries_by_file_keys(&self.scheduler.db, file_keys)?;
        let map: HashMap<String, _> = entries
            .into_iter()
            .map(|e| (e.file_key.clone(), e))
            .collect();
        let (_, ffprobe_opt) = self.tool_paths();
        let mut reserved: HashSet<String> = self
            .scheduler
            .db
            .list_all_jobs()?
            .into_iter()
            .map(|j| j.destination_path.to_ascii_lowercase())
            .collect();
        let mut pos = self.scheduler.db.next_job_position(queue_id)?;
        let batch_id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        let mut added = 0usize;
        for fk in file_keys {
            let Some(entry) = map.get(fk) else {
                continue;
            };
            if !entry.is_online || entry.media_type != "video" {
                continue;
            }
            let src_p = Path::new(&entry.path);
            let dest_root = q
                .destination_root
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    src_p
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .to_path_buf()
                });
            let rel = PathBuf::from(&entry.filename);
            let dest = resolve_destination_path_with_config(
                src_p,
                &rel,
                &dest_root,
                &q.recipe,
                &q.output_config,
                &mut reserved,
            )?;
            let dest_vol = dest
                .parent()
                .and_then(|p| disk_space_for_path(p).ok())
                .map(|v| v.volume_id);
            let (probe, plan, status, err_msg) = match ffprobe_opt.as_deref() {
                Some(fp) => match probe_file(fp, src_p) {
                    Ok(pr) => {
                        let pl =
                            build_track_plan(src_p, &pr, &q.recipe, &CompatOverrides::default());
                        let st = if pl.is_ready {
                            JobStatus::Listed
                        } else {
                            JobStatus::NeedsAttention
                        };
                        (Some(pr), Some(pl), st, None)
                    }
                    Err(e) => (None, None, JobStatus::NeedsAttention, Some(e)),
                },
                None => (None, None, JobStatus::Listed, None),
            };
            let source_fingerprint = media_shack_core::capture_file_identity_with_hash_cache(
                &self.scheduler.db,
                src_p,
                None,
                None,
            )?;
            let job = JobRecord {
                id: Uuid::new_v4().to_string(),
                queue_id: queue_id.to_string(),
                batch_id: batch_id.clone(),
                position: pos,
                source_path: entry.path.clone(),
                source_rel_path: entry.filename.clone(),
                source_root: Some(entry.parent_dir.clone()),
                source_fingerprint: Some(source_fingerprint),
                destination_path: dest.to_string_lossy().to_string(),
                dest_volume_id: dest_vol,
                output_mode: q.output_config.mode,
                replace_behavior: q.output_config.replace_behavior,
                staged_path: None,
                staged_bytes: None,
                recipe: q.recipe.clone(),
                compat_overrides: CompatOverrides::default(),
                status,
                status_reason: None,
                probe,
                plan,
                input_bytes: entry.size_bytes,
                output_bytes: None,
                output_fingerprint: None,
                error_stage: if err_msg.is_some() {
                    Some("probe".to_string())
                } else {
                    None
                },
                error_message: err_msg,
                diagnostics: None,
                cleanup_policy: q.cleanup_policy,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: q.min_savings_enabled,
                min_savings_pct: q.min_savings_pct,
                min_savings_mb: q.min_savings_mb,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: now,
                updated_at: now,
                completed_at: None,
            };
            self.scheduler.db.upsert_job(&job)?;
            pos += 1;
            added += 1;
        }
        self.scheduler.emit_snapshot_changed();
        Ok(added)
    }

    // OCR, Vision, Semantic, Faces, Black/Frozen, LLM
    pub fn ocr_list_detections(
        &self,
        review_status: Option<&str>,
    ) -> Result<Vec<OcrDetectionRecord>, String> {
        list_ocr_detections(&self.scheduler.db, review_status)
    }

    pub fn ocr_review_batch(
        &self,
        detection_ids: &[String],
        approve: bool,
        tag_prefix: Option<&str>,
    ) -> Result<usize, String> {
        review_ocr_detections_batch(&self.scheduler.db, detection_ids, approve, tag_prefix)
    }

    pub fn ocr_list_creator_aliases(&self) -> Result<HashMap<String, String>, String> {
        get_creator_aliases(&self.scheduler.db)
    }

    pub fn ocr_save_creator_alias(&self, alias: &str, canonical: &str) -> Result<(), String> {
        save_creator_alias(&self.scheduler.db, alias, canonical)
    }

    pub fn vision_get_engine_status(&self) -> Result<VisionEngineStatus, String> {
        get_vision_engine_status(&self.scheduler.db)
    }

    pub fn vision_set_engine_mode(&self, mode: &str) -> Result<VisionEngineStatus, String> {
        set_vision_engine_mode(&self.scheduler.db, mode)
    }

    pub fn vision_download_model(&self) -> Result<VisionEngineStatus, String> {
        download_vision_model(&self.scheduler.db)
    }

    pub fn semantic_index_files(&self, file_keys: &[String]) -> Result<usize, String> {
        let (ff, _) = self.tool_paths();
        let ff = ff.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        let mut total = 0usize;
        for fk in file_keys {
            if let Ok(n) = index_semantic_embeddings(&self.scheduler.db, &ff, fk) {
                total += n;
            }
        }
        Ok(total)
    }

    pub fn semantic_search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SemanticSearchHit>, String> {
        semantic_media_search(&self.scheduler.db, query, None, limit)
    }

    pub fn dismiss_tag_suggestion(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        dismiss_tag_suggestion(&self.scheduler.db, asset_id, tag_name)
    }

    pub fn faces_get_enabled(&self) -> Result<bool, String> {
        is_face_grouping_enabled(&self.scheduler.db)
    }

    pub fn faces_set_enabled(&self, enabled: bool) -> Result<(), String> {
        set_face_grouping_enabled(&self.scheduler.db, enabled)
    }

    pub fn faces_get_engine_status(&self) -> Result<FaceEngineStatus, String> {
        get_face_engine_status(&self.scheduler.db)
    }

    pub fn faces_set_engine_mode(&self, mode: &str) -> Result<FaceEngineStatus, String> {
        set_face_engine_mode(&self.scheduler.db, mode)
    }

    pub fn faces_download_models(&self) -> Result<FaceEngineStatus, String> {
        download_face_models(&self.scheduler.db, None)
    }

    pub fn faces_list_groups(&self) -> Result<Vec<FaceGroupRecord>, String> {
        list_face_groups(&self.scheduler.db)
    }

    pub fn faces_list_observations(
        &self,
        group_id: &str,
    ) -> Result<Vec<FaceObservationRecord>, String> {
        list_face_observations(&self.scheduler.db, group_id)
    }

    pub fn faces_merge_groups(&self, source_id: &str, target_id: &str) -> Result<(), String> {
        merge_face_groups(&self.scheduler.db, source_id, target_id)
    }

    pub fn faces_split_observation(&self, observation_id: &str) -> Result<String, String> {
        split_face_observation(&self.scheduler.db, observation_id)
    }

    pub fn faces_exclude_observation(&self, observation_id: &str) -> Result<(), String> {
        exclude_face_observation(&self.scheduler.db, observation_id)
    }

    pub fn faces_purge_all_biometrics(&self) -> Result<usize, String> {
        purge_all_biometric_data(&self.scheduler.db)
    }

    pub fn analyze_black_frozen(&self, file_key: &str) -> Result<BlackFrozenReport, String> {
        let (ff, _) = self.tool_paths();
        let ff = ff.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        detect_black_and_frozen_frames(&self.scheduler.db, &ff, file_key)
    }

    pub fn llm_get_config(&self) -> Result<LlmConfig, String> {
        get_llm_config(&self.scheduler.db)
    }

    pub fn llm_save_config(&self, cfg: &LlmConfig) -> Result<(), String> {
        save_llm_config(&self.scheduler.db, cfg)
    }

    pub fn llm_propose_organization(
        &self,
        instruction: &str,
        file_keys: &[String],
    ) -> Result<LlmOrganizationProposal, String> {
        generate_llm_organization_proposal(&self.scheduler.db, instruction, file_keys)
    }

    // Tasks, Budgets, Cache & Updates
    pub fn tasks_list(&self) -> Result<Vec<TaskRecord>, String> {
        self.task_manager.list_tasks()
    }

    pub fn tasks_pause(&self, task_id: &str) -> Result<(), String> {
        self.task_manager.pause_task(task_id)
    }

    pub fn tasks_resume(&self, task_id: &str) -> Result<(), String> {
        self.task_manager.resume_task(task_id)
    }

    pub fn tasks_cancel(&self, task_id: &str) -> Result<(), String> {
        self.task_manager.cancel_task(task_id)
    }

    pub fn tasks_cancel_all(&self) -> Result<usize, String> {
        self.task_manager.cancel_all_tasks()
    }

    pub fn tasks_set_priority(&self, task_id: &str, priority: i32) -> Result<(), String> {
        self.task_manager.set_task_priority(task_id, priority)
    }

    pub fn tasks_get_budgets(&self) -> Result<ResourceBudgets, String> {
        self.task_manager.get_budgets()
    }

    pub fn tasks_save_budgets(&self, budgets: ResourceBudgets) -> Result<ResourceBudgets, String> {
        self.task_manager.save_budgets(budgets)
    }

    pub fn tasks_get_policy(&self) -> Result<media_shack_core::tasks::BackgroundTaskPolicy, String> {
        self.task_manager.get_background_policy()
    }

    pub fn tasks_save_policy(
        &self,
        policy: media_shack_core::tasks::BackgroundTaskPolicy,
    ) -> Result<media_shack_core::tasks::BackgroundTaskPolicy, String> {
        self.task_manager.save_background_policy(policy)
    }

    pub fn tasks_pause_all(&self) -> Result<usize, String> {
        self.task_manager.pause_all_tasks()
    }

    pub fn tasks_resume_all(&self) -> Result<usize, String> {
        self.task_manager.resume_all_tasks()
    }

    pub fn tasks_stop_category(&self, category: &str) -> Result<usize, String> {
        self.task_manager.cancel_tasks_for_group(category)
    }

    pub fn cache_get_stats(&self) -> Result<CacheStats, String> {
        get_cache_stats(&self.scheduler.db)
    }

    pub fn cache_evict(&self, max_bytes: u64) -> Result<u64, String> {
        evict_cache_to_budget(&self.scheduler.db, max_bytes)
    }

    pub fn cache_clear(&self) -> Result<u64, String> {
        clear_analysis_cache(&self.scheduler.db)
    }

    pub fn check_for_updates(&self) -> Result<UpdateCheckResult, String> {
        crate::updater::check_latest_release_for_product(
            env!("CARGO_PKG_VERSION"),
            crate::updater::UpdateTargetProduct::Gpui,
        )
    }

    pub fn download_and_install_update(
        &self,
        download_url: &str,
        asset_name: &str,
        force_quit_active: bool,
        progress_slot: Arc<Mutex<Option<UpdateDownloadProgress>>>,
    ) -> Result<UpdateDownloadResult, String> {
        let has_active = self.scheduler.has_active_encode();
        let any_running = self
            .scheduler
            .db
            .list_queues()?
            .iter()
            .filter(|q| q.is_running && !q.is_paused)
            .any(|q| {
                self.scheduler
                    .db
                    .list_jobs_for_queue(&q.id)
                    .map(|jobs| {
                        jobs.iter().any(|j| {
                            matches!(
                                j.status,
                                JobStatus::Queued
                                    | JobStatus::Probing
                                    | JobStatus::Ready
                                    | JobStatus::Encoding
                                    | JobStatus::Verifying
                                    | JobStatus::Publishing
                            )
                        })
                    })
                    .unwrap_or(false)
            });
        if (has_active || any_running) && !force_quit_active {
            return Err(
                "An encode or active queue is currently running. Pause or finish it before installing the update."
                    .to_string(),
            );
        }
        if force_quit_active {
            self.scheduler.cancel_active_job(None);
            for mut q in self.scheduler.db.list_queues()? {
                if q.is_running {
                    q.is_running = false;
                    q.is_paused = true;
                    q.waiting_reason = Some("Paused for update".to_string());
                    let _ = self.scheduler.db.upsert_queue(&q);
                }
            }
        }

        let res = prepare_and_launch_self_update(
            &self.app_data_dir,
            download_url,
            asset_name,
            move |prog| {
                if let Ok(mut guard) = progress_slot.lock() {
                    *guard = Some(prog);
                }
            },
        )?;
        if !res.downloaded_path.trim().is_empty() {
            let _ = self
                .scheduler
                .db
                .set_setting("pending_update_installer_path", &res.downloaded_path);
        }
        Ok(res)
    }

    pub fn get_resource_catalog(&self) -> media_shack_core::resources::ResourceCatalogStatus {
        let cached = self.scheduler.tool_status.lock().ok().map(|g| g.clone());
        media_shack_core::resources::get_resource_catalog_status(
            &self.scheduler.db,
            cached.as_ref(),
        )
    }

    pub fn download_resource(
        &self,
        resource_id: &str,
        force: bool,
    ) -> Result<media_shack_core::resources::ResourceDownloadOutcome, String> {
        let out = media_shack_core::resources::download_resource_with_progress(
            &self.scheduler.db,
            resource_id,
            force,
            None,
        )?;
        let _ = self.scheduler.refresh_tools(true);
        self.scheduler.emit_snapshot_changed();
        Ok(out)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use media_shack_core::db::Database;
    use media_shack_core::scheduler::Scheduler;

    struct TestTempDir(PathBuf);
    impl TestTempDir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("ms-gpui-test-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&p).expect("create test tempdir");
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_test_queue(id: &str) -> QueueTab {
        QueueTab {
            id: id.to_string(),
            name: "GPUI Test Queue".to_string(),
            tab_order: 0,
            tab_type: TabType::Encode,
            profile_id: None,
            profile_name: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            priority: ProcessPriority::Background,
            recursive_import: true,
            destination_root: None,
            output_config: OutputConfig::default(),
            keep_awake: false,
            error_policy: ErrorPolicy::Continue,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            full_decode_verify: false,
            is_running: false,
            is_paused: false,
            pause_after_current: false,
            waiting_reason: None,
        }
    }

    fn make_test_job(
        id: &str,
        queue_id: &str,
        position: i64,
        src: &Path,
        dst: &Path,
        status: JobStatus,
    ) -> JobRecord {
        let now = Utc::now().timestamp();
        JobRecord {
            id: id.to_string(),
            queue_id: queue_id.to_string(),
            batch_id: "b1".to_string(),
            position,
            source_path: src.to_string_lossy().to_string(),
            source_rel_path: src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            source_root: src.parent().map(|p| p.to_string_lossy().to_string()),
            source_fingerprint: capture_file_identity(src).ok(),
            destination_path: dst.to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status,
            status_reason: None,
            probe: Some(ProbeResult {
                format: FormatInfo {
                    format_name: "mov,mp4,m4a".to_string(),
                    format_long_name: None,
                    duration_secs: Some(10.0),
                    size_bytes: Some(1024),
                    bit_rate: Some(1_000_000),
                    tags: HashMap::new(),
                },
                streams: vec![StreamInfo {
                    index: 0,
                    codec_type: "video".to_string(),
                    codec_name: "h264".to_string(),
                    codec_long_name: None,
                    profile: None,
                    width: Some(1920),
                    height: Some(1080),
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
                    duration_secs: Some(10.0),
                    bit_rate: Some(1_000_000),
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
            }),
            plan: Some(TrackPlan {
                tracks: Vec::new(),
                issues: Vec::new(),
                is_ready: true,
                has_omitted_tracks: false,
                has_approved_conversions: false,
                argv: Vec::new(),
                printable_command: String::new(),
                target_pix_fmt: None,
                target_dimensions: None,
                preserve_rotation: false,
                muxer: "mp4".to_string(),
            }),
            input_bytes: std::fs::metadata(src).map(|m| m.len()).unwrap_or(1024),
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
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }
    }

    #[test]
    fn gpui_adapter_revert_refuses_modified_output_and_reverts_verified_output() {
        let tmp = TestTempDir::new();
        let db = Database::open(tmp.path()).expect("db");
        let sched = Arc::new(Scheduler::new(db.clone()));
        let q = make_test_queue("q-gpui-revert");
        db.upsert_queue(&q).expect("queue");

        let src = tmp.path().join("orig.mp4");
        let dst = tmp.path().join("encoded.mp4");
        std::fs::write(&src, b"original-source-bytes").expect("write src");
        std::fs::write(&dst, b"encoded-output-bytes").expect("write dst");

        let mut job = make_test_job("j-rev", &q.id, 0, &src, &dst, JobStatus::Completed);
        job.output_bytes = Some(20);
        job.output_fingerprint = capture_file_identity(&dst).ok();
        db.upsert_job(&job).expect("upsert job");

        // Modify destination after completion -> GPUI revert path must refuse to delete it
        std::fs::write(&dst, b"user-replaced-output-file!!").expect("modify dst");
        let res_modified =
            revert_jobs_to_original_in_scheduler(&sched, &[job.id.clone()]).expect("revert call");
        assert_eq!(res_modified.len(), 1);
        assert!(
            res_modified[0].1.is_err(),
            "GPUI revert must refuse modified output"
        );
        assert!(dst.is_file(), "Modified output must stay on disk");

        // Restore matching output fingerprint -> revert must succeed and remove output
        std::fs::write(&dst, b"encoded-output-bytes").expect("restore dst");
        job.output_fingerprint = capture_file_identity(&dst).ok();
        db.upsert_job(&job).expect("update fp");
        let res_ok = revert_jobs_to_original_in_scheduler(&sched, &[job.id.clone()])
            .expect("revert call ok");
        assert!(
            res_ok[0].1.is_ok(),
            "Verified revert should succeed: {:?}",
            res_ok
        );
        assert!(!dst.exists(), "Verified output should be deleted on revert");
        assert!(src.is_file(), "Original source must remain intact");
    }

    #[test]
    fn gpui_adapter_enqueue_jobs_handles_cross_page_selection_in_600_row_queue() {
        let tmp = TestTempDir::new();
        let db = Database::open(tmp.path()).expect("db");
        let mut q = make_test_queue("q-gpui-paged");
        q.destination_root = Some(tmp.path().join("out").to_string_lossy().to_string());
        std::fs::create_dir_all(tmp.path().join("out")).expect("create out dir");
        db.upsert_queue(&q).expect("queue");

        let dummy_src = tmp.path().join("dummy.mp4");
        std::fs::write(&dummy_src, b"video-bytes").expect("write dummy");

        let mut jobs = Vec::with_capacity(600);
        for i in 0..600 {
            let dst = tmp.path().join("out").join(format!("out_{i:04}.mkv"));
            jobs.push(make_test_job(
                &format!("job-{i:04}"),
                &q.id,
                i as i64,
                &dummy_src,
                &dst,
                JobStatus::Listed,
            ));
        }
        db.upsert_jobs_batch(&jobs).expect("batch insert 600 jobs");

        // Select row 10 (page 1) and row 450 (page 3) across pages
        let selected = vec!["job-0010".to_string(), "job-0450".to_string()];
        let (resp, updated) =
            enqueue_jobs_in_db(&db, None, &q.id, &selected, Some(true)).expect("enqueue");
        assert!(resp.started);
        assert_eq!(updated.len(), 2);

        let j10 = db.get_job("job-0010").unwrap().unwrap();
        let j450 = db.get_job("job-0450").unwrap().unwrap();
        let j0 = db.get_job("job-0000").unwrap().unwrap();
        assert_eq!(j10.status, JobStatus::Ready);
        assert_eq!(j450.status, JobStatus::Ready);
        assert_eq!(j0.status, JobStatus::Listed);
    }

    #[test]
    fn gpui_biometric_opt_in_is_not_auto_enabled_and_blocks_when_off() {
        let tmp = TestTempDir::new();
        let backend = Backend::new_for_test(tmp.path().to_path_buf()).expect("backend");
        let q = make_test_queue("q-bio");
        backend.scheduler.db.upsert_queue(&q).expect("queue");
        assert!(!backend.faces_get_enabled().expect("get enabled"));
        let err = backend.tab_run_face_grouping(&q.id).unwrap_err();
        assert!(
            err.contains("disabled"),
            "expected disabled error, got: {err}"
        );
        assert!(
            !backend.faces_get_enabled().expect("still disabled"),
            "tab_run_face_grouping must never silently enable biometric consent"
        );
    }

    #[test]
    fn gpui_reorder_visible_swap_preserves_hidden_rows() {
        let all: Vec<String> = ["a", "h1", "b", "h2", "c"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let vis: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let up = crate::ui::app_shell::reorder_visible_swap(&all, &vis, "b", true).expect("up");
        assert_eq!(up, vec!["b", "h1", "a", "h2", "c"]);
        let dn = crate::ui::app_shell::reorder_visible_swap(&all, &vis, "b", false).expect("dn");
        assert_eq!(dn, vec!["a", "h1", "c", "h2", "b"]);
        assert!(crate::ui::app_shell::reorder_visible_swap(&all, &vis, "a", true).is_none());
        assert!(crate::ui::app_shell::reorder_visible_swap(&all, &vis, "c", false).is_none());
    }

    #[test]
    fn gpui_check_rows_drive_status_skips_mock_and_matches_path_check() {
        let make_row = |src: &str| crate::db::JobRowSummary {
            id: "id".to_string(),
            queue_id: "q".to_string(),
            position: 0,
            source_path: src.to_string(),
            source_rel_path: "rel.mp4".to_string(),
            status: JobStatus::Listed,
            is_queued: false,
            input_bytes: 1,
            output_bytes: None,
            video_codec: "H264".to_string(),
            video_width: None,
            video_height: None,
            duration_secs: None,
            bitrate_bps: None,
            created_at: 0,
        };
        let rows = vec![
            make_row("mock://demo-library/a.mp4"),
            make_row(""),
            make_row("/Volumes/__media_shack_nonexistent_test_vol__/b.mp4"),
        ];
        let st = Backend::check_rows_drive_status(&rows);
        assert_eq!(st.total_checked, 1);
        assert_eq!(st.offline_count, 1);
        assert!(st.all_offline);
        assert_eq!(st.offline_mounts.len(), 1);
    }

    #[test]
    fn gpui_import_stays_listed_and_only_enqueues_selected_plus_startup_repair() {
        let base = std::env::temp_dir().join(format!("ms_gpui_listed_e2e_{}", Uuid::new_v4()));
        let app_dir = base.join("app_data");
        let media_dir = base.join("media");
        std::fs::create_dir_all(&media_dir).unwrap();

        let f1 = media_dir.join("01_selected.mp4");
        let f2 = media_dir.join("02_unselected.wmv");
        let f3 = media_dir.join("03_unselected.mkv");
        for p in [&f1, &f2, &f3] {
            std::fs::write(p, b"dummy video payload").unwrap();
        }

        let backend = Backend::new_for_test(app_dir.clone()).expect("init test backend");
        let q = backend.scheduler.db.list_queues().unwrap().remove(0);

        // 1. Real GPUI folder import MUST leave all imported files as Listed (0 in Encode Queue)
        //    and MUST NOT leave placeholder destination_path == source_path.
        let report = backend
            .import_real_paths_to_tab(&q.id, std::slice::from_ref(&media_dir))
            .expect("import folder");
        assert_eq!(report.added, 3);

        let imported = backend.scheduler.db.list_jobs_for_queue(&q.id).unwrap();
        assert_eq!(imported.len(), 3);
        for j in &imported {
            assert_eq!(
                j.status,
                JobStatus::Listed,
                "Imported file '{}' must start as Listed, not auto-queued as Ready",
                j.source_rel_path
            );
            assert_ne!(
                j.destination_path, j.source_path,
                "Imported file '{}' must not alias source_path",
                j.source_rel_path
            );
        }

        // Seed ready probe+plan on the 3 dummy files so enqueue_jobs can plan without external ffprobe
        for mut j in imported {
            let dummy = make_test_job(
                &j.id,
                &q.id,
                j.position,
                Path::new(&j.source_path),
                Path::new(&j.destination_path),
                JobStatus::Listed,
            );
            j.probe = dummy.probe;
            j.plan = dummy.plan;
            backend.scheduler.db.upsert_job(&j).unwrap();
        }

        // 2. Select ONLY 01_selected.mp4 and enqueue it — ONLY that 1 file becomes Ready;
        //    02_unselected.wmv and 03_unselected.mkv MUST remain Listed (NOT in queue).
        let all_before = backend.scheduler.db.list_jobs_for_queue(&q.id).unwrap();
        let selected_id = all_before
            .iter()
            .find(|j| j.source_rel_path.contains("01_selected.mp4"))
            .unwrap()
            .id
            .clone();

        let resp = backend
            .enqueue_jobs(&q.id, std::slice::from_ref(&selected_id), Some(true))
            .expect("enqueue only selected video");
        assert!(resp.started);

        let all_after = backend.scheduler.db.list_jobs_for_queue(&q.id).unwrap();
        let ready_items: Vec<&JobRecord> = all_after
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued))
            .collect();
        let listed_items: Vec<&JobRecord> = all_after
            .iter()
            .filter(|j| j.status == JobStatus::Listed)
            .collect();
        assert_eq!(
            ready_items.len(),
            1,
            "Only the 1 selected video should be in the Encode Queue"
        );
        assert_eq!(ready_items[0].id, selected_id);
        assert_eq!(
            listed_items.len(),
            2,
            "The 2 unselected videos must remain Listed"
        );

        // 3. Startup DB repair demotes legacy polluted rows (status='ready' & dest==src in TemplateFolder)
        //    back to Listed without touching the genuinely queued selected video.
        let mut polluted = listed_items[0].clone();
        polluted.status = JobStatus::Ready;
        polluted.output_mode = OutputMode::TemplateFolder;
        polluted.destination_path = polluted.source_path.clone();
        backend.scheduler.db.upsert_job(&polluted).unwrap();
        drop(backend);

        let reopened = Database::open(&app_dir).expect("reopen db runs startup repair");
        let repaired_polluted = reopened.get_job(&polluted.id).unwrap().unwrap();
        let kept_selected = reopened.get_job(&selected_id).unwrap().unwrap();
        assert_eq!(
            repaired_polluted.status,
            JobStatus::Listed,
            "Legacy auto-queued placeholder row must be demoted back to Listed on startup"
        );
        assert_eq!(
            kept_selected.status,
            JobStatus::Ready,
            "Genuinely queued video with valid destination_path must remain Ready"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn download_and_install_update_guards_active_queues_and_pauses_when_forced() {
        let base = std::env::temp_dir().join(format!("ms-gpui-upd-test-{}", Uuid::new_v4()));
        let app_dir = base.join("app_data");
        let backend = Backend::new_for_test(app_dir.clone()).unwrap();

        let mut q = backend
            .create_queue_tab(Some("Active".to_string()), Some(TabType::Encode))
            .unwrap();
        q.is_running = true;
        q.is_paused = false;
        backend.scheduler.db.upsert_queue(&q).unwrap();

        let job = make_test_job(
            "job-upd-1",
            &q.id,
            1,
            &base.join("src.mp4"),
            &base.join("dst.mp4"),
            JobStatus::Encoding,
        );
        backend.scheduler.db.upsert_job(&job).unwrap();

        let slot = Arc::new(Mutex::new(None));
        let err = backend
            .download_and_install_update(
                "https://github.com/linwe2012/media-shack/releases/download/v9.9.9/test.zip",
                "test.zip",
                false,
                slot.clone(),
            )
            .unwrap_err();
        assert!(
            err.to_ascii_lowercase().contains("currently running"),
            "Expected active encode guard error, got: {err}"
        );

        let err_untrusted = backend
            .download_and_install_update(
                "https://evil.example.com/payload.zip",
                "payload.zip",
                true,
                slot,
            )
            .unwrap_err();
        assert!(err_untrusted.contains("untrusted"));
        let paused_q = backend.scheduler.db.get_queue(&q.id).unwrap().unwrap();
        assert!(!paused_q.is_running);
        assert!(paused_q.is_paused);
        assert_eq!(
            paused_q.waiting_reason.as_deref(),
            Some("Paused for update")
        );

        backend.release_instance_lock();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn encoded_vs_original_comparison_reports_nonzero_delta_without_stale_buffer() {
        let Ok((ffmpeg, _ffprobe)) = media_shack_core::tools::find_tool_pair(None, None, None)
        else {
            return;
        };
        let grabber = media_shack_core::mpv_decoder::MpvFramePairDecoder::new();
        if grabber.available().is_err() {
            return;
        }
        let tmp = TestTempDir::new();
        let orig = tmp.path().join("orig.mp4");
        let enc = tmp.path().join("enc.mkv");
        let gen_orig = std::process::Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=160x120:rate=24:duration=1",
                "-c:v",
                "libx264",
                "-crf",
                "16",
                "-pix_fmt",
                "yuv420p",
                orig.to_str().unwrap(),
            ])
            .output()
            .expect("generate orig");
        assert!(gen_orig.status.success());

        let gen_enc = std::process::Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-y",
                "-i",
                orig.to_str().unwrap(),
                "-c:v",
                "libx264",
                "-crf",
                "42",
                "-pix_fmt",
                "yuv420p",
                enc.to_str().unwrap(),
            ])
            .output()
            .expect("generate heavily compressed enc");
        assert!(gen_enc.status.success());

        let (same_orig, _, same_enc, _) = grabber
            .decode_pair_keep_open(&orig, &orig, 0.25, 0.25, 320)
            .expect("decode identical source pair via persistent libmpv");
        let (_, identical_mae_pct, identical_psnr_db) = crate::mpv_player::compute_frame_delta_bgra(
            &same_orig,
            &same_enc,
            8.0,
            crate::mpv_player::DeltaVizMode::Heatmap,
        );
        assert_eq!(identical_mae_pct, 0.0, "identical decoded frames must have zero delta");
        assert!(identical_psnr_db >= 99.9, "identical decoded frames must have perfect PSNR");

        let (orig_bgra, _t1, enc_bgra, _t2) = grabber
            .decode_pair_keep_open(&orig, &enc, 0.25, 0.25, 320)
            .expect("decode comparison pair via dual libmpv");
        let (_delta_img, mae_pct, psnr_db) = crate::mpv_player::compute_frame_delta_bgra(
            &orig_bgra,
            &enc_bgra,
            8.0,
            crate::mpv_player::DeltaVizMode::Heatmap,
        );
        assert!(
            mae_pct > 0.0,
            "Lossy re-encode must produce non-zero MAE (got {mae_pct:.4}% — stale pixel buffer regression!)"
        );
        assert!(
            psnr_db < 99.9,
            "Lossy re-encode must produce finite PSNR < 99.9 dB (got {psnr_db:.2} dB)"
        );

        let (last_orig, _, last_enc, _) = grabber
            .decode_pair_keep_open(&orig, &enc, 0.96, 0.96, 320)
            .expect("persistent decoder must seek to the last source/output frames");
        let (_, last_mae_pct, _) = crate::mpv_player::compute_frame_delta_bgra(
            &last_orig,
            &last_enc,
            8.0,
            crate::mpv_player::DeltaVizMode::Heatmap,
        );
        assert!(last_mae_pct > 0.0, "last-frame seek must return fresh differing pixels");
        grabber.release();
    }
}
