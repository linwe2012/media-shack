//! Transcode Playground: preset shootouts & 1D / 2D (A × B) parameter sweeps
//! on a short sample clip for synchronized gallery playback, live delta inspection,
//! and 2-video comparison.

use crate::analysis::apply_no_window;
use crate::models::{
    compute_downsample_dimensions, ContainerFormat, DenoiseFilter, EncodeRecipe, PresetFamily,
    ProbeResult, VideoCodec,
};
use crate::planner::{build_video_filter_chain, probe_file, stream_is_hdr, stream_is_interlaced};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const MAX_PLAYGROUND_VARIANTS: usize = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaygroundRunMode {
    #[default]
    Presets,
    Matrix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaygroundAxisKind {
    Codec,
    Crf,
    Effort,
    TenBit,
    FilmGrain,
    HevcDenoise,
    DenoiseFilter,
    MaxHeight,
    Container,
}

impl PlaygroundAxisKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Codec => "Codec",
            Self::Crf => "CRF",
            Self::Effort => "Effort / Preset",
            Self::TenBit => "Bit Depth",
            Self::FilmGrain => "AV1 Film Grain",
            Self::HevcDenoise => "HEVC Denoise",
            Self::DenoiseFilter => "Denoise Filter",
            Self::MaxHeight => "Max Height",
            Self::Container => "Container",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaygroundAxis {
    pub kind: PlaygroundAxisKind,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaygroundPresetItem {
    pub id: String,
    pub label: String,
    pub recipe: EncodeRecipe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaygroundRunRequest {
    pub source_path: String,
    #[serde(default)]
    pub start_secs: Option<f64>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub mode: PlaygroundRunMode,
    pub base_recipe: EncodeRecipe,
    #[serde(default)]
    pub presets: Vec<PlaygroundPresetItem>,
    #[serde(default)]
    pub axis_a: Option<PlaygroundAxis>,
    #[serde(default)]
    pub axis_b: Option<PlaygroundAxis>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaygroundVariantStatus {
    #[default]
    Queued,
    Encoding,
    Ready,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaygroundVariant {
    pub id: String,
    pub index: usize,
    pub label: String,
    pub axis_a_label: Option<String>,
    pub axis_b_label: Option<String>,
    pub recipe: EncodeRecipe,
    pub status: PlaygroundVariantStatus,
    pub output_path: Option<String>,
    pub output_rel_path: Option<String>,
    pub playback_rel_path: Option<String>,
    pub measured_bytes: Option<u64>,
    pub elapsed_secs: Option<f64>,
    pub projected_bytes: Option<u64>,
    pub projected_secs: Option<f64>,
    pub bitrate_kbps: Option<f64>,
    pub size_ratio_pct: Option<f64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaygroundSession {
    pub session_id: String,
    pub source_path: String,
    pub source_name: String,
    pub source_bytes: u64,
    pub source_duration_secs: Option<f64>,
    pub source_width: Option<u32>,
    pub source_height: Option<u32>,
    pub source_codec: Option<String>,
    pub start_secs: f64,
    pub duration_secs: f64,
    pub mode: PlaygroundRunMode,
    pub axis_a_kind: Option<PlaygroundAxisKind>,
    pub axis_b_kind: Option<PlaygroundAxisKind>,
    pub original_sample_path: Option<String>,
    pub original_sample_rel_path: Option<String>,
    pub original_sample_bytes: Option<u64>,
    pub running: bool,
    pub canceled: bool,
    pub completed_count: usize,
    pub total_count: usize,
    pub status_message: String,
    pub error: Option<String>,
    pub variants: Vec<PlaygroundVariant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaygroundSourceInfo {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub duration_secs: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codec: Option<String>,
}

/// Normalize an `EncodeRecipe` so codec-specific fields (CRF range, effort, grain/denoise)
/// remain valid after an axis value mutation.
pub fn normalize_recipe_for_codec(recipe: &mut EncodeRecipe) {
    if recipe.family == PresetFamily::Remux {
        return;
    }
    let (min_crf, max_crf) = recipe.codec.crf_range();
    recipe.crf = recipe.crf.clamp(min_crf, max_crf);

    let valid_efforts = recipe.codec.valid_efforts();
    if !valid_efforts
        .iter()
        .any(|e| e.eq_ignore_ascii_case(recipe.effort.trim()))
    {
        recipe.effort = match recipe.codec {
            VideoCodec::Hevc => "slow".to_string(),
            VideoCodec::Av1 => "5".to_string(),
        };
    }

    match recipe.codec {
        VideoCodec::Hevc => {
            recipe.film_grain = None;
        }
        VideoCodec::Av1 => {
            recipe.hevc_denoise = None;
            recipe.tune = None;
            recipe.aq_mode = None;
        }
    }
    recipe.is_custom = !recipe.matches_builtin_defaults();
}

/// Apply one axis value onto a cloned `EncodeRecipe` and return a concise human label for that value.
pub fn apply_axis_value(
    recipe: &mut EncodeRecipe,
    kind: PlaygroundAxisKind,
    raw_value: &str,
) -> Result<String, String> {
    let val = raw_value.trim();
    if val.is_empty() {
        return Err(format!("Empty value for axis {}", kind.display_name()));
    }
    recipe.family = PresetFamily::Archive;
    let label = match kind {
        PlaygroundAxisKind::Codec => match val.to_ascii_lowercase().as_str() {
            "hevc" | "h265" | "x265" | "libx265" => {
                let prev = recipe.codec;
                recipe.codec = VideoCodec::Hevc;
                if prev != VideoCodec::Hevc {
                    recipe.crf = 20;
                    recipe.effort = "slow".to_string();
                }
                "HEVC".to_string()
            }
            "av1" | "svtav1" | "libsvtav1" => {
                let prev = recipe.codec;
                recipe.codec = VideoCodec::Av1;
                if prev != VideoCodec::Av1 {
                    recipe.crf = 27;
                    recipe.effort = "5".to_string();
                }
                "AV1".to_string()
            }
            _ => return Err(format!("Unsupported codec value: {val}")),
        },
        PlaygroundAxisKind::Crf => {
            let parsed: u32 = val
                .parse()
                .map_err(|_| format!("Invalid CRF value: {val}"))?;
            let (min_crf, max_crf) = recipe.codec.crf_range();
            let clamped = parsed.clamp(min_crf, max_crf);
            recipe.crf = clamped;
            format!("CRF {clamped}")
        }
        PlaygroundAxisKind::Effort => {
            let lower = val.to_ascii_lowercase();
            let valid = recipe.codec.valid_efforts();
            if let Some(matched) = valid.iter().find(|e| **e == lower) {
                recipe.effort = (*matched).to_string();
                format!("Effort {matched}")
            } else {
                // Allow numeric AV1 effort or named HEVC preset even if codec is set later.
                recipe.effort = lower.clone();
                format!("Effort {lower}")
            }
        }
        PlaygroundAxisKind::TenBit => match val.to_ascii_lowercase().as_str() {
            "10" | "10-bit" | "10bit" | "true" | "on" | "yes" => {
                recipe.ten_bit = true;
                "10-bit".to_string()
            }
            "8" | "8-bit" | "8bit" | "false" | "off" | "no" => {
                recipe.ten_bit = false;
                "8-bit".to_string()
            }
            _ => return Err(format!("Invalid bit depth value: {val}")),
        },
        PlaygroundAxisKind::FilmGrain => {
            let parsed: u8 = if val.eq_ignore_ascii_case("off") {
                0
            } else {
                val.parse()
                    .map_err(|_| format!("Invalid film grain value: {val}"))?
            };
            let clamped = parsed.min(50);
            recipe.film_grain = if clamped == 0 { None } else { Some(clamped) };
            if clamped == 0 {
                "Grain Off".to_string()
            } else {
                format!("Grain {clamped}")
            }
        }
        PlaygroundAxisKind::HevcDenoise => {
            let parsed: u16 = if val.eq_ignore_ascii_case("off") {
                0
            } else {
                val.parse()
                    .map_err(|_| format!("Invalid HEVC denoise value: {val}"))?
            };
            let clamped = parsed.min(2000);
            recipe.hevc_denoise = if clamped == 0 { None } else { Some(clamped) };
            if clamped == 0 {
                "NR Off".to_string()
            } else {
                format!("NR {clamped}")
            }
        }
        PlaygroundAxisKind::DenoiseFilter => match val.to_ascii_lowercase().as_str() {
            "off" | "none" => {
                recipe.denoise_filter = DenoiseFilter::Off;
                "Denoise Off".to_string()
            }
            "temporal" | "atadenoise" => {
                recipe.denoise_filter = DenoiseFilter::Temporal;
                "Temporal".to_string()
            }
            "chroma_speckles" | "chroma" | "speckles" => {
                recipe.denoise_filter = DenoiseFilter::ChromaSpeckles;
                "Chroma".to_string()
            }
            "general" | "hqdn3d" => {
                recipe.denoise_filter = DenoiseFilter::General;
                "General".to_string()
            }
            _ => return Err(format!("Invalid denoise filter value: {val}")),
        },
        PlaygroundAxisKind::MaxHeight => {
            let lower = val.to_ascii_lowercase();
            let clean = lower.trim_end_matches('p');
            if clean == "off" || clean == "orig" || clean == "original" || clean == "0" {
                recipe.max_height = None;
                "Orig Res".to_string()
            } else {
                let h: u32 = clean
                    .parse()
                    .map_err(|_| format!("Invalid max height value: {val}"))?;
                let clamped = h.clamp(240, 4320);
                recipe.max_height = Some(clamped);
                format!("{clamped}p")
            }
        }
        PlaygroundAxisKind::Container => match val.to_ascii_lowercase().as_str() {
            "mkv" | "matroska" => {
                recipe.container = ContainerFormat::Mkv;
                "MKV".to_string()
            }
            "mp4" => {
                recipe.container = ContainerFormat::Mp4;
                "MP4".to_string()
            }
            _ => return Err(format!("Invalid container value: {val}")),
        },
    };
    normalize_recipe_for_codec(recipe);
    Ok(label)
}

/// Expand a `PlaygroundRunRequest` into concrete `PlaygroundVariant` items,
/// supporting Presets shootouts, 1D sweeps, and 2D A × B Cartesian matrices.
/// Deduplicates identical combinations and caps at `MAX_PLAYGROUND_VARIANTS` (16).
pub fn expand_playground_variants(
    req: &PlaygroundRunRequest,
) -> Result<Vec<PlaygroundVariant>, String> {
    let mut out = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();

    match req.mode {
        PlaygroundRunMode::Presets => {
            if req.presets.is_empty() {
                return Err("Select at least one preset to run in Playground.".to_string());
            }
            for item in &req.presets {
                if out.len() >= MAX_PLAYGROUND_VARIANTS {
                    break;
                }
                let mut recipe = item.recipe.clone();
                normalize_recipe_for_codec(&mut recipe);
                let label = if item.label.trim().is_empty() {
                    format!(
                        "{} CRF {}",
                        recipe.codec.short_tag().to_uppercase(),
                        recipe.crf
                    )
                } else {
                    item.label.trim().to_string()
                };
                let dedupe_key = format!(
                    "{}|{}",
                    label.to_ascii_lowercase(),
                    serde_json::to_string(&recipe).unwrap_or_default()
                );
                if !seen_keys.insert(dedupe_key) {
                    continue;
                }
                let idx = out.len();
                out.push(PlaygroundVariant {
                    id: format!("v-{idx}"),
                    index: idx,
                    label: label.clone(),
                    axis_a_label: Some(label),
                    axis_b_label: None,
                    recipe,
                    status: PlaygroundVariantStatus::Queued,
                    output_path: None,
                    output_rel_path: None,
                    playback_rel_path: None,
                    measured_bytes: None,
                    elapsed_secs: None,
                    projected_bytes: None,
                    projected_secs: None,
                    bitrate_kbps: None,
                    size_ratio_pct: None,
                    error: None,
                });
            }
        }
        PlaygroundRunMode::Matrix => {
            let axis_a = req
                .axis_a
                .as_ref()
                .filter(|a| !a.values.is_empty())
                .ok_or_else(|| "Choose at least one value for Axis A.".to_string())?;
            let axis_b = req
                .axis_b
                .as_ref()
                .filter(|b| !b.values.is_empty() && b.kind != axis_a.kind);

            let a_vals: Vec<String> = axis_a
                .values
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if a_vals.is_empty() {
                return Err("Axis A needs at least one non-empty value.".to_string());
            }

            if let Some(b_axis) = axis_b {
                let b_vals: Vec<String> = b_axis
                    .values
                    .iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                for av in &a_vals {
                    for bv in &b_vals {
                        if out.len() >= MAX_PLAYGROUND_VARIANTS {
                            break;
                        }
                        let mut recipe = req.base_recipe.clone();
                        // Apply Codec first if either axis is Codec so CRF/Effort rules match the target codec.
                        let (a_lbl, b_lbl) = if b_axis.kind == PlaygroundAxisKind::Codec {
                            let bl = apply_axis_value(&mut recipe, b_axis.kind, bv)?;
                            let al = apply_axis_value(&mut recipe, axis_a.kind, av)?;
                            (al, bl)
                        } else {
                            let al = apply_axis_value(&mut recipe, axis_a.kind, av)?;
                            let bl = apply_axis_value(&mut recipe, b_axis.kind, bv)?;
                            (al, bl)
                        };
                        let label = format!("{a_lbl} × {b_lbl}");
                        let dedupe_key = format!(
                            "{}|{}",
                            label.to_ascii_lowercase(),
                            serde_json::to_string(&recipe).unwrap_or_default()
                        );
                        if !seen_keys.insert(dedupe_key) {
                            continue;
                        }
                        let idx = out.len();
                        out.push(PlaygroundVariant {
                            id: format!("v-{idx}"),
                            index: idx,
                            label,
                            axis_a_label: Some(a_lbl),
                            axis_b_label: Some(b_lbl),
                            recipe,
                            status: PlaygroundVariantStatus::Queued,
                            output_path: None,
                            output_rel_path: None,
                            playback_rel_path: None,
                            measured_bytes: None,
                            elapsed_secs: None,
                            projected_bytes: None,
                            projected_secs: None,
                            bitrate_kbps: None,
                            size_ratio_pct: None,
                            error: None,
                        });
                    }
                    if out.len() >= MAX_PLAYGROUND_VARIANTS {
                        break;
                    }
                }
            } else {
                for av in &a_vals {
                    if out.len() >= MAX_PLAYGROUND_VARIANTS {
                        break;
                    }
                    let mut recipe = req.base_recipe.clone();
                    let a_lbl = apply_axis_value(&mut recipe, axis_a.kind, av)?;
                    let dedupe_key = format!(
                        "{}|{}",
                        a_lbl.to_ascii_lowercase(),
                        serde_json::to_string(&recipe).unwrap_or_default()
                    );
                    if !seen_keys.insert(dedupe_key) {
                        continue;
                    }
                    let idx = out.len();
                    out.push(PlaygroundVariant {
                        id: format!("v-{idx}"),
                        index: idx,
                        label: a_lbl.clone(),
                        axis_a_label: Some(a_lbl),
                        axis_b_label: None,
                        recipe,
                        status: PlaygroundVariantStatus::Queued,
                        output_path: None,
                        output_rel_path: None,
                        playback_rel_path: None,
                        measured_bytes: None,
                        elapsed_secs: None,
                        projected_bytes: None,
                        projected_secs: None,
                        bitrate_kbps: None,
                        size_ratio_pct: None,
                        error: None,
                    });
                }
            }
        }
    }

    if out.is_empty() {
        return Err("No valid Playground combinations were produced.".to_string());
    }
    Ok(out)
}

#[derive(Clone)]
pub struct PlaygroundManager {
    pub preview_dir: PathBuf,
    pub session: Arc<Mutex<Option<PlaygroundSession>>>,
    cancel_flag: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    run_seq: Arc<AtomicU64>,
}

impl PlaygroundManager {
    pub fn new(preview_dir: PathBuf) -> Self {
        Self {
            preview_dir,
            session: Arc::new(Mutex::new(None)),
            cancel_flag: Arc::new(Mutex::new(None)),
            run_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn playground_root(&self) -> PathBuf {
        self.preview_dir.join("playground")
    }

    pub fn get_session(&self) -> Option<PlaygroundSession> {
        self.session.lock().ok().and_then(|s| s.clone())
    }

    pub fn cancel_run(&self) -> bool {
        let mut had_active = false;
        if let Ok(mut guard) = self.cancel_flag.lock() {
            if let Some(flag) = guard.take() {
                flag.store(true, Ordering::SeqCst);
                had_active = true;
            }
        }
        if let Ok(mut st) = self.session.lock() {
            if let Some(ref mut sess) = *st {
                if sess.running {
                    sess.canceled = true;
                    sess.status_message = "Stopping Playground run…".to_string();
                    had_active = true;
                }
            }
        }
        had_active
    }

    pub fn clear_cache(&self) -> Result<u64, String> {
        self.cancel_run();
        self.run_seq.fetch_add(1, Ordering::SeqCst);
        let root = self.playground_root();
        let mut freed = 0u64;
        if root.exists() {
            freed = dir_size_bytes(&root);
            let _ = std::fs::remove_dir_all(&root);
        }
        if let Ok(mut st) = self.session.lock() {
            *st = None;
        }
        Ok(freed)
    }

    pub fn probe_source(
        ffprobe_opt: Option<&Path>,
        source_path: &str,
    ) -> Result<PlaygroundSourceInfo, String> {
        let p = Path::new(source_path);
        if source_path.trim().is_empty() || source_path.starts_with("mock://") {
            return Err("Pick a real local video file for Transcode Playground.".to_string());
        }
        if !p.is_file() {
            return Err(format!("Source file not found: {source_path}"));
        }
        let meta = std::fs::metadata(p).map_err(|e| format!("Cannot read file metadata: {e}"))?;
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| source_path.to_string());
        let probe = ffprobe_opt.and_then(|fp| probe_file(fp, p).ok());
        let vstream = probe.as_ref().and_then(|pr| {
            pr.streams
                .iter()
                .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
        });
        Ok(PlaygroundSourceInfo {
            path: source_path.to_string(),
            name,
            size_bytes: meta.len(),
            duration_secs: probe.as_ref().and_then(|pr| pr.format.duration_secs),
            width: vstream.and_then(|s| s.width),
            height: vstream.and_then(|s| s.height),
            codec: vstream.map(|s| s.codec_name.clone()),
        })
    }

    pub fn start_run<F>(
        &self,
        ffmpeg_path: PathBuf,
        ffprobe_opt: Option<PathBuf>,
        req: PlaygroundRunRequest,
        on_update: F,
    ) -> Result<PlaygroundSession, String>
    where
        F: Fn(&PlaygroundSession) + Send + Sync + 'static,
    {
        let src_path = PathBuf::from(&req.source_path);
        if req.source_path.trim().is_empty() || req.source_path.starts_with("mock://") {
            return Err("Pick a real local video file for Transcode Playground.".to_string());
        }
        if !src_path.is_file() {
            return Err(format!("Source file not found: {}", req.source_path));
        }

        let variants = expand_playground_variants(&req)?;
        let probe_res = ffprobe_opt
            .as_deref()
            .and_then(|fp| probe_file(fp, &src_path).ok());
        let source_bytes = std::fs::metadata(&src_path).map(|m| m.len()).unwrap_or(0);
        let source_name = src_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| req.source_path.clone());
        let total_dur = probe_res
            .as_ref()
            .and_then(|p| p.format.duration_secs)
            .filter(|d| *d > 0.0);
        let requested_dur = req.duration_secs.unwrap_or(10.0).clamp(3.0, 30.0);
        let (start_secs, sample_dur) = match total_dur {
            Some(d) => {
                let dur = d.min(requested_dur);
                let default_start = if d > dur {
                    (d * 0.25).min((d - dur).max(0.0))
                } else {
                    0.0
                };
                let st = req
                    .start_secs
                    .unwrap_or(default_start)
                    .clamp(0.0, (d - dur).max(0.0));
                (st, dur)
            }
            None => (req.start_secs.unwrap_or(0.0).max(0.0), requested_dur),
        };
        let vstream = probe_res.as_ref().and_then(|pr| {
            pr.streams
                .iter()
                .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
        });

        // Cancel any previous Playground run before starting a new one.
        self.cancel_run();
        let my_seq = self.run_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let stop_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.cancel_flag.lock() {
            *guard = Some(stop_flag.clone());
        }

        let session_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let total_count = variants.len();
        let initial_session = PlaygroundSession {
            session_id: session_id.clone(),
            source_path: req.source_path.clone(),
            source_name,
            source_bytes,
            source_duration_secs: total_dur,
            source_width: vstream.and_then(|s| s.width),
            source_height: vstream.and_then(|s| s.height),
            source_codec: vstream.map(|s| s.codec_name.clone()),
            start_secs,
            duration_secs: sample_dur,
            mode: req.mode,
            axis_a_kind: req.axis_a.as_ref().map(|a| a.kind),
            axis_b_kind: req.axis_b.as_ref().map(|b| b.kind),
            original_sample_path: None,
            original_sample_rel_path: None,
            original_sample_bytes: None,
            running: true,
            canceled: false,
            completed_count: 0,
            total_count,
            status_message: format!("Extracting {:.1}s reference clip…", sample_dur),
            error: None,
            variants,
        };

        if let Ok(mut st) = self.session.lock() {
            *st = Some(initial_session.clone());
        }
        on_update(&initial_session);

        let mgr = self.clone();
        let on_update = Arc::new(on_update);
        std::thread::spawn(move || {
            mgr.execute_run_worker(
                my_seq,
                session_id,
                ffmpeg_path,
                src_path,
                probe_res,
                start_secs,
                sample_dur,
                total_dur,
                stop_flag,
                on_update,
            );
        });

        Ok(initial_session)
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_run_worker(
        &self,
        my_seq: u64,
        session_id: String,
        ffmpeg_path: PathBuf,
        src_path: PathBuf,
        probe_res: Option<ProbeResult>,
        start_secs: f64,
        sample_dur: f64,
        total_dur: Option<f64>,
        stop_flag: Arc<AtomicBool>,
        on_update: Arc<dyn Fn(&PlaygroundSession) + Send + Sync>,
    ) {
        let session_dir = self.playground_root().join(&session_id);
        let _ = std::fs::create_dir_all(&session_dir);
        prune_old_playground_sessions(&self.playground_root(), &session_id, 3);

        let video_map_spec = probe_res
            .as_ref()
            .and_then(|p| {
                p.streams
                    .iter()
                    .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
                    .map(|s| format!("0:{}", s.index))
            })
            .unwrap_or_else(|| "0:v:0".to_string());

        let orig_clip = session_dir.join("original_sample.mp4");
        let orig_rel = format!("playground/{session_id}/original_sample.mp4");
        let ref_args = vec![
            "-hide_banner".to_string(),
            "-y".to_string(),
            "-protocol_whitelist".to_string(),
            "file,pipe".to_string(),
            "-ss".to_string(),
            format!("{start_secs:.3}"),
            "-i".to_string(),
            src_path.to_string_lossy().to_string(),
            "-t".to_string(),
            format!("{sample_dur:.3}"),
            "-map".to_string(),
            video_map_spec.clone(),
            "-map".to_string(),
            "0:a?".to_string(),
            "-c:v".to_string(),
            "libx264".to_string(),
            "-preset".to_string(),
            "veryfast".to_string(),
            "-crf".to_string(),
            "16".to_string(),
            "-pix_fmt".to_string(),
            "yuv420p".to_string(),
            "-c:a".to_string(),
            "aac".to_string(),
            "-movflags".to_string(),
            "+faststart".to_string(),
            orig_clip.to_string_lossy().to_string(),
        ];

        match run_cancellable_ffmpeg(&ffmpeg_path, &ref_args, &stop_flag) {
            Ok(()) => {
                let orig_bytes = std::fs::metadata(&orig_clip).map(|m| m.len()).ok();
                self.update_session_if_current(my_seq, &on_update, |sess| {
                    sess.original_sample_path = Some(orig_clip.to_string_lossy().to_string());
                    sess.original_sample_rel_path = Some(orig_rel.clone());
                    sess.original_sample_bytes = orig_bytes;
                    sess.status_message = format!(
                        "Encoding {} Playground variant{}…",
                        sess.total_count,
                        if sess.total_count == 1 { "" } else { "s" }
                    );
                });
            }
            Err(err) => {
                let was_canceled = stop_flag.load(Ordering::SeqCst);
                self.update_session_if_current(my_seq, &on_update, |sess| {
                    sess.running = false;
                    sess.canceled = was_canceled;
                    sess.error = if was_canceled { None } else { Some(err.clone()) };
                    sess.status_message = if was_canceled {
                        "Playground run stopped.".to_string()
                    } else {
                        "Failed extracting reference sample.".to_string()
                    };
                    for v in &mut sess.variants {
                        if v.status == PlaygroundVariantStatus::Queued {
                            v.status = if was_canceled {
                                PlaygroundVariantStatus::Canceled
                            } else {
                                PlaygroundVariantStatus::Failed
                            };
                        }
                    }
                });
                return;
            }
        }

        let variant_count = self
            .session
            .lock()
            .ok()
            .and_then(|s| s.as_ref().map(|sess| sess.variants.len()))
            .unwrap_or(0);

        for idx in 0..variant_count {
            if stop_flag.load(Ordering::SeqCst) || self.run_seq.load(Ordering::SeqCst) != my_seq {
                self.update_session_if_current(my_seq, &on_update, |sess| {
                    sess.running = false;
                    sess.canceled = true;
                    sess.status_message = format!(
                        "Stopped ({}/{} completed).",
                        sess.completed_count, sess.total_count
                    );
                    for v in sess.variants.iter_mut().skip(idx) {
                        if matches!(
                            v.status,
                            PlaygroundVariantStatus::Queued | PlaygroundVariantStatus::Encoding
                        ) {
                            v.status = PlaygroundVariantStatus::Canceled;
                        }
                    }
                });
                return;
            }

            let recipe_opt = self
                .session
                .lock()
                .ok()
                .and_then(|s| s.as_ref().and_then(|sess| sess.variants.get(idx).cloned()));
            let Some(variant_snapshot) = recipe_opt else {
                break;
            };

            self.update_session_if_current(my_seq, &on_update, |sess| {
                if let Some(v) = sess.variants.get_mut(idx) {
                    v.status = PlaygroundVariantStatus::Encoding;
                }
                sess.status_message = format!(
                    "Encoding {}/{}: {}…",
                    idx + 1,
                    sess.total_count,
                    variant_snapshot.label
                );
            });

            let ext = variant_snapshot.recipe.container.ext();
            let out_clip = session_dir.join(format!("variant_{idx}.{ext}"));
            let out_rel = format!("playground/{session_id}/variant_{idx}.{ext}");
            let enc_args = build_playground_encode_args(
                &src_path,
                probe_res.as_ref(),
                &video_map_spec,
                &variant_snapshot.recipe,
                start_secs,
                sample_dur,
                &out_clip,
            );

            let t0 = Instant::now();
            let res = run_cancellable_ffmpeg(&ffmpeg_path, &enc_args, &stop_flag);
            let elapsed_secs = t0.elapsed().as_secs_f64();

            match res {
                Ok(()) => {
                    let measured_bytes = std::fs::metadata(&out_clip).map(|m| m.len()).ok();
                    let playback_rel = if variant_snapshot.recipe.container == ContainerFormat::Mkv
                    {
                        let play_clip = session_dir.join(format!("variant_{idx}.play.mp4"));
                        let play_rel = format!("playground/{session_id}/variant_{idx}.play.mp4");
                        if remux_for_webview_playback(
                            &ffmpeg_path,
                            &out_clip,
                            &play_clip,
                            variant_snapshot.recipe.codec,
                            &stop_flag,
                        )
                        .is_ok()
                        {
                            Some(play_rel)
                        } else {
                            Some(out_rel.clone())
                        }
                    } else {
                        Some(out_rel.clone())
                    };

                    let (projected_bytes, projected_secs) = match (total_dur, measured_bytes) {
                        (Some(td), Some(mb)) if td > sample_dur && sample_dur >= 2.0 => {
                            let scale = td / sample_dur;
                            (
                                Some(((mb as f64) * scale) as u64),
                                Some(elapsed_secs * scale),
                            )
                        }
                        (_, Some(mb)) => (Some(mb), Some(elapsed_secs)),
                        _ => (None, None),
                    };
                    let bitrate_kbps = measured_bytes.map(|mb| {
                        if sample_dur > 0.1 {
                            (mb as f64) * 8.0 / (sample_dur * 1000.0)
                        } else {
                            0.0
                        }
                    });

                    self.update_session_if_current(my_seq, &on_update, |sess| {
                        let ratio = match (projected_bytes, sess.source_bytes) {
                            (Some(pb), sb) if sb > 0 => Some((pb as f64 / sb as f64) * 100.0),
                            _ => None,
                        };
                        if let Some(v) = sess.variants.get_mut(idx) {
                            v.status = PlaygroundVariantStatus::Ready;
                            v.output_path = Some(out_clip.to_string_lossy().to_string());
                            v.output_rel_path = Some(out_rel.clone());
                            v.playback_rel_path = playback_rel.clone();
                            v.measured_bytes = measured_bytes;
                            v.elapsed_secs = Some(elapsed_secs);
                            v.projected_bytes = projected_bytes;
                            v.projected_secs = projected_secs;
                            v.bitrate_kbps = bitrate_kbps;
                            v.size_ratio_pct = ratio;
                            v.error = None;
                        }
                        sess.completed_count = sess
                            .variants
                            .iter()
                            .filter(|v| v.status == PlaygroundVariantStatus::Ready)
                            .count();
                    });
                }
                Err(err) => {
                    let was_canceled = stop_flag.load(Ordering::SeqCst);
                    let _ = std::fs::remove_file(&out_clip);
                    self.update_session_if_current(my_seq, &on_update, |sess| {
                        if let Some(v) = sess.variants.get_mut(idx) {
                            v.status = if was_canceled {
                                PlaygroundVariantStatus::Canceled
                            } else {
                                PlaygroundVariantStatus::Failed
                            };
                            v.elapsed_secs = Some(elapsed_secs);
                            v.error = if was_canceled { None } else { Some(err.clone()) };
                        }
                    });
                }
            }
        }

        self.update_session_if_current(my_seq, &on_update, |sess| {
            sess.running = false;
            let ready = sess
                .variants
                .iter()
                .filter(|v| v.status == PlaygroundVariantStatus::Ready)
                .count();
            let failed = sess
                .variants
                .iter()
                .filter(|v| v.status == PlaygroundVariantStatus::Failed)
                .count();
            sess.completed_count = ready;
            sess.status_message = if sess.canceled {
                format!("Stopped ({ready}/{} ready).", sess.total_count)
            } else if failed > 0 {
                format!("Finished: {ready} ready, {failed} failed.")
            } else {
                format!("Ready: {ready}/{} variants encoded.", sess.total_count)
            };
        });
    }

    fn update_session_if_current(
        &self,
        expected_seq: u64,
        on_update: &Arc<dyn Fn(&PlaygroundSession) + Send + Sync>,
        mutate: impl FnOnce(&mut PlaygroundSession),
    ) {
        if self.run_seq.load(Ordering::SeqCst) != expected_seq {
            return;
        }
        let snapshot = {
            let Ok(mut guard) = self.session.lock() else {
                return;
            };
            let Some(ref mut sess) = *guard else {
                return;
            };
            mutate(sess);
            sess.clone()
        };
        on_update(&snapshot);
    }
}

fn build_playground_encode_args(
    src_path: &Path,
    probe: Option<&ProbeResult>,
    video_map_spec: &str,
    recipe: &EncodeRecipe,
    start_secs: f64,
    sample_dur: f64,
    out_clip: &Path,
) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-y".to_string(),
        "-protocol_whitelist".to_string(),
        "file,pipe".to_string(),
        "-ss".to_string(),
        format!("{start_secs:.3}"),
        "-i".to_string(),
        src_path.to_string_lossy().to_string(),
        "-t".to_string(),
        format!("{sample_dur:.3}"),
        "-map".to_string(),
        video_map_spec.to_string(),
        "-map".to_string(),
        "0:a?".to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
    ];

    if recipe.family == PresetFamily::Remux {
        args.extend(["-c:v:0".to_string(), "copy".to_string()]);
    } else {
        args.push("-c:v:0".to_string());
        args.push(recipe.codec.encoder_name().to_string());
        args.push("-preset:v:0".to_string());
        args.push(recipe.effort.clone());
        args.push("-crf:v:0".to_string());
        args.push(recipe.crf.to_string());

        if recipe.codec == VideoCodec::Hevc {
            if let Some(ref tune) = recipe.tune {
                let t = tune.trim();
                if !t.is_empty() {
                    args.push("-tune:v:0".to_string());
                    args.push(t.to_string());
                }
            }
            let mut x265_params: Vec<String> = Vec::new();
            if let Some(aq) = recipe.aq_mode {
                x265_params.push(format!("aq-mode={aq}"));
            }
            if let Some(nr) = recipe.hevc_denoise.filter(|&n| n > 0) {
                let nr = nr.min(2000);
                x265_params.push(format!("nr-inter={nr}"));
                x265_params.push(format!("nr-intra={nr}"));
            }
            if !x265_params.is_empty() {
                args.push("-x265-params".to_string());
                args.push(x265_params.join(":"));
            }
            if recipe.container == ContainerFormat::Mp4 {
                args.push("-tag:v:0".to_string());
                args.push("hvc1".to_string());
            }
        } else if recipe.codec == VideoCodec::Av1 {
            if let Some(fg) = recipe.film_grain.filter(|&n| n > 0) {
                let fg = fg.min(50);
                let denoise = if recipe.film_grain_denoise && !recipe.denoise_filter.is_active() {
                    1
                } else {
                    0
                };
                args.push("-svtav1-params".to_string());
                args.push(format!("film-grain={fg}:film-grain-denoise={denoise}"));
            }
        }

        let selected_video_stream = probe.and_then(|p| {
            p.streams
                .iter()
                .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
        });
        let is_hdr = selected_video_stream.is_some_and(stream_is_hdr);
        let apply_deinterlace = (recipe.compat_overrides.allow_deinterlace
            || recipe.compat_overrides.force_override_gates)
            && selected_video_stream.is_some_and(stream_is_interlaced);
        let apply_hdr_to_sdr = recipe.compat_overrides.tonemap_hdr_to_sdr && is_hdr;

        let target_dims = recipe.max_height.filter(|&v| v > 0).and_then(|mh| {
            let s = selected_video_stream?;
            let (mut w, mut h) = (s.width?, s.height?);
            if matches!(s.rotation.map(|r| r.rem_euclid(360)), Some(90 | 270)) {
                std::mem::swap(&mut w, &mut h);
            }
            compute_downsample_dimensions(w, h, mh)
        });

        if let Some(vf_chain) =
            build_video_filter_chain(recipe, apply_deinterlace, target_dims, apply_hdr_to_sdr)
        {
            args.push("-filter:v:0".to_string());
            args.push(vf_chain);
        }

        args.push("-pix_fmt:v:0".to_string());
        args.push(if recipe.ten_bit {
            "yuv420p10le".to_string()
        } else {
            "yuv420p".to_string()
        });
        args.push("-fps_mode:v:0".to_string());
        args.push("passthrough".to_string());
    }

    let extra_flags = recipe.parsed_custom_flags();
    if !extra_flags.is_empty() {
        args.extend(extra_flags);
    }

    if recipe.container == ContainerFormat::Mp4 {
        args.extend(["-movflags".to_string(), "+faststart".to_string()]);
    }

    args.extend([
        "-f".to_string(),
        recipe.container.muxer().to_string(),
        out_clip.to_string_lossy().to_string(),
    ]);
    args
}

/// Fast stream-copy remux from MKV to MP4 so Tauri's WKWebView `<video>` element can play
/// MKV playground outputs without re-encoding or changing frame pixels.
fn remux_for_webview_playback(
    ffmpeg_path: &Path,
    mkv_path: &Path,
    mp4_path: &Path,
    codec: VideoCodec,
    stop_flag: &AtomicBool,
) -> Result<(), String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-y".to_string(),
        "-i".to_string(),
        mkv_path.to_string_lossy().to_string(),
        "-map".to_string(),
        "0:v:0".to_string(),
        "-map".to_string(),
        "0:a?".to_string(),
        "-c:v".to_string(),
        "copy".to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
    ];
    if codec == VideoCodec::Hevc {
        args.extend(["-tag:v".to_string(), "hvc1".to_string()]);
    }
    args.extend([
        "-movflags".to_string(),
        "+faststart".to_string(),
        mp4_path.to_string_lossy().to_string(),
    ]);
    run_cancellable_ffmpeg(ffmpeg_path, &args, stop_flag)
}

fn run_cancellable_ffmpeg(
    ffmpeg_path: &Path,
    args: &[String],
    stop_flag: &AtomicBool,
) -> Result<(), String> {
    if stop_flag.load(Ordering::SeqCst) {
        return Err("Canceled".to_string());
    }
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    apply_no_window(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed launching FFmpeg: {e}"))?;

    let stderr_handle = child.stderr.take().map(|mut se| {
        std::thread::spawn(move || {
            let mut tail = Vec::with_capacity(8192);
            let mut buf = [0u8; 4096];
            loop {
                match se.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if n >= 8192 {
                            tail.clear();
                            tail.extend_from_slice(&buf[n - 8192..n]);
                        } else {
                            let overflow = (tail.len() + n).saturating_sub(8192);
                            if overflow > 0 {
                                tail.drain(..overflow);
                            }
                            tail.extend_from_slice(&buf[..n]);
                        }
                    }
                }
            }
            String::from_utf8_lossy(&tail).into_owned()
        })
    });

    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if stop_flag.load(Ordering::SeqCst) {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err("Canceled".to_string());
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(format!("Failed waiting for FFmpeg: {e}"));
            }
        }
    };

    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        let tail = stderr_text
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        Err(if tail.is_empty() {
            "FFmpeg failed encoding Playground variant.".to_string()
        } else {
            tail
        })
    }
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total = total.saturating_add(dir_size_bytes(&p));
            } else if let Ok(m) = entry.metadata() {
                total = total.saturating_add(m.len());
            }
        }
    }
    total
}

fn prune_old_playground_sessions(root: &Path, keep_id: &str, max_sessions: usize) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut dirs: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == keep_id {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        dirs.push((p, mtime));
    }
    if dirs.len() < max_sessions {
        return;
    }
    dirs.sort_by_key(|(_, m)| *m);
    let to_remove = dirs.len().saturating_sub(max_sessions.saturating_sub(1));
    for (p, _) in dirs.into_iter().take(to_remove) {
        let _ = std::fs::remove_dir_all(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PresetVariant;

    #[test]
    fn expands_2d_crf_by_effort_matrix() {
        let req = PlaygroundRunRequest {
            source_path: "/tmp/clip.mp4".to_string(),
            start_secs: Some(5.0),
            duration_secs: Some(10.0),
            mode: PlaygroundRunMode::Matrix,
            base_recipe: EncodeRecipe::archive_balanced_default(),
            presets: vec![],
            axis_a: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::Crf,
                values: vec!["18".into(), "22".into(), "26".into()],
            }),
            axis_b: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::Effort,
                values: vec!["medium".into(), "slow".into()],
            }),
        };
        let variants = expand_playground_variants(&req).expect("expand");
        assert_eq!(variants.len(), 6);
        assert_eq!(variants[0].label, "CRF 18 × Effort medium");
        assert_eq!(variants[0].recipe.crf, 18);
        assert_eq!(variants[0].recipe.effort, "medium");
        assert_eq!(variants[5].label, "CRF 26 × Effort slow");
        assert_eq!(variants[5].recipe.crf, 26);
        assert_eq!(variants[5].recipe.effort, "slow");
    }

    #[test]
    fn expands_1d_sweep_and_deduplicates_values() {
        let req = PlaygroundRunRequest {
            source_path: "/tmp/clip.mp4".to_string(),
            start_secs: None,
            duration_secs: None,
            mode: PlaygroundRunMode::Matrix,
            base_recipe: EncodeRecipe::archive_balanced_default(),
            presets: vec![],
            axis_a: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::Crf,
                values: vec!["20".into(), "20".into(), "24".into()],
            }),
            axis_b: None,
        };
        let variants = expand_playground_variants(&req).expect("expand");
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0].recipe.crf, 20);
        assert_eq!(variants[1].recipe.crf, 24);
    }

    #[test]
    fn codec_axis_normalizes_effort_and_crf_for_each_codec() {
        let req = PlaygroundRunRequest {
            source_path: "/tmp/clip.mp4".to_string(),
            start_secs: None,
            duration_secs: None,
            mode: PlaygroundRunMode::Matrix,
            base_recipe: EncodeRecipe::archive_balanced_default(),
            presets: vec![],
            axis_a: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::Codec,
                values: vec!["hevc".into(), "av1".into()],
            }),
            axis_b: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::Crf,
                values: vec!["22".into(), "28".into()],
            }),
        };
        let variants = expand_playground_variants(&req).expect("expand");
        assert_eq!(variants.len(), 4);
        assert_eq!(variants[0].recipe.codec, VideoCodec::Hevc);
        assert_eq!(variants[0].recipe.effort, "slow");
        assert_eq!(variants[2].recipe.codec, VideoCodec::Av1);
        assert_eq!(variants[2].recipe.effort, "5");
        assert_eq!(variants[2].recipe.crf, 22);
    }

    #[test]
    fn caps_combinations_at_max_playground_variants() {
        let req = PlaygroundRunRequest {
            source_path: "/tmp/clip.mp4".to_string(),
            start_secs: None,
            duration_secs: None,
            mode: PlaygroundRunMode::Matrix,
            base_recipe: EncodeRecipe::archive_balanced_default(),
            presets: vec![],
            axis_a: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::Crf,
                values: (16..=25).map(|v| v.to_string()).collect(),
            }),
            axis_b: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::Effort,
                values: vec!["medium".into(), "slow".into(), "slower".into()],
            }),
        };
        let variants = expand_playground_variants(&req).expect("expand");
        assert_eq!(variants.len(), MAX_PLAYGROUND_VARIANTS);
    }

    #[test]
    fn expands_presets_shootout() {
        let hevc = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Hevc,
            ContainerFormat::Mkv,
        );
        let av1 = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Best,
            VideoCodec::Av1,
            ContainerFormat::Mkv,
        );
        let req = PlaygroundRunRequest {
            source_path: "/tmp/clip.mp4".to_string(),
            start_secs: None,
            duration_secs: None,
            mode: PlaygroundRunMode::Presets,
            base_recipe: hevc.clone(),
            presets: vec![
                PlaygroundPresetItem {
                    id: "p1".into(),
                    label: "HEVC Balanced".into(),
                    recipe: hevc,
                },
                PlaygroundPresetItem {
                    id: "p2".into(),
                    label: "AV1 Best".into(),
                    recipe: av1,
                },
            ],
            axis_a: None,
            axis_b: None,
        };
        let variants = expand_playground_variants(&req).expect("expand");
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0].label, "HEVC Balanced");
        assert_eq!(variants[1].label, "AV1 Best");
    }
}
