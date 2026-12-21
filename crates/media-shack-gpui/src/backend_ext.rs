use crate::backend::Backend;
use gpui_kit::{ImageSource, RenderImage};
use image::{Frame, RgbaImage};
use media_shack_core::analysis::{BlackFrozenReport, CacheStats};
use media_shack_core::catalog::{
    AssetDetail, CatalogFilter, CatalogPage, CatalogStats, LibraryRoot, VolumeRecord,
};
use media_shack_core::duplicates::{DuplicateGroup, DuplicateScanSummary};
use media_shack_core::integrity::IntegrityCheckRecord;
use media_shack_core::intelligence::{
    FaceEngineStatus, FaceGroupRecord, FaceObservationRecord, LlmConfig, LlmOrganizationProposal,
    OcrDetectionRecord, SemanticSearchHit, TagSuggestionRecord, VisionEngineStatus,
};
pub use media_shack_core::metadata_interop::{ConflictPolicy, MetadataSyncReport};
use media_shack_core::models::*;
use media_shack_core::organize::{
    BatchOpExecResult, CollectionRecord, FileOpPreviewResult, OperationHistorySummary,
    RenameOptions, TagRecord,
};
use media_shack_core::preview::{compute_frame_delta_jpeg, LiveFrameBytes};
use media_shack_core::queue_ops::{BatchResolveResult, PendingJobPatch, StartQueueResponse};
use media_shack_core::recovery;
use media_shack_core::tasks::{ResourceBudgets, TaskRecord};
use media_shack_core::updater::{UpdateCheckResult, UpdateDownloadProgress, UpdateDownloadResult};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub use media_shack_core::app_service::{
    BatchJobOutcomes, CommitImportItem, JobComparisonAvailability, LiveExtractedTag,
    LiveFeedEntry, OrganizeOpKind, OrganizeOpProgress,
};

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

/// Maximum number of decoded poster `RenderImage` entries held in RAM.
/// At 480×270 BGRA (~506 KiB each), 512 entries is ~256 MiB worst-case.
pub const DECODED_POSTER_CACHE_MAX_ENTRIES: usize = 512;
/// Maximum total decoded pixel bytes held in the in-memory poster LRU cache.
pub const DECODED_POSTER_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;

struct DecodedPosterEntry {
    image: Arc<RenderImage>,
    byte_len: usize,
    seq: u64,
}

struct DecodedPosterCache {
    entries: HashMap<PathBuf, DecodedPosterEntry>,
    order: std::collections::VecDeque<(PathBuf, u64)>,
    total_bytes: usize,
    next_seq: u64,
    max_entries: usize,
    max_bytes: usize,
}

impl DecodedPosterCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: std::collections::VecDeque::new(),
            total_bytes: 0,
            next_seq: 0,
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
        }
    }

    fn contains(&self, path: &Path) -> bool {
        self.entries.contains_key(path)
    }

    fn get(&mut self, path: &Path) -> Option<Arc<RenderImage>> {
        let entry = self.entries.get_mut(path)?;
        self.next_seq = self.next_seq.wrapping_add(1);
        let seq = self.next_seq;
        entry.seq = seq;
        let image = Arc::clone(&entry.image);
        self.order.push_back((path.to_path_buf(), seq));
        self.maybe_compact_order();
        Some(image)
    }

    fn insert(&mut self, path: PathBuf, image: Arc<RenderImage>, byte_len: usize) {
        if let Some(prev) = self.entries.remove(&path) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.byte_len);
        }
        self.next_seq = self.next_seq.wrapping_add(1);
        let seq = self.next_seq;
        self.total_bytes = self.total_bytes.saturating_add(byte_len);
        self.entries.insert(
            path.clone(),
            DecodedPosterEntry {
                image,
                byte_len,
                seq,
            },
        );
        self.order.push_back((path, seq));
        self.evict_if_needed();
        self.maybe_compact_order();
    }

    fn remove(&mut self, path: &Path) -> bool {
        if let Some(prev) = self.entries.remove(path) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.byte_len);
            true
        } else {
            false
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_bytes = 0;
    }

    fn evict_if_needed(&mut self) {
        while self.entries.len() > self.max_entries
            || (self.total_bytes > self.max_bytes && self.entries.len() > 1)
        {
            let Some((candidate_path, candidate_seq)) = self.order.pop_front() else {
                break;
            };
            let is_live = self
                .entries
                .get(&candidate_path)
                .is_some_and(|e| e.seq == candidate_seq);
            if is_live {
                if let Some(removed) = self.entries.remove(&candidate_path) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.byte_len);
                }
            }
        }
    }

    fn maybe_compact_order(&mut self) {
        if self.order.len() > self.entries.len().saturating_mul(4).saturating_add(64) {
            let entries = &self.entries;
            self.order
                .retain(|(p, seq)| entries.get(p).is_some_and(|e| e.seq == *seq));
        }
    }
}

fn decoded_poster_cache() -> &'static Mutex<DecodedPosterCache> {
    static DECODED_POSTER_IMAGES: OnceLock<Mutex<DecodedPosterCache>> = OnceLock::new();
    DECODED_POSTER_IMAGES.get_or_init(|| {
        Mutex::new(DecodedPosterCache::new(
            DECODED_POSTER_CACHE_MAX_ENTRIES,
            DECODED_POSTER_CACHE_MAX_BYTES,
        ))
    })
}

/// Decodes JPEG/PNG bytes into a BGRA `RgbaImage` matching GPUI `RenderImage` pixel order.
pub fn decode_image_bytes_to_bgra(bytes: &[u8]) -> Option<RgbaImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let mut rgba: RgbaImage = img.into_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(rgba)
}

fn decode_image_bytes_with_size(bytes: &[u8]) -> Option<(Arc<RenderImage>, usize)> {
    let bgra = decode_image_bytes_to_bgra(bytes)?;
    let byte_len = bgra.as_raw().len();
    Some((Arc::new(RenderImage::new(vec![Frame::new(bgra)])), byte_len))
}

/// Decodes JPEG/PNG bytes into a GPUI BGRA `RenderImage`.
pub fn decode_image_bytes_to_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    decode_image_bytes_with_size(bytes).map(|(img, _)| img)
}

fn read_poster_file_bytes(app_data_dir: &Path, path: &Path) -> Option<Vec<u8>> {
    if media_shack_core::cache_crypto::is_encrypted_path(path) {
        media_shack_core::cache_crypto::read_cache_file_bytes(app_data_dir, path).ok()
    } else {
        std::fs::read(path).ok()
    }
}

/// Decodes a cached poster file (plain `.jpg` or encrypted `.msenc`) on a background thread
/// and inserts the resulting `RenderImage` into the bounded LRU cache so scrolling displays
/// thumbnails immediately without waiting for on-paint decoding.
pub fn predecode_cached_image_path(app_data_dir: &Path, path: &Path) -> bool {
    if let Ok(guard) = decoded_poster_cache().lock() {
        if guard.contains(path) {
            return true;
        }
    }
    let Some(bytes) = read_poster_file_bytes(app_data_dir, path) else {
        return false;
    };
    let Some((rendered, byte_len)) = decode_image_bytes_with_size(&bytes) else {
        return false;
    };
    if let Ok(mut guard) = decoded_poster_cache().lock() {
        guard.insert(path.to_path_buf(), rendered, byte_len);
    }
    true
}

/// Returns `true` if `path` is already decoded in the in-memory poster LRU cache.
pub fn is_cached_image_decoded(path: &Path) -> bool {
    decoded_poster_cache()
        .lock()
        .map(|guard| guard.contains(path))
        .unwrap_or(false)
}

/// Evicts a single poster path from the decoded in-memory LRU cache (e.g. on retry or replacement).
pub fn evict_decoded_image_path(path: &Path) {
    if let Ok(mut guard) = decoded_poster_cache().lock() {
        guard.remove(path);
    }
}

/// Clears all decoded posters from the in-memory LRU cache.
pub fn clear_decoded_image_cache() {
    if let Ok(mut guard) = decoded_poster_cache().lock() {
        guard.clear();
    }
}

/// Returns a GPUI `ImageSource` for a cached image path.
/// Uses the in-memory decoded `RenderImage` LRU cache for both plain `.jpg` and encrypted `.msenc`
/// files so background-predecoded thumbnails paint immediately on scroll.
pub fn cached_image_source(app_data_dir: &Path, path: PathBuf) -> ImageSource {
    if let Ok(mut guard) = decoded_poster_cache().lock() {
        if let Some(existing) = guard.get(&path) {
            return ImageSource::Render(existing);
        }
    }
    if !media_shack_core::cache_crypto::is_encrypted_path(&path) {
        return ImageSource::from(path);
    }
    if let Ok(bytes) = media_shack_core::cache_crypto::read_cache_file_bytes(app_data_dir, &path) {
        if let Some((rendered, byte_len)) = decode_image_bytes_with_size(&bytes) {
            if let Ok(mut guard) = decoded_poster_cache().lock() {
                guard.insert(path, rendered.clone(), byte_len);
            }
            return ImageSource::Render(rendered);
        }
    }
    ImageSource::from(path)
}

fn jpeg_from_data_url(data_url: &str) -> Option<Vec<u8>> {
    decode_base64_str(data_url.split_once("base64,")?.1).ok()
}

// The seek API is also used by Tauri. It returns data URLs, but GPUI needs
// the source images only and always computes the chosen visualization locally.
fn build_frames_from_live_bundle(
    b: LiveComparisonBundle,
    include_delta: bool,
    delta_gain: f64,
    viz_mode: crate::mpv_player::DeltaVizMode,
) -> DecodedComparisonFrames {
    build_frames_from_live_bytes(
        LiveFrameBytes {
            info: b.info,
            matched_ts_secs: b.matched_ts_secs,
            original: b.orig_data_url.as_deref().and_then(jpeg_from_data_url),
            encoded: b.enc_data_url.as_deref().and_then(jpeg_from_data_url),
        },
        include_delta, delta_gain, viz_mode,
    )
}

fn build_frames_from_live_bytes(
    b: LiveFrameBytes,
    include_delta: bool,
    delta_gain: f64,
    viz_mode: crate::mpv_player::DeltaVizMode,
) -> DecodedComparisonFrames {
    let orig_bgra = b.original.as_deref().and_then(decode_image_bytes_to_bgra).map(Arc::new);
    let enc_bgra = b.encoded.as_deref().and_then(decode_image_bytes_to_bgra).map(Arc::new);
    let orig_image = orig_bgra
        .as_ref()
        .map(|img| crate::mpv_player::render_image_from_bgra((**img).clone()));
    let enc_image = enc_bgra
        .as_ref()
        .map(|img| crate::mpv_player::render_image_from_bgra((**img).clone()));
    let mut frames = DecodedComparisonFrames {
        info: b.info,
        matched_ts_secs: b.matched_ts_secs,
        orig_bgra,
        enc_bgra,
        orig_image,
        enc_image,
        delta_image: None,
        mae_pct: None,
        psnr_db: None,
    };
    if include_delta {
        frames.recompute_delta(delta_gain, viz_mode);
    }
    frames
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
    pub fn image_source_for_path(&self, path: PathBuf) -> ImageSource {
        cached_image_source(&self.app_data_dir, path)
    }

    pub fn predecode_poster_path(&self, path: &Path) -> bool {
        predecode_cached_image_path(&self.app_data_dir, path)
    }

    pub fn is_poster_decoded(&self, path: &Path) -> bool {
        is_cached_image_decoded(path)
    }

    pub fn evict_decoded_poster_path(&self, path: &Path) {
        evict_decoded_image_path(path);
    }

    pub fn clear_decoded_poster_cache(&self) {
        clear_decoded_image_cache();
    }

    // =========================================================================
    // Phase 1: Queue, Tabs, Presets, Profiles, Filters, Preflight & Staging
    // =========================================================================

    pub fn rename_queue_tab(&self, queue_id: &str, name: &str) -> Result<(), String> {
        self.service.rename_queue_tab(queue_id, name)
    }

    pub fn reorder_queue_tabs(&self, ordered_queue_ids: &[String]) -> Result<(), String> {
        self.service.reorder_queue_tabs(ordered_queue_ids)
    }

    pub fn get_ui_filters(&self) -> Result<serde_json::Value, String> {
        self.service.get_ui_filters()
    }

    pub fn save_ui_filters(&self, section: &str, value: serde_json::Value) -> Result<(), String> {
        self.service.save_ui_filters(section, value)
    }

    pub fn start_import_scan(
        &self,
        queue_id: &str,
        paths: &[PathBuf],
        recursive: Option<bool>,
        destination_root_override: Option<&str>,
        defer_probe: Option<bool>,
    ) -> Result<ImportScanResult, String> {
        self.service.start_import_scan_sync(
            queue_id,
            paths,
            recursive,
            destination_root_override,
            defer_probe,
            |_| {},
        )
    }

    pub fn cancel_tab_import(&self, queue_id: &str) -> bool {
        self.service.cancel_tab_import(queue_id)
    }

    pub fn cancel_import_scan(&self) {
        self.service.cancel_import_scan();
    }

    pub fn commit_staged_import(
        &self,
        queue_id: &str,
        destination_root: &str,
        recipe: EncodeRecipe,
        items: Vec<CommitImportItem>,
    ) -> Result<Vec<JobRecord>, String> {
        self.service
            .commit_staged_import(queue_id, destination_root, recipe, items)
    }

    pub fn commit_staged_import_with_progress<F>(
        &self,
        queue_id: &str,
        destination_root: &str,
        recipe: EncodeRecipe,
        items: Vec<CommitImportItem>,
        on_progress: F,
    ) -> Result<Vec<JobRecord>, String>
    where
        F: FnMut(media_shack_core::scanner::ImportScanProgress),
    {
        self.service.commit_staged_import_with_progress(
            queue_id,
            destination_root,
            recipe,
            items,
            on_progress,
        )
    }

    pub fn resume_pending_probes(&self, initial_delay_ms: u64) -> Result<usize, String> {
        self.service.resume_pending_probes(initial_delay_ms)
    }

    pub fn enqueue_jobs(
        &self,
        queue_id: &str,
        job_ids: &[String],
        reviewed_batch: Option<&str>,
        start_now: bool,
    ) -> Result<StartQueueResponse, String> {
        self.service
            .enqueue_jobs_with_start(queue_id, job_ids, reviewed_batch, start_now)
    }

    pub fn get_selected_jobs(&self, job_ids: &[String]) -> Result<Vec<JobRecord>, String> {
        self.scheduler.db.list_jobs_by_ids(job_ids)
    }

    pub fn check_rows_drive_status(
        rows: &[crate::db::JobRowSummary],
    ) -> media_shack_core::platform::TabDriveStatus {
        media_shack_core::AppService::check_rows_drive_status(rows)
    }

    pub fn check_tab_drive_status(
        &self,
        queue_id: &str,
    ) -> Result<media_shack_core::platform::TabDriveStatus, String> {
        self.service.check_tab_drive_status(queue_id)
    }

    pub fn start_all_ready_queues(
        &self,
        consent_confirmed: Option<bool>,
    ) -> Result<StartQueueResponse, String> {
        self.service.start_all_ready_queues(consent_confirmed)
    }

    pub fn reorder_jobs(&self, queue_id: &str, ordered_job_ids: &[String]) -> Result<(), String> {
        self.service.reorder_jobs(queue_id, ordered_job_ids)
    }

    pub fn remove_pending_jobs(&self, job_ids: &[String]) -> Result<usize, String> {
        self.service.remove_pending_jobs(job_ids)
    }

    pub fn retry_jobs(&self, job_ids: &[String]) -> Result<usize, String> {
        self.service.retry_jobs(job_ids)
    }

    pub fn retry_jobs_tolerant(&self, job_ids: &[String]) -> Result<usize, String> {
        self.service.retry_jobs_tolerant(job_ids)
    }

    pub fn retry_job_with_preset(
        &self,
        job_id: &str,
        preset_id: &str,
        preset_kind: Option<&str>,
    ) -> Result<JobRecord, String> {
        self.service
            .retry_job_with_preset(job_id, preset_id, preset_kind)
    }

    pub fn requeue_job_with_recipe(
        &self,
        job_id: &str,
        recipe: EncodeRecipe,
        compat_overrides: Option<CompatOverrides>,
        destination_path: Option<String>,
    ) -> Result<JobRecord, String> {
        self.service
            .requeue_job_with_recipe(job_id, recipe, compat_overrides, destination_path)
    }

    pub fn update_pending_job(
        &self,
        job_id: &str,
        patch: PendingJobPatch,
    ) -> Result<JobRecord, String> {
        self.service.update_pending_job(job_id, patch)
    }

    pub fn save_named_preset(
        &self,
        name: &str,
        recipe: &EncodeRecipe,
    ) -> Result<NamedPreset, String> {
        self.service.save_named_preset(name, recipe)
    }

    pub fn save_named_preset_with_options(
        &self,
        id: Option<&str>,
        name: &str,
        recipe: &EncodeRecipe,
        playground_only: bool,
    ) -> Result<NamedPreset, String> {
        self.service
            .save_named_preset_with_options(id, name, recipe, playground_only)
    }

    pub fn set_named_preset_playground_only(
        &self,
        id: &str,
        playground_only: bool,
    ) -> Result<NamedPreset, String> {
        self.service
            .set_named_preset_playground_only(id, playground_only)
    }

    pub fn delete_named_preset(&self, id: &str) -> Result<(), String> {
        self.service.delete_named_preset(id)
    }

    pub fn save_profile_from_queue(
        &self,
        queue_id: &str,
        name: &str,
        existing_profile_id: Option<&str>,
    ) -> Result<Profile, String> {
        self.service
            .save_profile_from_queue(queue_id, name, existing_profile_id)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<(), String> {
        self.service.delete_profile(profile_id)
    }

    pub fn check_queue_preflight(
        &self,
        queue_id: &str,
        output_config_override: Option<OutputConfig>,
        destination_root_override: Option<String>,
    ) -> Result<QueuePreflightReport, String> {
        self.service.check_queue_preflight(
            queue_id,
            output_config_override,
            destination_root_override,
        )
    }

    pub fn reset_permanent_replace_confirmations(&self) -> Result<(), String> {
        self.service.reset_permanent_replace_confirmations()
    }

    pub fn get_staged_output_info(&self, job_id: &str) -> Result<StagedOutputInfo, String> {
        self.service.get_staged_output_info(job_id)
    }

    pub fn prepare_staged_copy_review(
        &self,
        job_id: &str,
    ) -> Result<Option<media_shack_core::queue_ops::copy_review::CopyReview>, String> {
        self.service.prepare_staged_copy_review(job_id)
    }

    pub fn apply_staged_copy_review(
        &self,
        job_id: &str,
        token: &str,
        choices: Vec<media_shack_core::queue_ops::copy_review::CopyChoice>,
    ) -> Result<Vec<media_shack_core::queue_ops::copy_review::CopyActionResult>, String> {
        self.service.apply_staged_copy_review(job_id, token, choices)
    }

    pub fn resolve_staged_publish(
        &self,
        job_id: &str,
        action: &str,
        target_path: Option<&str>,
        keep_original_backup: bool,
    ) -> Result<JobRecord, String> {
        self.service
            .resolve_staged_publish(job_id, action, target_path, keep_original_backup)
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
        self.service.batch_resolve_staged_publish(
            job_ids,
            action,
            target_dir,
            path_template,
            regex_find,
            regex_replace,
            keep_original_backup,
        )
    }

    pub fn get_replace_original_capabilities(
        &self,
        job_id: &str,
    ) -> Result<DestinationCapabilities, String> {
        self.service.get_replace_original_capabilities(job_id)
    }

    pub fn replace_original_with_completed_output(
        &self,
        job_id: &str,
        permanent_delete: bool,
    ) -> Result<JobRecord, String> {
        self.service
            .replace_original_with_completed_output(job_id, permanent_delete)
    }

    pub fn replace_original_with_completed_output_options(
        &self,
        job_id: &str,
        permanent_delete: bool,
        keep_backup: bool,
    ) -> Result<JobRecord, String> {
        self.service.replace_original_with_completed_output_options(
            job_id,
            permanent_delete,
            keep_backup,
        )
    }

    pub fn replace_original_with_completed_output_review(
        &self,
        job_id: &str,
        permanent_delete: bool,
        keep_backup: bool,
        review_token: Option<&str>,
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<JobRecord, String> {
        self.service.replace_original_with_verification(
            job_id,
            permanent_delete,
            keep_backup,
            review_token,
            verify,
        )
    }

    pub fn replace_original_with_scoped_backup(
        &self,
        job_id: &str,
        permanent_delete: bool,
        keep_backup: bool,
        review_token: Option<&str>,
        backup_scope: Option<&crate::models::ReplaceBackupRequest>,
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<JobRecord, String> {
        self.service.replace_original_with_backup_preference(
            job_id, permanent_delete, keep_backup, review_token, backup_scope, verify,
        )
    }

    pub fn delta_rescan_tab_source_with_control(
        &self,
        queue_id: &str,
        target_source: Option<&str>,
        cancel: &std::sync::atomic::AtomicBool,
        on_progress: impl Fn(&media_shack_core::app_service::import_probe::RescanProgressEvent) + Send + Sync,
    ) -> Result<media_shack_core::app_service::DeltaScanReport, String> {
        self.service.delta_rescan_tab_source_with_control(
            queue_id,
            target_source,
            cancel,
            on_progress,
        )
    }

    pub fn trash_selected_originals(
        &self,
        job_ids: &[String],
        allow_permanent_delete: bool,
    ) -> Result<BatchJobOutcomes, String> {
        self.service
            .trash_selected_originals(job_ids, allow_permanent_delete)
    }

    pub fn trash_selected_originals_review(
        &self,
        ids: &[String],
        allow_permanent_delete: bool,
        tokens: &HashMap<String, String>,
    ) -> Result<BatchJobOutcomes, String> {
        self.service
            .trash_selected_originals_review(ids, allow_permanent_delete, tokens)
    }

    pub fn revert_jobs_to_original(&self, job_ids: &[String]) -> Result<BatchJobOutcomes, String> {
        self.service.revert_jobs_to_original(job_ids)
    }

    pub fn revert_jobs_to_original_review(
        &self,
        ids: &[String],
        tokens: &HashMap<String, String>,
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<BatchJobOutcomes, String> {
        self.service.revert_jobs_to_original_with_verification(ids, Some(tokens), |_| {}, verify)
    }

    pub fn delete_job_outputs(
        &self,
        job_ids: &[String],
        move_to_trash: bool,
    ) -> Result<BatchJobOutcomes, String> {
        self.service.delete_job_outputs(job_ids, move_to_trash)
    }

    pub fn delete_job_outputs_review(
        &self,
        ids: &[String],
        move_to_trash: bool,
        tokens: &HashMap<String, String>,
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<BatchJobOutcomes, String> {
        self.service
            .delete_job_outputs_with_verification(ids, move_to_trash, Some(tokens), |_| {}, verify)
    }

    pub fn rename_job_source(&self, job_id: &str, new_name: &str) -> Result<JobRecord, String> {
        self.service.rename_job_source(job_id, new_name)
    }

    pub fn delete_job_sources(
        &self,
        job_ids: &[String],
        move_to_trash: bool,
    ) -> Result<BatchJobOutcomes, String> {
        self.service.delete_job_sources(job_ids, move_to_trash)
    }

    pub fn dequeue_jobs_with_cleanup(
        &self,
        job_ids: &[String],
        delete_outputs: Option<bool>,
        on_progress: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<usize, String> {
        self.service
            .dequeue_jobs_with_progress(job_ids, delete_outputs, on_progress)
    }

    pub fn reassociate_orphaned_outputs(
        &self,
        queue_id: &str,
    ) -> Result<ReassociateOutputsResult, String> {
        self.service.reassociate_orphaned_outputs(queue_id)
    }

    pub fn clean_empty_output_folders(
        &self,
        queue_id: &str,
    ) -> Result<CleanEmptyFoldersResult, String> {
        self.service.clean_empty_output_folders(queue_id)
    }

    pub fn get_cleanup_candidates(&self, queue_id: &str) -> Result<Vec<CleanupCandidate>, String> {
        self.service.get_cleanup_candidates(queue_id)
    }

    pub fn get_cleanup_candidates_for_jobs(
        &self,
        queue_id: &str,
        selected_job_ids: Option<&[String]>,
    ) -> Result<Vec<CleanupCandidate>, String> {
        self.service
            .get_cleanup_candidates_for_jobs(queue_id, selected_job_ids)
    }

    pub fn locate_ffmpeg_tools(
        &self,
        ffmpeg_path: Option<&str>,
        ffprobe_path: Option<&str>,
        tools_dir: Option<&str>,
    ) -> Result<ToolStatus, String> {
        self.service
            .locate_ffmpeg_tools(ffmpeg_path, ffprobe_path, tools_dir, false)
    }

    pub fn reset_ffmpeg_tools_to_auto(&self) -> Result<ToolStatus, String> {
        self.service.reset_ffmpeg_tools_to_auto()
    }

    pub fn ffmpeg_source_mode(&self) -> &'static str {
        self.service.ffmpeg_source_mode()
    }

    pub fn use_managed_ffmpeg_tools(&self) -> Result<ToolStatus, String> {
        self.service.use_managed_ffmpeg_tools()
    }

    pub fn sample_system_cpu_times(&self) -> Option<media_shack_core::platform::SystemCpuTimes> {
        media_shack_core::platform::sample_system_cpu_times()
    }

    pub fn set_volume_reserve(
        &self,
        volume_id: &str,
        mount_hint: &str,
        reserve_bytes: u64,
    ) -> Result<(), String> {
        self.service
            .set_volume_reserve(volume_id, mount_hint, reserve_bytes)
    }

    pub fn recheck_volumes(&self) {
        self.service.recheck_volumes()
    }

    pub fn reveal_output(&self, path: &str) -> Result<(), String> {
        self.service.reveal_output(path)
    }

    pub fn reveal_folder(&self, path: &str) -> Result<(), String> {
        self.service.reveal_folder(path)
    }

    pub fn reveal_staged_file(&self, job_id: &str) -> Result<(), String> {
        self.service.reveal_staged_file(job_id)
    }

    pub fn open_external_url(&self, url: &str) -> Result<(), String> {
        self.service.open_external_url(url)
    }

    pub fn clear_hash_cache(&self) -> Result<usize, String> {
        self.service.clear_hash_cache()
    }

    // =========================================================================
    // Phase 2: Sample Preview, GPUI Live Comparison & Storyboard Frames
    // =========================================================================

    pub fn request_sample_preview(
        &self,
        job_id: &str,
        start_secs: Option<f64>,
    ) -> Result<SamplePreviewState, String> {
        self.service.request_sample_preview(job_id, start_secs)
    }

    pub fn get_sample_preview_state(&self) -> Option<SamplePreviewState> {
        self.service.get_sample_preview_state()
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
            orig_image: Some(crate::mpv_player::render_image_from_bgra(
                (*orig_arc).clone(),
            )),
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
        if let Ok(mut g) = self.gpui_live_state.lock() {
            *g = None;
        }
        self.frame_grabber.release();
        let (ffmpeg_opt, _) = self.service.tool_paths();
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

        let (ffmpeg_opt, _) = self.service.tool_paths();
        let ffmpeg_path = ffmpeg_opt.ok_or_else(|| "ffmpeg not configured".to_string())?;
        let b = self.scheduler.previews.seek_live_preview_for_session(
            ffmpeg_path,
            job_id.to_string(),
            Some(session_id),
            Some(request_id),
            ts_secs,
            false, // avoid a redundant RGB JPEG round-trip before rendering the native delta
            delta_gain,
        )?;
        Ok(build_frames_from_live_bundle(
            b,
            include_delta,
            delta_gain,
            viz_mode,
        ))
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

        build_frames_from_live_bytes(
            self.scheduler.previews.live_frame_bytes(), include_delta, delta_gain, viz_mode,
        )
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
        if let Ok((orig_bgra, matched_orig, enc_bgra, _matched_enc)) =
            self.frame_grabber.decode_pair_keep_open(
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
                orig_image: Some(crate::mpv_player::render_image_from_bgra(
                    (*orig_arc).clone(),
                )),
                enc_image: Some(crate::mpv_player::render_image_from_bgra((*enc_arc).clone())),
                orig_bgra: Some(orig_arc),
                enc_bgra: Some(enc_arc),
                delta_image,
                mae_pct,
                psnr_db,
            });
        }

        let (ffmpeg_opt, _) = self.service.tool_paths();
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
        self.service.get_job_comparison_availability(job_id)
    }

    pub fn extract_storyboard_frames(
        &self,
        source_path: &str,
        duration_secs: f64,
    ) -> Result<Vec<(f64, PathBuf)>, String> {
        self.service
            .extract_storyboard_frames(source_path, duration_secs)
    }

    // =========================================================================
    // Phase 3: Repair & Archival Integrity
    // =========================================================================

    pub fn get_tab_repair_items(&self) -> HashMap<String, TabRepairItemState> {
        self.service.get_tab_repair_items()
    }

    pub fn update_repair_tab_meta(
        &self,
        queue_id: &str,
        refs: Vec<String>,
        video_only: bool,
        deep_scan: bool,
        timeout_secs: u64,
    ) -> Result<(), String> {
        self.service
            .update_repair_tab_meta(queue_id, refs, video_only, deep_scan, timeout_secs)
    }

    pub fn run_tab_repair_diagnosis(
        &self,
        queue_id: &str,
        job_id: &str,
    ) -> Result<TabRepairItemState, String> {
        self.service.run_tab_repair_diagnosis(queue_id, job_id)
    }

    pub fn run_tab_repair_execute(
        &self,
        queue_id: &str,
        job_ids: &[String],
    ) -> Result<usize, String> {
        self.service.run_tab_repair_execute(queue_id, job_ids)
    }

    pub fn export_tab_repair_report(
        &self,
        job_id: &str,
        dest_path: &str,
        format: &str,
    ) -> Result<(), String> {
        self.service
            .export_tab_repair_report(job_id, dest_path, format)
    }

    pub fn run_standalone_repair_diagnosis(
        &self,
        input_path: &str,
    ) -> Result<recovery::DiagnosisReport, String> {
        self.service.run_standalone_repair_diagnosis(input_path)
    }

    pub fn run_standalone_repair_execute(
        &self,
        input_path: &str,
        reference_paths: &[String],
        video_only: bool,
        deep_scan: bool,
        timeout_secs: u64,
    ) -> Result<recovery::RecoveryReport, String> {
        self.service.run_standalone_repair_execute(
            input_path,
            reference_paths,
            video_only,
            deep_scan,
            timeout_secs,
        )
    }

    pub fn verify_file_integrity(
        &self,
        file_key: &str,
        full_decode: bool,
    ) -> Result<IntegrityCheckRecord, String> {
        self.service.verify_file_integrity(file_key, full_decode)
    }

    pub fn verify_files_integrity_batch(
        &self,
        file_keys: &[String],
        full_decode: bool,
    ) -> Result<TaskRecord, String> {
        self.service
            .verify_files_integrity_batch(file_keys, full_decode)
    }

    pub fn export_checksum_manifest(
        &self,
        dest_path: &str,
        format: &str,
        file_keys: Option<&[String]>,
    ) -> Result<usize, String> {
        self.service
            .export_checksum_manifest(dest_path, format, file_keys)
    }

    pub fn list_integrity_history(
        &self,
        limit: usize,
    ) -> Result<Vec<IntegrityCheckRecord>, String> {
        self.service.list_integrity_history(limit)
    }

    pub fn create_par2_parity(
        &self,
        target_path: &str,
        redundancy_pct: u32,
    ) -> Result<String, String> {
        self.service.create_par2_parity(target_path, redundancy_pct)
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
        self.service.run_tab_dedupe_scan(
            queue_id,
            also_sha256,
            include_perceptual,
            min_similarity_pct,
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
        self.service.run_tab_dedupe_scan_with_progress(
            queue_id,
            also_sha256,
            include_perceptual,
            min_similarity_pct,
            progress,
            cancel_flag,
            pause_flag,
        )
    }

    pub fn preview_tab_trash(
        &self,
        queue_id: Option<&str>,
        item_ids: &[String],
        removal_reason: RemovalReason,
    ) -> Result<TrashPreviewPlan, String> {
        self.service
            .preview_tab_trash(queue_id, item_ids, removal_reason)
    }

    pub fn execute_tab_trash_plan(&self, plan_id: &str) -> Result<TrashBatchResult, String> {
        self.service.execute_tab_trash_plan(plan_id)
    }

    pub fn tab_get_organize_overview(&self, queue_id: &str) -> Result<TabOrganizeOverview, String> {
        self.service.tab_get_organize_overview(queue_id)
    }

    pub fn tab_extract_watermarks(&self, queue_id: &str) -> Result<usize, String> {
        self.service.tab_extract_watermarks(queue_id)
    }

    pub fn tab_extract_watermarks_with_progress(
        &self,
        queue_id: &str,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
        pause_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<(usize, usize), String> {
        self.service.tab_extract_watermarks_with_progress(
            queue_id,
            progress,
            cancel_flag,
            pause_flag,
        )
    }

    pub fn get_visual_tag_custom_vocab(&self) -> Vec<String> {
        self.service.get_visual_tag_custom_vocab()
    }

    pub fn set_visual_tag_custom_vocab(&self, tags: &[String]) -> Result<Vec<String>, String> {
        self.service.set_visual_tag_custom_vocab(tags)
    }

    pub fn accept_candidate_tag(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        self.service.accept_candidate_tag(asset_id, tag_name)
    }

    pub fn dismiss_candidate_tag(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        self.service.dismiss_candidate_tag(asset_id, tag_name)
    }

    pub fn tab_suggest_tags(
        &self,
        queue_id: &str,
        auto_index_visual: bool,
    ) -> Result<Vec<TagSuggestionRecord>, String> {
        self.service.tab_suggest_tags(queue_id, auto_index_visual)
    }

    pub fn tab_suggest_tags_with_progress(
        &self,
        queue_id: &str,
        auto_index_visual: bool,
        progress: Arc<Mutex<OrganizeOpProgress>>,
        cancel: &std::sync::atomic::AtomicBool,
        pause: &std::sync::atomic::AtomicBool,
    ) -> Result<media_shack_core::app_service::organize_ai::TagSuggestionReport, String> {
        self.service.tab_suggest_tags_controlled(
            queue_id, auto_index_visual, cancel, Some(pause),
            |phase, done, total| {
                if let Ok(mut p) = progress.lock() {
                    p.phase = phase.to_string();
                    p.done = done;
                    p.total = total;
                    p.pct = (total > 0).then(|| done as f64 * 100.0 / total as f64);
                }
            },
        )
    }

    pub fn tab_tag_resources(
        &self,
        job_ids: &[String],
        tag_names: &[String],
    ) -> Result<usize, String> {
        self.service.tab_tag_resources(job_ids, tag_names)
    }

    pub fn tab_tag_resources_with_source(
        &self,
        job_ids: &[String],
        tag_names: &[String],
        source: &str,
    ) -> Result<usize, String> {
        self.service
            .tab_tag_resources_with_source(job_ids, tag_names, source)
    }

    pub fn tab_untag_resource(&self, job_id: &str, tag_name: &str) -> Result<(), String> {
        self.service.tab_untag_resource(job_id, tag_name)
    }

    pub fn tab_run_face_grouping(&self, queue_id: &str) -> Result<usize, String> {
        self.service.tab_run_face_grouping(queue_id)
    }

    pub fn tab_run_face_grouping_with_progress(
        &self,
        queue_id: &str,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
    ) -> Result<usize, String> {
        self.service
            .tab_run_face_grouping_with_progress(queue_id, progress)
    }

    pub fn tab_run_face_grouping_with_control(
        &self,
        queue_id: &str,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
        pause: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<usize, String> {
        self.service
            .tab_run_face_grouping_with_control(queue_id, progress, cancel, pause)
    }

    pub fn tab_label_face_and_tag(
        &self,
        queue_id: &str,
        group_id: &str,
        label: &str,
    ) -> Result<usize, String> {
        self.service
            .tab_label_face_and_tag(queue_id, group_id, label)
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
        self.service.tab_move_by_tag(
            queue_id,
            tag_name,
            dest_dir,
            copy_only,
            dry_run,
            preserve_subfolders,
            collision_policy,
            plan_id,
        )
    }

    pub fn catalog_add_root(&self, path: &str, label: Option<&str>) -> Result<LibraryRoot, String> {
        self.service.catalog_add_root(path, label)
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
        self.service.catalog_add_root_with_options(
            path,
            label,
            recursive,
            exclusions,
            follow_symlinks,
            target_level,
        )
    }

    pub fn catalog_list_roots(&self) -> Result<Vec<LibraryRoot>, String> {
        self.service.catalog_list_roots()
    }

    pub fn catalog_remove_root(&self, root_id: &str, remove_entries: bool) -> Result<(), String> {
        self.service.catalog_remove_root(root_id, remove_entries)
    }

    pub fn catalog_scan_root(&self, root_id: &str) -> Result<TaskRecord, String> {
        self.service.catalog_scan_root(root_id)
    }

    pub fn catalog_refresh_volumes(&self) -> Result<Vec<VolumeRecord>, String> {
        self.service.catalog_refresh_volumes()
    }

    pub fn catalog_query(&self, filter: &CatalogFilter) -> Result<CatalogPage, String> {
        self.service.catalog_query(filter)
    }

    pub fn catalog_get_asset_detail(&self, file_key: &str) -> Result<AssetDetail, String> {
        self.service.catalog_get_asset_detail(file_key)
    }

    pub fn catalog_get_stats(&self) -> Result<CatalogStats, String> {
        self.service.catalog_get_stats()
    }

    pub fn catalog_update_asset_metadata(
        &self,
        asset_id: &str,
        title: Option<&str>,
        description: Option<&str>,
        creator: Option<&str>,
        recorded_at: Option<&str>,
    ) -> Result<(), String> {
        self.service
            .catalog_update_asset_metadata(asset_id, title, description, creator, recorded_at)
    }

    pub fn list_tags(&self) -> Result<Vec<TagRecord>, String> {
        self.service.list_tags()
    }

    pub fn add_tag_alias(&self, tag_id: &str, alias: &str) -> Result<(), String> {
        self.service.add_tag_alias(tag_id, alias)
    }

    pub fn merge_tags(&self, source_tag_id: &str, target_tag_id: &str) -> Result<usize, String> {
        self.service.merge_tags(source_tag_id, target_tag_id)
    }

    pub fn assign_tags_bulk(&self, asset_ids: &[String], tags: &[String]) -> Result<usize, String> {
        self.service.assign_tags_bulk(asset_ids, tags)
    }

    pub fn collections_list(&self) -> Result<Vec<CollectionRecord>, String> {
        self.service.collections_list()
    }

    pub fn collections_save(
        &self,
        id: Option<&str>,
        name: &str,
        description: Option<&str>,
        filter: &CatalogFilter,
    ) -> Result<CollectionRecord, String> {
        self.service
            .collections_save(id, name, description, filter)
    }

    pub fn collections_delete(&self, id: &str) -> Result<(), String> {
        self.service.collections_delete(id)
    }

    pub fn collections_evaluate(&self, id: &str) -> Result<CatalogPage, String> {
        self.service.collections_evaluate(id)
    }

    pub fn organize_preview_rename(
        &self,
        file_keys: &[String],
        opts: &RenameOptions,
    ) -> Result<FileOpPreviewResult, String> {
        self.service.organize_preview_rename(file_keys, opts)
    }

    pub fn organize_preview_move_copy(
        &self,
        file_keys: &[String],
        dest_root: &str,
        folder_template: Option<&str>,
        is_copy: bool,
    ) -> Result<FileOpPreviewResult, String> {
        self.service
            .organize_preview_move_copy(file_keys, dest_root, folder_template, is_copy)
    }

    pub fn organize_execute_batch(
        &self,
        plan_id: &str,
        summary: &str,
    ) -> Result<BatchOpExecResult, String> {
        self.service.organize_execute_batch(plan_id, summary)
    }

    pub fn organize_list_history(&self) -> Result<Vec<OperationHistorySummary>, String> {
        self.service.organize_list_history()
    }

    pub fn organize_undo(&self, operation_id: &str) -> Result<BatchOpExecResult, String> {
        self.service.organize_undo(operation_id)
    }

    pub fn get_similario_settings(&self) -> media_shack_core::duplicates::SimilarioSettings {
        self.service.get_similario_settings()
    }

    pub fn set_similario_settings(
        &self,
        settings: &media_shack_core::duplicates::SimilarioSettings,
    ) -> Result<media_shack_core::duplicates::SimilarioSettings, String> {
        self.service.set_similario_settings(settings)
    }

    pub fn duplicates_run_scan(
        &self,
        also_sha256: bool,
        include_perceptual: bool,
    ) -> Result<DuplicateScanSummary, String> {
        self.service
            .duplicates_run_scan(also_sha256, include_perceptual)
    }

    pub fn duplicates_run_scan_with_progress(
        &self,
        also_sha256: bool,
        include_perceptual: bool,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel_override: Option<Arc<std::sync::atomic::AtomicBool>>,
        pause_override: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<DuplicateScanSummary, String> {
        self.service.duplicates_run_scan_with_progress(
            also_sha256,
            include_perceptual,
            progress,
            cancel_override,
            pause_override,
        )
    }

    pub fn duplicates_list_groups(
        &self,
        match_kind: Option<&str>,
    ) -> Result<Vec<DuplicateGroup>, String> {
        self.service.duplicates_list_groups(match_kind)
    }

    pub fn duplicates_dismiss_edge(&self, edge_id: &str) -> Result<(), String> {
        self.service.duplicates_dismiss_edge(edge_id)
    }

    pub fn duplicates_merge_tags(
        &self,
        from_asset_ids: &[String],
        into_asset_id: &str,
    ) -> Result<usize, String> {
        self.service
            .duplicates_merge_tags(from_asset_ids, into_asset_id)
    }

    pub fn metadata_sync_os_tags(
        &self,
        file_keys: &[String],
        mode: &str,
    ) -> Result<Vec<MetadataSyncReport>, String> {
        self.service.metadata_sync_os_tags(file_keys, mode)
    }

    pub fn metadata_export_sidecars(&self, file_keys: &[String]) -> Result<usize, String> {
        self.service.metadata_export_sidecars(file_keys)
    }

    pub fn metadata_import_sidecar(
        &self,
        file_key: &str,
        policy: ConflictPolicy,
    ) -> Result<MetadataSyncReport, String> {
        media_shack_core::metadata_interop::import_sidecar_for_file(
            &self.scheduler.db,
            file_key,
            policy,
        )
    }

    pub fn metadata_write_embedded(
        &self,
        file_key: &str,
        tags: &[String],
        title: Option<&str>,
        creator: Option<&str>,
    ) -> Result<String, String> {
        let (ffmpeg_opt, _) = self.service.tool_paths();
        let et_setting: Option<String> = self
            .scheduler
            .db
            .get_setting::<String>("exiftool_path")
            .ok()
            .flatten();
        let et = media_shack_core::metadata_interop::discover_exiftool(et_setting.as_deref());
        media_shack_core::metadata_interop::write_embedded_metadata_lossless(
            &self.scheduler.db,
            et.as_deref(),
            ffmpeg_opt.as_deref(),
            file_key,
            tags,
            title,
            creator,
        )
    }

    pub fn transcode_enqueue_from_catalog(
        &self,
        queue_id: &str,
        file_keys: &[String],
    ) -> Result<usize, String> {
        self.service
            .transcode_enqueue_from_catalog(queue_id, file_keys)
    }

    pub fn ocr_list_detections(
        &self,
        review_status: Option<&str>,
    ) -> Result<Vec<OcrDetectionRecord>, String> {
        self.service.ocr_list_detections(review_status)
    }

    pub fn ocr_review_batch(
        &self,
        detection_ids: &[String],
        approve: bool,
        tag_prefix: Option<&str>,
    ) -> Result<usize, String> {
        self.service
            .ocr_review_batch(detection_ids, approve, tag_prefix)
    }

    pub fn ocr_list_creator_aliases(&self) -> Result<HashMap<String, String>, String> {
        self.service.ocr_list_creator_aliases()
    }

    pub fn ocr_save_creator_alias(&self, alias: &str, canonical: &str) -> Result<(), String> {
        self.service.ocr_save_creator_alias(alias, canonical)
    }

    pub fn vision_get_engine_status(&self) -> Result<VisionEngineStatus, String> {
        self.service.vision_get_engine_status()
    }

    pub fn vision_set_engine_mode(&self, mode: &str) -> Result<VisionEngineStatus, String> {
        self.service.vision_set_engine_mode(mode)
    }

    pub fn vision_download_model(&self) -> Result<VisionEngineStatus, String> {
        self.service.vision_download_model()
    }

    pub fn semantic_index_files(&self, file_keys: &[String]) -> Result<usize, String> {
        self.service.semantic_index_files(file_keys)
    }

    pub fn semantic_index_files_with_errors(
        &self,
        file_keys: &[String],
    ) -> Result<(usize, Vec<(String, String)>), String> {
        self.service.semantic_index_files_with_errors(file_keys)
    }

    pub fn semantic_search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SemanticSearchHit>, String> {
        self.service.semantic_search(query, limit)
    }

    pub fn dismiss_tag_suggestion(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        self.service.dismiss_tag_suggestion(asset_id, tag_name)
    }

    pub fn faces_get_enabled(&self) -> Result<bool, String> {
        self.service.faces_get_enabled()
    }

    pub fn faces_set_enabled(&self, enabled: bool) -> Result<(), String> {
        self.service.faces_set_enabled(enabled)
    }

    pub fn faces_get_engine_status(&self) -> Result<FaceEngineStatus, String> {
        self.service.faces_get_engine_status()
    }

    pub fn faces_set_engine_mode(&self, mode: &str) -> Result<FaceEngineStatus, String> {
        self.service.faces_set_engine_mode(mode)
    }

    pub fn faces_download_models(&self) -> Result<FaceEngineStatus, String> {
        self.service.faces_download_models()
    }

    pub fn faces_list_groups(&self) -> Result<Vec<FaceGroupRecord>, String> {
        self.service.faces_list_groups()
    }

    pub fn faces_list_observations(
        &self,
        group_id: &str,
    ) -> Result<Vec<FaceObservationRecord>, String> {
        self.service.faces_list_observations(group_id)
    }

    pub fn faces_merge_groups(&self, source_id: &str, target_id: &str) -> Result<(), String> {
        self.service.faces_merge_groups(source_id, target_id)
    }

    pub fn faces_split_observation(&self, observation_id: &str) -> Result<String, String> {
        self.service.faces_split_observation(observation_id)
    }

    pub fn faces_exclude_observation(&self, observation_id: &str) -> Result<(), String> {
        self.service.faces_exclude_observation(observation_id)
    }

    pub fn faces_purge_all_biometrics(&self) -> Result<usize, String> {
        self.service.faces_purge_all_biometrics()
    }

    pub fn analyze_black_frozen(&self, file_key: &str) -> Result<BlackFrozenReport, String> {
        self.service.analyze_black_frozen(file_key)
    }

    pub fn llm_get_config(&self) -> Result<LlmConfig, String> {
        self.service.llm_get_config()
    }

    pub fn llm_save_config(&self, cfg: &LlmConfig) -> Result<(), String> {
        self.service.llm_save_config(cfg)
    }

    pub fn llm_propose_organization(
        &self,
        instruction: &str,
        file_keys: &[String],
    ) -> Result<LlmOrganizationProposal, String> {
        self.service
            .llm_propose_organization(instruction, file_keys)
    }

    pub fn tasks_list(&self) -> Result<Vec<TaskRecord>, String> {
        self.service.tasks_list()
    }

    pub fn tasks_pause(&self, task_id: &str) -> Result<(), String> {
        self.service.tasks_pause(task_id)
    }

    pub fn tasks_resume(&self, task_id: &str) -> Result<(), String> {
        self.service.tasks_resume(task_id)
    }

    pub fn tasks_cancel(&self, task_id: &str) -> Result<(), String> {
        self.service.tasks_cancel(task_id)
    }

    pub fn tasks_cancel_all(&self) -> Result<usize, String> {
        self.service.tasks_cancel_all()
    }

    pub fn tasks_set_priority(&self, task_id: &str, priority: i32) -> Result<(), String> {
        self.service.tasks_set_priority(task_id, priority)
    }

    pub fn tasks_get_budgets(&self) -> Result<ResourceBudgets, String> {
        self.service.tasks_get_budgets()
    }

    pub fn tasks_save_budgets(&self, budgets: ResourceBudgets) -> Result<ResourceBudgets, String> {
        self.service.tasks_save_budgets(budgets)
    }

    pub fn tasks_get_policy(&self) -> Result<media_shack_core::tasks::BackgroundTaskPolicy, String> {
        self.service.tasks_get_policy()
    }

    pub fn tasks_save_policy(
        &self,
        policy: media_shack_core::tasks::BackgroundTaskPolicy,
    ) -> Result<media_shack_core::tasks::BackgroundTaskPolicy, String> {
        self.service.tasks_save_policy(policy)
    }

    pub fn tasks_pause_all(&self) -> Result<usize, String> {
        self.service.tasks_pause_all()
    }

    pub fn tasks_resume_all(&self) -> Result<usize, String> {
        self.service.tasks_resume_all()
    }

    pub fn tasks_stop_category(&self, category: &str) -> Result<usize, String> {
        self.service.tasks_stop_category(category)
    }

    pub fn cache_get_stats(&self) -> Result<CacheStats, String> {
        self.service.cache_get_stats()
    }

    pub fn cache_evict(&self, max_bytes: u64) -> Result<u64, String> {
        self.service.cache_evict(max_bytes)
    }

    pub fn cache_clear(&self) -> Result<u64, String> {
        self.service.cache_clear()
    }

    pub fn check_for_updates(&self) -> Result<UpdateCheckResult, String> {
        self.service.check_for_updates(
            env!("CARGO_PKG_VERSION"),
            crate::updater::UpdateTargetProduct::Gpui,
        )
    }

    pub fn download_and_install_update(
        &self,
        download_url: &str,
        asset_name: &str,
        wait_for_running_jobs: bool,
        progress_slot: Arc<Mutex<Option<UpdateDownloadProgress>>>,
    ) -> Result<UpdateDownloadResult, String> {
        self.service.download_and_install_update(
            download_url,
            asset_name,
            wait_for_running_jobs,
            progress_slot,
        )
    }

    pub fn get_resource_catalog(&self) -> media_shack_core::resources::ResourceCatalogStatus {
        self.service.get_resource_catalog()
    }

    pub fn download_resource(
        &self,
        resource_id: &str,
        force: bool,
    ) -> Result<media_shack_core::resources::ResourceDownloadOutcome, String> {
        self.service.download_resource(resource_id, force)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use media_shack_core::db::Database;
    use media_shack_core::platform::capture_file_identity;
    use media_shack_core::queue_ops::{enqueue_jobs_in_db, revert_jobs_to_original_in_scheduler};
    use media_shack_core::scheduler::Scheduler;
    use uuid::Uuid;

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

    fn seed_live_frames(backend: &Backend, width: u32) {
        let frame = |seed: u8| {
            let pixels = image::RgbImage::from_fn(width, width * 9 / 16, |x, y| {
                image::Rgb([(x ^ y) as u8, (x / 5) as u8, (y as u8).wrapping_add(seed)])
            });
            let mut bytes = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 88)
                .encode_image(&pixels).unwrap();
            Some((17, 2.75, bytes))
        };
        let previews = &backend.scheduler.previews;
        *previews.latest_live_orig_jpeg.lock().unwrap() = frame(0);
        *previews.latest_live_jpeg.lock().unwrap() = frame(12);
    }

    #[test]
    fn native_live_pair_matches_ipc_frames_and_metrics_and_never_reuses_missing_frames() {
        use crate::mpv_player::DeltaVizMode;
        let dir = TestTempDir::new();
        let backend = Backend::new_for_test(dir.path().to_owned()).unwrap();
        seed_live_frames(&backend, 96);
        let previews = &backend.scheduler.previews;
        for (mode, enabled) in [(DeltaVizMode::Rgb, true), (DeltaVizMode::Heatmap, true),
            (DeltaVizMode::Rgb, false)] {
            let bundle = previews.get_live_comparison_bundle(enabled, 8.0);
            assert_eq!(bundle.delta_data_url.is_some(), enabled);
            let ipc = build_frames_from_live_bundle(bundle, enabled, 8.0, mode);
            let native = backend.get_live_comparison_bundle(enabled, 8.0, mode);
            assert_eq!(native.orig_bgra, ipc.orig_bgra);
            assert_eq!(native.enc_bgra, ipc.enc_bgra);
            assert_eq!((native.mae_pct, native.psnr_db), (ipc.mae_pct, ipc.psnr_db));
            assert_eq!(native.delta_image.is_some(), enabled);
            assert_eq!(native.matched_ts_secs, Some(2.75));
            assert!(native.orig_image.is_some() && native.enc_image.is_some());
        }
        *previews.latest_live_jpeg.lock().unwrap() = Some((18, 3.25, Vec::new()));
        let empty = backend.get_live_comparison_bundle(true, 8.0, DeltaVizMode::Heatmap);
        assert!(empty.orig_image.is_some());
        assert!(empty.enc_image.is_none() && empty.matched_ts_secs.is_none());
        assert!(empty.delta_image.is_none() && empty.mae_pct.is_none() && empty.psnr_db.is_none());
    }

    #[test]
    #[ignore = "release microbenchmark: acquisition, decode, render buffers and heatmap"]
    fn benchmark_native_live_pair() {
        use crate::mpv_player::DeltaVizMode::Heatmap;
        let dir = TestTempDir::new();
        let backend = Backend::new_for_test(dir.path().to_owned()).unwrap();
        seed_live_frames(&backend, 1280);
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let ipc = backend.scheduler.previews.get_live_comparison_bundle(true, 4.0);
            let ipc = build_frames_from_live_bundle(ipc, true, 4.0, Heatmap);
            let old = start.elapsed();
            let start = std::time::Instant::now();
            let native = backend.get_live_comparison_bundle(true, 4.0, Heatmap);
            let new = start.elapsed();
            assert_eq!((ipc.mae_pct, ipc.psnr_db), (native.mae_pct, native.psnr_db));
            eprintln!("1280x720 live JPEG fallback, IPC {old:?}, direct {new:?}");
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
            original_probe: None,
            original_source_path: None,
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

        std::fs::write(&dst, b"user-replaced-output-file!!").expect("modify dst");
        let res_modified =
            revert_jobs_to_original_in_scheduler(&sched, &[job.id.clone()]).expect("revert call");
        assert_eq!(res_modified.len(), 1);
        assert!(
            res_modified[0].1.is_err(),
            "GPUI revert must refuse modified output"
        );
        assert!(dst.is_file(), "Modified output must stay on disk");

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

        let selected = vec!["job-0010".to_string(), "job-0450".to_string()];
        let (resp, updated) =
            enqueue_jobs_in_db(&db, None, &q.id, &selected, None).expect("enqueue");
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
            is_replaced: false,
            needs_probe: false,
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

        let all_before = backend.scheduler.db.list_jobs_for_queue(&q.id).unwrap();
        let selected_id = all_before
            .iter()
            .find(|j| j.source_rel_path.contains("01_selected.mp4"))
            .unwrap()
            .id
            .clone();

        let resp = backend
            .enqueue_jobs(&q.id, std::slice::from_ref(&selected_id), None, true)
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
    fn update_guard_does_not_pause_on_untrusted_installer() {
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
        assert!(paused_q.is_running);
        assert!(!paused_q.is_paused);
        assert_eq!(paused_q.waiting_reason, None);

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
        assert_eq!(
            identical_mae_pct, 0.0,
            "identical decoded frames must have zero delta"
        );
        assert!(
            identical_psnr_db >= 99.9,
            "identical decoded frames must have perfect PSNR"
        );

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
        assert!(
            last_mae_pct > 0.0,
            "last-frame seek must return fresh differing pixels"
        );
        grabber.release();
    }

    #[test]
    fn decoded_poster_cache_enforces_lru_entry_and_byte_caps() {
        let make_img = || {
            let rgba = RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
            Arc::new(RenderImage::new(vec![Frame::new(rgba)]))
        };

        // Entry cap: promote a via get() so b is evicted when d is inserted.
        let mut cache = DecodedPosterCache::new(3, 10_000);
        let a = PathBuf::from("/tmp/poster-a.jpg");
        let b = PathBuf::from("/tmp/poster-b.jpg");
        let c = PathBuf::from("/tmp/poster-c.jpg");
        let d = PathBuf::from("/tmp/poster-d.jpg");
        cache.insert(a.clone(), make_img(), 100);
        cache.insert(b.clone(), make_img(), 100);
        cache.insert(c.clone(), make_img(), 100);
        assert!(cache.get(&a).is_some());
        cache.insert(d.clone(), make_img(), 100);
        assert!(cache.contains(&a), "recently accessed entry should stay");
        assert!(!cache.contains(&b), "least recently used entry should evict");
        assert!(cache.contains(&c));
        assert!(cache.contains(&d));
        assert_eq!(cache.total_bytes, 300);

        // Byte cap: inserting a large item evicts older entries until total_bytes <= max_bytes.
        let mut byte_cache = DecodedPosterCache::new(10, 250);
        byte_cache.insert(a.clone(), make_img(), 100);
        byte_cache.insert(b.clone(), make_img(), 100);
        byte_cache.insert(c.clone(), make_img(), 100);
        assert!(!byte_cache.contains(&a), "oldest entry evicted to respect max_bytes");
        assert!(byte_cache.contains(&b));
        assert!(byte_cache.contains(&c));
        assert_eq!(byte_cache.total_bytes, 200);

        assert!(byte_cache.remove(&b));
        assert_eq!(byte_cache.total_bytes, 100);
        byte_cache.clear();
        assert_eq!(byte_cache.total_bytes, 0);
        assert!(!byte_cache.contains(&c));
    }

    #[test]
    fn predecode_cached_image_path_populates_render_image_and_evicts_cleanly() {
        let tmp = TestTempDir::new();
        let poster_path = tmp.path().join("sample_poster.jpg");
        let pixels = image::RgbImage::from_fn(32, 18, |x, y| {
            image::Rgb([(x * 7) as u8, (y * 11) as u8, 128])
        });
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85)
            .encode_image(&pixels)
            .expect("encode test jpeg");
        std::fs::write(&poster_path, &bytes).expect("write test poster");

        evict_decoded_image_path(&poster_path);
        assert!(!is_cached_image_decoded(&poster_path));
        assert!(predecode_cached_image_path(tmp.path(), &poster_path));
        assert!(is_cached_image_decoded(&poster_path));
        assert!(matches!(
            cached_image_source(tmp.path(), poster_path.clone()),
            ImageSource::Render(_)
        ));

        evict_decoded_image_path(&poster_path);
        assert!(!is_cached_image_decoded(&poster_path));
    }
}
