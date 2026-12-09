use crate::backend::Backend;
use gpui_kit::{ImageSource, RenderImage};
use image::{Frame, RgbaImage};
pub use media_shack_core::metadata_interop::{ConflictPolicy, MetadataSyncReport};
use media_shack_core::models::*;
use media_shack_core::preview::compute_frame_delta_jpeg;
use media_shack_core::updater::UpdateCheckResult;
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

/// Returns a GPUI `ImageSource` for a cached image path, transparently decrypting
/// `.msenc` files via an in-memory decoded `RenderImage` cache.
pub fn cached_image_source(app_data_dir: &Path, path: PathBuf) -> ImageSource {
    if !media_shack_core::cache_crypto::is_encrypted_path(&path) {
        return ImageSource::from(path);
    }
    static DECODED_ENC_IMAGES: OnceLock<Mutex<HashMap<PathBuf, Arc<RenderImage>>>> =
        OnceLock::new();
    let cache = DECODED_ENC_IMAGES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(existing) = guard.get(&path) {
            return ImageSource::Render(existing.clone());
        }
    }
    if let Ok(bytes) = media_shack_core::cache_crypto::read_cache_file_bytes(app_data_dir, &path) {
        if let Some(rendered) = decode_image_bytes_to_render_image(&bytes) {
            if let Ok(mut guard) = cache.lock() {
                if guard.len() >= 256 {
                    guard.clear();
                }
                guard.insert(path, rendered.clone());
            }
            return ImageSource::Render(rendered);
        }
    }
    ImageSource::from(path)
}

impl Backend {
    pub fn image_source_for_path(&self, path: PathBuf) -> ImageSource {
        cached_image_source(&self.app_data_dir, path)
    }

    // =========================================================================
    // GPUI-specific signature adapters (all 1-to-1 methods live on AppService via Deref)
    // =========================================================================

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

    pub fn check_rows_drive_status(
        rows: &[crate::db::JobRowSummary],
    ) -> media_shack_core::platform::TabDriveStatus {
        media_shack_core::AppService::check_rows_drive_status(rows)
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

    // =========================================================================
    // GPUI Live Comparison & Dual-Instance libmpv Playback
    // =========================================================================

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

    /// Reads the latest raw JPEG frames directly from `PreviewManager` without
    /// base64-encoding or decoding data URLs.
    fn build_frames_from_preview_manager(
        &self,
        include_delta: bool,
        delta_gain: f64,
        viz_mode: crate::mpv_player::DeltaVizMode,
    ) -> DecodedComparisonFrames {
        let pm = &self.scheduler.previews;
        pm.touch_live_read();
        let info = pm.live_info.lock().ok().and_then(|g| g.clone());
        let enc_opt = pm.latest_live_jpeg.lock().ok().and_then(|g| g.clone());
        let orig_opt = pm.latest_live_orig_jpeg.lock().ok().and_then(|g| g.clone());

        let (matched_ts_secs, enc_bgra) = match enc_opt {
            Some((_, ts, bytes)) if !bytes.is_empty() => {
                (Some(ts), decode_image_bytes_to_bgra(&bytes).map(Arc::new))
            }
            _ => (info.as_ref().map(|i| i.media_time_secs), None),
        };
        let orig_bgra = match orig_opt {
            Some((_, _, bytes)) if !bytes.is_empty() => {
                decode_image_bytes_to_bgra(&bytes).map(Arc::new)
            }
            _ => None,
        };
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
                (None, None, None)
            }
        } else {
            (None, None, None)
        };
        DecodedComparisonFrames {
            info,
            matched_ts_secs,
            orig_bgra,
            enc_bgra,
            orig_image,
            enc_image,
            delta_image,
            mae_pct,
            psnr_db,
        }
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
        let _ = self.scheduler.previews.seek_live_preview_for_session(
            ffmpeg_path,
            job_id.to_string(),
            Some(session_id),
            Some(request_id),
            ts_secs,
            false,
            delta_gain,
        )?;
        Ok(self.build_frames_from_preview_manager(include_delta, delta_gain, viz_mode))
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

        self.build_frames_from_preview_manager(include_delta, delta_gain, viz_mode)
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

    // =========================================================================
    // Metadata Interop & GPUI Update Target
    // =========================================================================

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

    pub fn check_for_updates(&self) -> Result<UpdateCheckResult, String> {
        self.service.check_for_updates(
            env!("CARGO_PKG_VERSION"),
            crate::updater::UpdateTargetProduct::Gpui,
        )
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
    use std::collections::HashMap;
    use std::sync::Mutex;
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
            is_replaced: false,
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
}
