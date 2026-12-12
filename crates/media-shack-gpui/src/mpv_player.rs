use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use media_shack_core::mpv_decoder::{MpvFrameDecoder, MpvPlaybackEngine};
use std::path::Path;
use std::sync::Arc;

pub use media_shack_core::mpv_decoder::candidate_libmpv_paths;

#[derive(Debug, Clone)]
pub struct MpvStatus {
    pub available: bool,
    pub library_path: Option<String>,
    pub install_hint: String,
}

#[derive(Debug, Clone)]
pub struct MpvFrameUpdate {
    pub frame: Option<Arc<RenderImage>>,
    pub time_pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub muted: bool,
    pub eof: bool,
    /// True only once libmpv has finished switching to the requested `load_file` path
    /// and configured its video output, preventing stale frames from a previous video.
    pub path_ready: bool,
}

fn libmpv_install_hint() -> String {
    if cfg!(target_os = "macos") {
        "Install with: brew install mpv".to_string()
    } else if cfg!(target_os = "windows") {
        "Place libmpv-2.dll next to media-shack-gpui.exe or set LIBMPV_PATH".to_string()
    } else {
        "Install libmpv (e.g. apt install libmpv2)".to_string()
    }
}

#[derive(Clone)]
pub struct MpvPlayer {
    engine: MpvPlaybackEngine,
}

impl MpvStatus {
    pub fn pending() -> Self {
        Self {
            available: false,
            library_path: None,
            install_hint: libmpv_install_hint(),
        }
    }
}

impl MpvPlayer {
    /// Loads `libmpv` at most once (via `media-shack-core`) and returns both the detected
    /// status and an initialized playback instance when available.
    pub fn init_with_status() -> (MpvStatus, Option<Self>) {
        let install_hint = libmpv_install_hint();
        match MpvPlaybackEngine::open() {
            Ok((engine, path)) => (
                MpvStatus {
                    available: true,
                    library_path: Some(path),
                    install_hint,
                },
                Some(Self { engine }),
            ),
            Err((found_path, err)) => (
                MpvStatus {
                    available: false,
                    library_path: found_path,
                    install_hint: format!("libmpv failed to initialize ({err}). {install_hint}"),
                },
                None,
            ),
        }
    }

    pub fn load_file(&self, path: &str, autoplay: bool) {
        self.engine.load_file(path, autoplay);
    }

    pub fn is_loaded_path(&self, path: &str) -> bool {
        self.engine.is_loaded_path(path)
    }

    pub fn set_paused(&self, paused: bool) {
        self.engine.set_paused(paused);
    }

    pub fn set_muted(&self, muted: bool) {
        self.engine.set_muted(muted);
    }

    pub fn seek_absolute(&self, secs: f64) {
        self.engine.seek_absolute(secs);
    }

    pub fn seek_relative(&self, delta_secs: f64) {
        self.engine.seek_relative(delta_secs);
    }

    pub fn stop(&self) {
        self.engine.stop();
    }

    pub fn stop_and_release(&self, timeout: std::time::Duration) {
        self.engine.stop_and_release(timeout);
    }

    pub fn poll_frame(
        &self,
        width: u32,
        height: u32,
        force_render: bool,
    ) -> Option<MpvFrameUpdate> {
        let upd = self.engine.poll_frame_bgra(width, height, force_render)?;
        Some(MpvFrameUpdate {
            frame: upd.frame_bgra.map(render_image_from_bgra),
            time_pos: upd.time_pos,
            duration: upd.duration,
            paused: upd.paused,
            muted: upd.muted,
            eof: upd.eof,
            path_ready: upd.path_ready,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeltaVizMode {
    #[default]
    Rgb,
    Heatmap,
}

#[derive(Debug, Clone)]
pub struct PairPlaybackPoll {
    pub orig_bgra: Option<RgbaImage>,
    pub enc_bgra: Option<RgbaImage>,
    pub time_pos: f64,
    pub duration: f64,
    pub eof: bool,
    pub ready: bool,
}

/// Lazy, dual-instance in-process `libmpv` frame grabber used by GPUI live/comparison previews.
/// Both `libmpv` instances remain closed (`None`) until a comparison view opens, stay open
/// for fast seeking and synchronized playback while open, and are destroyed immediately on `release()`.
pub struct MpvFrameGrabber {
    orig_core: MpvFrameDecoder,
    enc_core: MpvFrameDecoder,
}

impl Default for MpvFrameGrabber {
    fn default() -> Self {
        Self::new()
    }
}

impl MpvFrameGrabber {
    pub fn new() -> Self {
        Self {
            orig_core: MpvFrameDecoder::new(),
            enc_core: MpvFrameDecoder::new(),
        }
    }

    pub fn ensure_ready(&self) -> Result<(), String> {
        self.orig_core.available()
    }

    /// Decode Original and Encoded frames in parallel using two dedicated `libmpv` instances,
    /// keeping both loaded for fast subsequent seeks and synchronized playback until `release()`.
    pub fn decode_pair_keep_open(
        &self,
        orig_path: &Path,
        enc_path: &Path,
        orig_ts: f64,
        enc_ts: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64, RgbaImage, f64), String> {
        std::thread::scope(|s| {
            let orig_handle = s.spawn(|| {
                self.orig_core
                    .decode_frame_bgra_keep_open(orig_path, orig_ts, max_width)
            });
            let enc_res = self
                .enc_core
                .decode_frame_bgra_keep_open(enc_path, enc_ts, max_width);
            let orig_res = orig_handle
                .join()
                .map_err(|_| "Original decoder thread panicked".to_string())?;
            let (orig_bgra, orig_matched) = orig_res?;
            let (enc_bgra, enc_matched) = enc_res?;
            Ok((orig_bgra, orig_matched, enc_bgra, enc_matched))
        })
    }

    /// One-shot BGRA decode of an actively-growing MKV staging file on the Encoded decoder.
    pub fn decode_live_enc_oneshot(
        &self,
        enc_path: &Path,
        seek_secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        self.enc_core
            .decode_frame_bgra_oneshot(enc_path, seek_secs, max_width)
    }

    /// Keep-open BGRA decode of the Original source file on the Original decoder.
    pub fn decode_orig_keep_open(
        &self,
        orig_path: &Path,
        seek_secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        self.orig_core
            .decode_frame_bgra_keep_open(orig_path, seek_secs, max_width)
    }

    pub fn set_pair_playing(&self, playing: bool) {
        let paused = !playing;
        self.orig_core.set_paused(paused);
        self.enc_core.set_paused(paused);
    }

    pub fn poll_pair_playback(
        &self,
        max_width: u32,
        force_render: bool,
    ) -> Result<PairPlaybackPoll, String> {
        let enc_poll = self
            .enc_core
            .poll_playback_frame_bgra(max_width, force_render)?;
        if !enc_poll.ready {
            return Ok(PairPlaybackPoll {
                orig_bgra: None,
                enc_bgra: None,
                time_pos: enc_poll.time_pos,
                duration: enc_poll.duration,
                eof: enc_poll.eof,
                ready: false,
            });
        }
        let mut orig_poll = self
            .orig_core
            .poll_playback_frame_bgra(max_width, force_render || enc_poll.frame_bgra.is_some())?;
        if orig_poll.ready && (orig_poll.time_pos - enc_poll.time_pos).abs() > 0.12 {
            self.orig_core.seek_exact(enc_poll.time_pos);
            if let Ok(resynced) = self.orig_core.poll_playback_frame_bgra(max_width, true) {
                orig_poll = resynced;
            }
        }
        Ok(PairPlaybackPoll {
            orig_bgra: orig_poll.frame_bgra,
            enc_bgra: enc_poll.frame_bgra,
            time_pos: enc_poll.time_pos,
            duration: enc_poll.duration.max(orig_poll.duration),
            eof: enc_poll.eof || orig_poll.eof,
            ready: true,
        })
    }

    pub fn release(&self) {
        self.orig_core.release();
        self.enc_core.release();
    }
}

pub fn render_image_from_bgra(img: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![Frame::new(img)]))
}

/// Maps a normalized error intensity `t` in `[0.0, 1.0]` to a perceptual dark-to-hot
/// heatmap pixel in BGRA byte order `[B, G, R, 255]` so subtle compression differences
/// remain clearly legible without auto-normalizing across frames.
fn heatmap_bgra(t: f64) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    if t <= 1e-6 {
        return [20, 13, 10, 255]; // #0A0D14 in BGRA
    }
    // Control stops in RGB: dark navy -> blue -> cyan -> yellow -> red -> white
    const STOPS: [(f64, [f64; 3]); 6] = [
        (0.00, [10.0, 13.0, 20.0]),
        (0.20, [29.0, 78.0, 216.0]),
        (0.45, [6.0, 182.0, 212.0]),
        (0.70, [250.0, 204.0, 21.0]),
        (0.90, [239.0, 68.0, 68.0]),
        (1.00, [255.0, 255.0, 255.0]),
    ];
    for w in STOPS.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let f = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
            let r = (c0[0] + (c1[0] - c0[0]) * f).round().clamp(0.0, 255.0) as u8;
            let g = (c0[1] + (c1[1] - c0[1]) * f).round().clamp(0.0, 255.0) as u8;
            let b = (c0[2] + (c1[2] - c0[2]) * f).round().clamp(0.0, 255.0) as u8;
            return [b, g, r, 255];
        }
    }
    [255, 255, 255, 255]
}

/// Compute amplified pixel-difference visualization + MAE% + PSNR dB directly from
/// two in-memory BGRA frames (zero JPEG encode/decode round-trip, fixed gain without auto-normalize).
pub fn compute_frame_delta_bgra(
    orig_bgra: &RgbaImage,
    enc_bgra: &RgbaImage,
    gain: f64,
    mode: DeltaVizMode,
) -> (Arc<RenderImage>, f64, f64) {
    use image::{imageops::FilterType, Rgba};
    let (w, h) = enc_bgra.dimensions();
    let resized_orig;
    let orig_ref = if orig_bgra.dimensions() != (w, h) {
        resized_orig = image::imageops::resize(orig_bgra, w, h, FilterType::Triangle);
        &resized_orig
    } else {
        orig_bgra
    };

    let gain_clamped = gain.clamp(1.0, 64.0);
    let mut delta_img = RgbaImage::new(w, h);
    let mut abs_sum: u64 = 0;
    let mut sq_sum: u64 = 0;
    let total_channels = (w as u64) * (h as u64) * 3;

    for (x, y, ep) in enc_bgra.enumerate_pixels() {
        let op = orig_ref.get_pixel(x, y);
        // Pixels are BGRA: index 0 = B, 1 = G, 2 = R
        let db = (op[0] as i32 - ep[0] as i32).unsigned_abs();
        let dg = (op[1] as i32 - ep[1] as i32).unsigned_abs();
        let dr = (op[2] as i32 - ep[2] as i32).unsigned_abs();
        abs_sum += (db + dg + dr) as u64;
        sq_sum += (db * db + dg * dg + dr * dr) as u64;

        let out_px = match mode {
            DeltaVizMode::Rgb => {
                let s0 = ((db as f64) * gain_clamped).min(255.0) as u8;
                let s1 = ((dg as f64) * gain_clamped).min(255.0) as u8;
                let s2 = ((dr as f64) * gain_clamped).min(255.0) as u8;
                [s0, s1, s2, 255]
            }
            DeltaVizMode::Heatmap => {
                // Perceptual luma-weighted error scaled by the user's fixed gain
                let luma_diff = 0.114 * (db as f64) + 0.587 * (dg as f64) + 0.299 * (dr as f64);
                let max_ch = db.max(dg).max(dr) as f64;
                let err = luma_diff.max(max_ch * 0.65);
                let t = (err * gain_clamped / 255.0).clamp(0.0, 1.0);
                heatmap_bgra(t)
            }
        };
        delta_img.put_pixel(x, y, Rgba(out_px));
    }

    let mae_pct = if total_channels > 0 {
        (abs_sum as f64 / total_channels as f64) / 255.0 * 100.0
    } else {
        0.0
    };
    let mse = if total_channels > 0 {
        sq_sum as f64 / total_channels as f64
    } else {
        0.0
    };
    let psnr_db = if mse > 1e-9 {
        20.0 * (255.0f64 / mse.sqrt()).log10()
    } else {
        99.9
    };

    (render_image_from_bgra(delta_img), mae_pct, psnr_db)
}

/// Composites a side-by-side Split Wipe BGRA frame: Original on the left of `split_ratio`,
/// Encoded on the right, separated by a crisp 2px vertical divider line.
pub fn composite_wipe_bgra(
    orig_bgra: &RgbaImage,
    enc_bgra: &RgbaImage,
    split_ratio: f64,
) -> Arc<RenderImage> {
    use image::{imageops::FilterType, Rgba};
    let (w, h) = enc_bgra.dimensions();
    let resized_orig;
    let orig_ref = if orig_bgra.dimensions() != (w, h) {
        resized_orig = image::imageops::resize(orig_bgra, w, h, FilterType::Triangle);
        &resized_orig
    } else {
        orig_bgra
    };
    let split_x = ((w as f64) * split_ratio.clamp(0.02, 0.98)).round() as u32;
    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let px = if x == split_x || x + 1 == split_x {
                Rgba([255, 255, 255, 255])
            } else if x < split_x {
                *orig_ref.get_pixel(x, y)
            } else {
                *enc_bgra.get_pixel(x, y)
            };
            out.put_pixel(x, y, px);
        }
    }
    render_image_from_bgra(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn compute_frame_delta_bgra_reports_exact_metrics_for_identical_and_different_frames() {
        let a = RgbaImage::from_pixel(4, 4, Rgba([20, 40, 60, 255]));
        let (_img_same, mae_same, psnr_same) =
            compute_frame_delta_bgra(&a, &a, 4.0, DeltaVizMode::Rgb);
        assert_eq!(mae_same, 0.0);
        assert_eq!(psnr_same, 99.9);

        let b = RgbaImage::from_pixel(4, 4, Rgba([30, 50, 70, 255]));
        let (_img_diff, mae_diff, psnr_diff) =
            compute_frame_delta_bgra(&a, &b, 4.0, DeltaVizMode::Rgb);
        assert!((mae_diff - (10.0 / 255.0 * 100.0)).abs() < 1e-6);
        assert!((psnr_diff - (20.0 * (255.0_f64 / 10.0).log10())).abs() < 1e-4);

        // Heatmap mode preserves identical MAE/PSNR metrics while coloring non-zero differences
        let (_hm_img, mae_hm, psnr_hm) =
            compute_frame_delta_bgra(&a, &b, 8.0, DeltaVizMode::Heatmap);
        assert!((mae_hm - mae_diff).abs() < 1e-6);
        assert!((psnr_hm - psnr_diff).abs() < 1e-4);
    }

    #[test]
    fn composite_wipe_bgra_splits_left_and_right_frames() {
        let left = RgbaImage::from_pixel(10, 4, Rgba([10, 20, 30, 255]));
        let right = RgbaImage::from_pixel(10, 4, Rgba([200, 150, 100, 255]));
        let wipe = composite_wipe_bgra(&left, &right, 0.5);
        assert_eq!(wipe.size(0).width.0, 10);
        assert_eq!(wipe.size(0).height.0, 4);
    }
}
