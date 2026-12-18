//! Transcode Playground: preset shootouts & bounded Cartesian parameter sweeps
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

pub const MAX_PLAYGROUND_AXES: usize = 4;
pub const RECENT_PLAYGROUND_SESSIONS: usize = 8;

/// The Playground already offered x265 fast and SVT 8. Preserve their actual
/// encoder values rather than converting these comparisons to slow or 5.
pub fn playground_efforts(codec: VideoCodec) -> &'static [&'static str] {
    match codec {
        VideoCodec::Hevc => &["fast", "medium", "slow", "slower", "veryslow"],
        VideoCodec::Av1 => &["3", "4", "5", "6", "7", "8"],
    }
}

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
    HevcAq,
    HevcTune,
    GrainDenoise,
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
            Self::HevcAq => "HEVC AQ mode",
            Self::HevcTune => "HEVC Tune",
            Self::GrainDenoise => "AV1 Grain Denoise",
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

/// One explicitly configured encoder with its fixed recipe and enabled sweeps.
/// Codec is selected by the group, not multiplied by another encoder's settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaygroundCodecMatrix {
    pub base_recipe: EncodeRecipe,
    /// Explicit changes to the preset, applied once, using the same value
    /// parser and encoder compatibility checks as the corresponding sweep.
    #[serde(default)]
    pub fixed: Vec<PlaygroundFixedSetting>,
    pub axes: Vec<PlaygroundAxis>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaygroundFixedSetting {
    pub kind: PlaygroundAxisKind,
    pub value: String,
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
    /// Keep A/B compatible with existing messages. Extras continue in visual order.
    #[serde(default)]
    pub extra_axes: Vec<PlaygroundAxis>,
    #[serde(default)]
    pub codec_matrices: Vec<PlaygroundCodecMatrix>,
    /// Immutable ordered source set, shared by every clip in one experiment.
    /// Empty means a legacy/single-clip request.
    #[serde(default)]
    pub batch_source_paths: Vec<String>,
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
    #[serde(default)]
    pub progress_pct: Option<f64>,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaygroundSavedSettingDraft {
    #[serde(default)]
    pub parameterized: bool,
    #[serde(default)]
    pub fixed: String,
    #[serde(default)]
    pub values: Vec<String>,
}

pub const DEFAULT_FRAME_CACHE_RAM_PCT: u8 = 50;
pub const MAX_FRAME_CACHE_RAM_PCT: u8 = 80;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaygroundMemoryInfo {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Queries physical total RAM and currently available RAM without adding external crates.
pub fn system_memory_info() -> PlaygroundMemoryInfo {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CStr;
        let mut total_bytes: u64 = 0;
        let mut size = std::mem::size_of::<u64>();
        let name = CStr::from_bytes_with_nul(b"hw.memsize\0").expect("valid cstr");
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&mut total_bytes as *mut u64).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            total_bytes = 0;
        }

        let mut available_bytes: u64 = 0;
        unsafe {
            let mut vm_stat: libc::vm_statistics64 = std::mem::zeroed();
            let mut count = (std::mem::size_of::<libc::vm_statistics64>()
                / std::mem::size_of::<libc::natural_t>())
                as libc::mach_msg_type_number_t;
            #[allow(deprecated)]
            let host = libc::mach_host_self();
            if libc::host_statistics64(
                host,
                libc::HOST_VM_INFO64,
                (&mut vm_stat as *mut libc::vm_statistics64).cast(),
                &mut count,
            ) == libc::KERN_SUCCESS
            {
                let page_size = libc::sysconf(libc::_SC_PAGESIZE).max(4096) as u64;
                let reclaimable_pages = (vm_stat.free_count as u64)
                    .saturating_add(vm_stat.inactive_count as u64)
                    .saturating_add(vm_stat.speculative_count as u64);
                available_bytes = reclaimable_pages.saturating_mul(page_size);
            }
        }
        if available_bytes == 0 && total_bytes > 0 {
            available_bytes = total_bytes / 2;
        }
        return PlaygroundMemoryInfo {
            total_bytes,
            available_bytes: available_bytes.min(total_bytes),
        };
    }

    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }
        extern "system" {
            fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            return PlaygroundMemoryInfo {
                total_bytes: status.ull_total_phys,
                available_bytes: status.ull_avail_phys.min(status.ull_total_phys),
            };
        }
        return PlaygroundMemoryInfo::default();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
            let mut total_kb: u64 = 0;
            let mut avail_kb: u64 = 0;
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:") {
                    total_kb = rest
                        .split_whitespace()
                        .next()
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(0);
                } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                    avail_kb = rest
                        .split_whitespace()
                        .next()
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(0);
                }
            }
            let total_bytes = total_kb.saturating_mul(1024);
            let available_bytes = if avail_kb > 0 {
                avail_kb.saturating_mul(1024).min(total_bytes)
            } else {
                total_bytes / 2
            };
            return PlaygroundMemoryInfo {
                total_bytes,
                available_bytes,
            };
        }
        return PlaygroundMemoryInfo::default();
    }

    #[cfg(not(any(unix, target_os = "windows")))]
    {
        PlaygroundMemoryInfo::default()
    }
}

/// Computes the effective Playground RAM frame-cache byte budget:
/// `min(ram_pct% of total RAM, 85% of currently available RAM)` so the cache uses
/// available memory up to the user's cap without pushing the OS into swap.
pub fn compute_frame_cache_budget_bytes(ram_pct: u8, mem: PlaygroundMemoryInfo) -> u64 {
    if ram_pct == 0 || mem.total_bytes == 0 {
        return 0;
    }
    let clamped_pct = ram_pct.min(MAX_FRAME_CACHE_RAM_PCT) as u64;
    let total_cap = mem.total_bytes.saturating_mul(clamped_pct) / 100;
    if mem.available_bytes == 0 {
        return total_cap;
    }
    let avail_cap = mem.available_bytes.saturating_mul(85) / 100;
    total_cap.min(avail_cap)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaygroundSavedConfig {
    #[serde(default)]
    pub saved: bool,
    #[serde(default)]
    pub run_mode: PlaygroundRunMode,
    #[serde(default)]
    pub base_id: Option<String>,
    #[serde(default)]
    pub start_secs: Option<f64>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub selected_preset_ids: Vec<String>,
    #[serde(default)]
    pub fixed_codec: Option<VideoCodec>,
    #[serde(default)]
    pub codec_parameterized: bool,
    #[serde(default)]
    pub sweep_codecs: Vec<VideoCodec>,
    #[serde(default)]
    pub matrix_drafts: std::collections::HashMap<
        String,
        std::collections::HashMap<String, PlaygroundSavedSettingDraft>,
    >,
    /// Percentage of total system RAM allowed for Playground's decoded frame cache
    /// (`None` => default 50%, `Some(0)` => disabled).
    #[serde(default)]
    pub frame_cache_ram_pct: Option<u8>,
}

/// Normalize an `EncodeRecipe` so codec-specific fields (CRF range, effort, grain/denoise)
/// remain valid after an axis value mutation.
pub fn normalize_recipe_for_codec(recipe: &mut EncodeRecipe) {
    if recipe.family == PresetFamily::Remux {
        return;
    }
    let (min_crf, max_crf) = recipe.codec.crf_range();
    recipe.crf = recipe.crf.clamp(min_crf, max_crf);

    let valid_efforts = playground_efforts(recipe.codec);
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
    if recipe.family == PresetFamily::Remux {
        return Err("Choose an encoding preset as the parameter base, not stream copy.".into());
    }
    match (kind, recipe.codec) {
        (PlaygroundAxisKind::FilmGrain | PlaygroundAxisKind::GrainDenoise, VideoCodec::Hevc) => {
            return Err(format!(
                "{} requires AV1. Select AV1 or remove this axis.",
                kind.display_name()
            ))
        }
        (
            PlaygroundAxisKind::HevcDenoise
            | PlaygroundAxisKind::HevcAq
            | PlaygroundAxisKind::HevcTune,
            VideoCodec::Av1,
        ) => {
            return Err(format!(
                "{} requires HEVC. Select HEVC or remove this axis.",
                kind.display_name()
            ))
        }
        _ => {}
    }
    let label = match kind {
        PlaygroundAxisKind::Codec => match val.to_ascii_lowercase().as_str() {
            "hevc" | "h265" | "x265" | "libx265" => {
                let prev = recipe.codec;
                recipe.codec = VideoCodec::Hevc;
                if prev != VideoCodec::Hevc {
                    recipe.effort = "slow".to_string();
                }
                "HEVC".to_string()
            }
            "av1" | "svtav1" | "libsvtav1" => {
                let prev = recipe.codec;
                recipe.codec = VideoCodec::Av1;
                if prev != VideoCodec::Av1 {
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
            let (min_crf, max_crf) = recipe.codec.playground_crf_range();
            if !(min_crf..=max_crf).contains(&parsed) {
                return Err(format!(
                    "{} CRF must be {min_crf}–{max_crf}; got {parsed}.",
                    recipe.codec.short_tag()
                ));
            }
            recipe.crf = parsed;
            format!("CRF {parsed}")
        }
        PlaygroundAxisKind::Effort => {
            let lower = val.to_ascii_lowercase();
            let valid = playground_efforts(recipe.codec);
            if let Some(matched) = valid.iter().find(|e| **e == lower) {
                recipe.effort = (*matched).to_string();
                format!("Effort {matched}")
            } else {
                return Err(format!("Invalid {} effort: {val}. Choose {}. Use CRF or bit depth instead of effort when comparing codecs.", recipe.codec.short_tag(), valid.join(", ")));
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
            if parsed > 50 {
                return Err("AV1 film grain must be 0–50.".into());
            }
            recipe.film_grain = (parsed > 0).then_some(parsed);
            if parsed == 0 {
                "Grain Off".to_string()
            } else {
                format!("Grain {parsed}")
            }
        }
        PlaygroundAxisKind::HevcDenoise => {
            let parsed: u16 = if val.eq_ignore_ascii_case("off") {
                0
            } else {
                val.parse()
                    .map_err(|_| format!("Invalid HEVC denoise value: {val}"))?
            };
            if parsed > 2000 {
                return Err("HEVC denoise must be 0–2000.".into());
            }
            recipe.hevc_denoise = (parsed > 0).then_some(parsed);
            if parsed == 0 {
                "NR Off".to_string()
            } else {
                format!("NR {parsed}")
            }
        }
        PlaygroundAxisKind::HevcAq => {
            let aq = val
                .parse::<u8>()
                .ok()
                .filter(|v| *v <= 4)
                .ok_or_else(|| format!("Invalid HEVC AQ mode: {val}. Choose 0–4."))?;
            recipe.aq_mode = Some(aq);
            format!("AQ {aq}")
        }
        PlaygroundAxisKind::HevcTune => {
            let tune = val.to_ascii_lowercase();
            recipe.tune = match tune.as_str() {
                "off" | "none" => None,
                "psnr" | "ssim" | "grain" | "animation" | "fastdecode" | "zerolatency" => {
                    Some(tune)
                }
                _ => return Err(format!("Invalid HEVC tune: {val}.")),
            };
            format!("Tune {}", recipe.tune.as_deref().unwrap_or("off"))
        }
        PlaygroundAxisKind::GrainDenoise => {
            recipe.film_grain_denoise = match val.to_ascii_lowercase().as_str() {
                "on" | "true" | "1" => true,
                "off" | "false" | "0" => false,
                _ => return Err(format!("Invalid AV1 grain denoise: {val}. Choose on/off.")),
            };
            format!(
                "Grain denoise {}",
                if recipe.film_grain_denoise {
                    "on"
                } else {
                    "off"
                }
            )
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
                if !(240..=4320).contains(&h) {
                    return Err("Choose Original or a height between 240 and 4320.".into());
                }
                recipe.max_height = Some(h);
                format!("{h}p")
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
    if kind == PlaygroundAxisKind::Codec {
        // Valid CRF values and all encoder-independent settings carry over;
        // an out-of-range request must never be silently relabeled.
        let requested_crf = recipe.crf;
        normalize_recipe_for_codec(recipe);
        recipe.crf = requested_crf;
    }
    recipe.is_custom = !recipe.matches_builtin_defaults();
    Ok(label)
}

/// Count the entire experiment without truncating the requested work.
pub fn validate_playground_size(variants: usize, clips: usize) -> Result<usize, String> {
    if clips == 0 { return Err("Add at least one clip.".into()); }
    if variants == 0 { return Err("Choose at least one variant.".into()); }
    variants.checked_mul(clips).ok_or_else(|| "The output count cannot be represented on this system.".into())
}

fn validate_experiment_recipe(
    recipe: &EncodeRecipe,
    kinds: &[PlaygroundAxisKind],
) -> Result<(), String> {
    if recipe.family == PresetFamily::Remux {
        return if kinds.is_empty() {
            Ok(())
        } else {
            Err("Choose an encoding base preset.".into())
        };
    }
    let (low, high) = recipe.codec.crf_range();
    if !(low..=high).contains(&recipe.crf) {
        return Err(format!(
            "{} CRF must be {low}–{high}.",
            recipe.codec.short_tag()
        ));
    }
    if !playground_efforts(recipe.codec)
        .iter()
        .any(|v| v.eq_ignore_ascii_case(recipe.effort.trim()))
    {
        return Err(format!(
            "{} does not support effort {}.",
            recipe.codec.short_tag(),
            recipe.effort
        ));
    }
    if kinds.contains(&PlaygroundAxisKind::GrainDenoise)
        && (recipe.film_grain.unwrap_or_default() == 0 || recipe.denoise_filter.is_active())
    {
        return Err(
            "AV1 Grain Denoise needs nonzero film grain and the separate denoise filter off."
                .into(),
        );
    }
    // FFmpeg uses its final option for duplicate encoder flags. Don't label
    // an output with a sweep that a saved custom argument would override.
    for flag in recipe.parsed_custom_flags() {
        let key = flag.split([':', '=']).next().unwrap_or_default();
        let conflict = match key {
            "-crf" | "-qp" => kinds.contains(&PlaygroundAxisKind::Crf),
            "-preset" => kinds.contains(&PlaygroundAxisKind::Effort),
            "-pix_fmt" => kinds.contains(&PlaygroundAxisKind::TenBit),
            "-tune" => kinds.contains(&PlaygroundAxisKind::HevcTune),
            "-x265-params" => kinds.iter().any(|k| {
                matches!(
                    k,
                    PlaygroundAxisKind::HevcDenoise
                        | PlaygroundAxisKind::HevcAq
                        | PlaygroundAxisKind::Crf
                        | PlaygroundAxisKind::Effort
                        | PlaygroundAxisKind::Codec
                )
            }),
            "-svtav1-params" => kinds.iter().any(|k| {
                matches!(
                    k,
                    PlaygroundAxisKind::FilmGrain
                        | PlaygroundAxisKind::GrainDenoise
                        | PlaygroundAxisKind::Crf
                        | PlaygroundAxisKind::Effort
                        | PlaygroundAxisKind::Codec
                )
            }),
            "-vf" | "-filter" => kinds.iter().any(|k| {
                matches!(
                    k,
                    PlaygroundAxisKind::MaxHeight | PlaygroundAxisKind::DenoiseFilter
                )
            }),
            "-vcodec" | "-codec" | "-c" => {
                !kinds.is_empty() && !flag.starts_with("-c:a") && !flag.starts_with("-codec:a")
            }
            _ => false,
        };
        if conflict {
            return Err(format!("Custom option {flag} can override this sweep. Remove it from the base or choose another preset."));
        }
    }
    Ok(())
}

fn queued_variant(index: usize, recipe: EncodeRecipe, labels: Vec<String>) -> PlaygroundVariant {
    PlaygroundVariant {
        id: format!("v-{index}"),
        index,
        label: labels.join(" × "),
        axis_a_label: labels.first().cloned(),
        axis_b_label: labels.get(1).cloned(),
        recipe,
        status: PlaygroundVariantStatus::Queued,
        progress_pct: None,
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
    }
}

/// A/B remain the first two axes. Extra axes extend the Cartesian product;
/// the last one changes fastest, regardless of where Codec appears.
pub fn expand_playground_variants(
    req: &PlaygroundRunRequest,
) -> Result<Vec<PlaygroundVariant>, String> {
    let clip_count = req.batch_source_paths.len().max(1);
    let mut out = Vec::new();
    if req.mode == PlaygroundRunMode::Presets {
        if req.presets.is_empty() {
            return Err("Select at least one preset to run in Playground.".into());
        }
        validate_playground_size(req.presets.len(), clip_count)?;
        for item in &req.presets {
            let mut recipe = item.recipe.clone();
            validate_experiment_recipe(&recipe, &[])?;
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
            out.push(queued_variant(out.len(), recipe, vec![label]));
        }
        return Ok(out);
    }
    if !req.codec_matrices.is_empty() {
        if req.axis_a.is_some() || req.axis_b.is_some() || !req.extra_axes.is_empty() {
            return Err("Choose per-encoder settings or numbered axes, not both.".into());
        }
        let mut codecs = Vec::new();
        for matrix in &req.codec_matrices {
            let codec = matrix.base_recipe.codec;
            if codecs.contains(&codec) {
                return Err(format!("{} is already configured.", codec.display_name()));
            }
            codecs.push(codec);
            if matrix.base_recipe.family == PresetFamily::Remux {
                return Err("Choose an encoding preset as the parameter base, not stream copy.".into());
            }
            if matrix.axes.iter().any(|axis| axis.kind == PlaygroundAxisKind::Codec) {
                return Err("Select encoders in the Codec setting, not inside an encoder's matrix.".into());
            }
            let mut base = matrix.base_recipe.clone();
            let mut fixed = Vec::new();
            for setting in &matrix.fixed {
                if setting.kind == PlaygroundAxisKind::Codec
                    || fixed.contains(&setting.kind)
                    || matrix.axes.iter().any(|axis| axis.kind == setting.kind)
                {
                    return Err(format!("{}: choose either Fixed or Parameterized for {}.",
                        codec.display_name(), setting.kind.display_name()));
                }
                apply_axis_value(&mut base, setting.kind, &setting.value)
                    .map_err(|error| format!("{}: {error}", codec.display_name()))?;
                fixed.push(setting.kind);
            }
            if !base.film_grain_denoise {
                fixed.retain(|kind| *kind != PlaygroundAxisKind::GrainDenoise);
            }
            expand_matrix(&base, matrix.axes.iter(), &fixed, Some(codec.display_name()), clip_count, &mut out)
                .map_err(|error| format!("{}: {error}", codec.display_name()))?;
        }
        validate_playground_size(out.len(), clip_count)?;
        return Ok(out);
    }
    if req.axis_a.is_none() || (req.axis_b.is_none() && !req.extra_axes.is_empty()) {
        return Err("Choose axes in order, starting with Axis A.".into());
    }
    if req.extra_axes.len() > MAX_PLAYGROUND_AXES - 2 {
        return Err(format!("Choose at most {MAX_PLAYGROUND_AXES} axes."));
    }
    expand_matrix(
        &req.base_recipe,
        req.axis_a.iter().chain(&req.axis_b).chain(&req.extra_axes),
        &[],
        None,
        clip_count,
        &mut out,
    )?;
    validate_playground_size(out.len(), clip_count)?;
    Ok(out)
}

fn expand_matrix<'a>(
    base_recipe: &EncodeRecipe,
    axes: impl IntoIterator<Item = &'a PlaygroundAxis>,
    fixed_checks: &[PlaygroundAxisKind],
    group_label: Option<&str>,
    clip_count: usize,
    out: &mut Vec<PlaygroundVariant>,
) -> Result<(), String> {
    let mut kinds = Vec::new();
    let mut values = Vec::new();
    let mut count: usize = 1;
    for axis in axes {
        if kinds.contains(&axis.kind) {
            return Err(format!(
                "{} is already selected. Use each axis once.",
                axis.kind.display_name()
            ));
        }
        kinds.push(axis.kind);
        let mut seen = HashSet::new();
        let distinct: Vec<_> = axis
            .values
            .iter()
            .map(|value| value.trim())
            .filter(|v| !v.is_empty() && seen.insert(v.to_ascii_lowercase()))
            .collect();
        if distinct.is_empty() {
            return Err(format!(
                "Choose at least one {} value.",
                axis.kind.display_name()
            ));
        }
        count = count.checked_mul(distinct.len()).ok_or("The variant count cannot be represented on this system.")?;
        values.push(distinct);
    }
    let cumulative = out.len().checked_add(count)
        .ok_or("The variant count cannot be represented on this system.")?;
    validate_playground_size(cumulative, clip_count)?;
    out.try_reserve_exact(count).map_err(|_| format!("Not enough memory to prepare {count} Playground variants."))?;
    let mut checked_settings = kinds.clone();
    checked_settings.extend_from_slice(fixed_checks);
    let mut labels_seen = HashSet::new();
    labels_seen.try_reserve(count).map_err(|_| format!("Not enough memory to validate {count} Playground variants."))?;
    for n in 0..count {
        let mut recipe = base_recipe.clone();
        let mut remainder = n;
        let mut chosen = vec![""; kinds.len()];
        for i in (0..kinds.len()).rev() {
            chosen[i] = values[i][remainder % values[i].len()];
            remainder /= values[i].len();
        }
        let mut labels = vec![String::new(); kinds.len()];
        for codec_first in [true, false] {
            for (i, &kind) in kinds.iter().enumerate() {
                if (kind == PlaygroundAxisKind::Codec) == codec_first {
                    labels[i] = apply_axis_value(&mut recipe, kind, chosen[i])?;
                }
            }
        }
        let (min_crf, max_crf) = recipe.codec.playground_crf_range();
        if !(min_crf..=max_crf).contains(&recipe.crf) {
            return Err(format!("{} CRF must be {min_crf}–{max_crf}; got {}.",
                recipe.codec.display_name(), recipe.crf));
        }
        validate_experiment_recipe(&recipe, &checked_settings)?;
        if !labels_seen.insert(labels.clone()) {
            return Err(format!(
                "Duplicate combination: {}. Remove equivalent axis values.",
                labels.join(" × ")
            ));
        }
        if let Some(group) = group_label {
            labels.insert(0, group.to_owned());
        }
        out.push(queued_variant(out.len(), recipe, labels));
    }
    Ok(())
}

#[derive(Clone)]
pub struct PlaygroundManager {
    pub preview_dir: PathBuf,
    pub app_data_dir: PathBuf,
    pub session: Arc<Mutex<Option<PlaygroundSession>>>,
    pub sessions: Arc<Mutex<Vec<PlaygroundSession>>>,
    cancel_flag: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    run_seq: Arc<AtomicU64>,
}

impl PlaygroundManager {
    pub fn new(preview_dir: PathBuf) -> Self {
        let app_data_dir = preview_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| preview_dir.clone());
        Self::new_with_app_data_dir(preview_dir, app_data_dir)
    }

    pub fn new_with_app_data_dir(preview_dir: PathBuf, app_data_dir: PathBuf) -> Self {
        let root = preview_dir.join("playground");
        cleanup_stale_runtime_dirs(&root);
        let loaded = load_persisted_sessions(&app_data_dir, &root);
        let latest = loaded.first().cloned();
        Self {
            preview_dir,
            app_data_dir,
            session: Arc::new(Mutex::new(latest)),
            sessions: Arc::new(Mutex::new(loaded)),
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

    pub fn list_sessions(&self) -> Vec<PlaygroundSession> {
        self.sessions
            .lock()
            .ok()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// Resolve an encrypted Playground scratchpad clip (`.msenc`) to an ephemeral
    /// process-scoped temp file for native decoders (e.g. libmpv). Plaintext paths
    /// are returned unchanged.
    pub fn resolve_playback_path(&self, path: &Path) -> Result<PathBuf, String> {
        if !crate::cache_crypto::is_encrypted_path(path) {
            return Ok(path.to_path_buf());
        }
        let runtime_dir = self
            .playground_root()
            .join(format!(".runtime-{}", std::process::id()));
        std::fs::create_dir_all(&runtime_dir)
            .map_err(|e| format!("Cannot create Playground runtime dir: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700)) {
                eprintln!("[playground] failed to set permissions on runtime dir {}: {e}", runtime_dir.display());
            }
        }
        let inner_ext = path
            .file_stem()
            .and_then(|s| Path::new(s).extension())
            .and_then(|e| e.to_str())
            .unwrap_or("mp4");
        let key = blake3::hash(path.to_string_lossy().as_bytes()).to_hex();
        let out_path = runtime_dir.join(format!("{}.{inner_ext}", &key[..24]));
        if out_path.is_file() && std::fs::metadata(&out_path).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(out_path);
        }
        let plain = crate::cache_crypto::read_cache_file_bytes(&self.app_data_dir, path)?;
        let tmp_path = runtime_dir.join(format!("{}.{}.tmp", &key[..24], Uuid::new_v4().simple()));
        std::fs::write(&tmp_path, &plain)
            .map_err(|e| format!("Failed writing Playground playback cache: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600)) {
                eprintln!("[playground] failed to set permissions on playback cache {}: {e}", tmp_path.display());
            }
        }
        std::fs::rename(&tmp_path, &out_path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_path);
            format!("Failed finalizing Playground playback cache: {e}")
        })?;
        Ok(out_path)
    }

    fn encrypt_clip(&self, plain_path: &Path) -> Result<(PathBuf, u64), String> {
        let plain_bytes = std::fs::read(plain_path)
            .map_err(|e| format!("Failed reading Playground clip for encryption: {e}"))?;
        let plain_len = plain_bytes.len() as u64;
        let mut enc_os = plain_path.as_os_str().to_os_string();
        enc_os.push(".msenc");
        let enc_path = PathBuf::from(enc_os);
        crate::cache_crypto::write_cache_file_atomic(
            &self.app_data_dir,
            &enc_path,
            &plain_bytes,
            true,
        )?;
        let _ = std::fs::remove_file(plain_path);
        Ok((enc_path, plain_len))
    }

    fn persist_session_snapshot(&self, sess: &PlaygroundSession) {
        let mut updated_list = {
            let Ok(mut guard) = self.sessions.lock() else {
                return;
            };
            guard.retain(|existing| {
                existing.session_id != sess.session_id && existing.source_path != sess.source_path
            });
            guard.insert(0, sess.clone());
            if guard.len() > RECENT_PLAYGROUND_SESSIONS.max(16) {
                guard.truncate(RECENT_PLAYGROUND_SESSIONS.max(16));
            }
            guard.clone()
        };
        for item in &mut updated_list {
            if item.session_id != sess.session_id {
                item.running = false;
            }
        }
        let root = self.playground_root();
        if let Err(e) = std::fs::create_dir_all(&root) {
            eprintln!("[playground] failed to create playground root {}: {e}", root.display());
        }
        if let Ok(json) = serde_json::to_vec(&updated_list) {
            let index_path = root.join("sessions.msenc");
            let _ = crate::cache_crypto::write_cache_file_atomic(
                &self.app_data_dir,
                &index_path,
                &json,
                true,
            );
        }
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
            if let Err(e) = std::fs::remove_dir_all(&root) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("[playground] failed to clear playground root {}: {e}", root.display());
                }
            }
        }
        if let Ok(mut st) = self.session.lock() {
            *st = None;
        }
        if let Ok(mut all) = self.sessions.lock() {
            all.clear();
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
        let probe = ffprobe_opt
            .map(|fp| probe_file(fp, p).map_err(|err| format!("Cannot inspect {name}: {err}")))
            .transpose()?;
        let vstream = probe.as_ref().and_then(|pr| {
            pr.streams
                .iter()
                .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
        });
        if probe.is_some() && vstream.is_none() {
            return Err(format!(
                "No video stream found in {name}. Choose a video file."
            ));
        }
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
        if !req.batch_source_paths.is_empty() {
            let unique: HashSet<_> = req.batch_source_paths.iter().collect();
            if unique.len() != req.batch_source_paths.len() || !unique.contains(&req.source_path) {
                return Err("Playground needs distinct clips including the current source.".into());
            }
            if req.batch_source_paths.first() == Some(&req.source_path) {
                for path in &req.batch_source_paths {
                    if !Path::new(path).is_file() || std::fs::File::open(path).is_err() {
                        return Err(format!("Cannot read Playground source: {path}"));
                    }
                }
            }
        }
        let probe_res = ffprobe_opt
            .as_deref()
            .map(|fp| {
                probe_file(fp, &src_path)
                    .map_err(|err| format!("Cannot inspect {}: {err}", req.source_path))
            })
            .transpose()?;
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
        let selected = variants
            .first()
            .and_then(|v| v.recipe.compat_overrides.selected_video_stream);
        if variants
            .iter()
            .any(|v| v.recipe.compat_overrides.selected_video_stream != selected)
        {
            return Err("All variants must use the same source video stream.".into());
        }
        let vstream = probe_res.as_ref().and_then(|pr| {
            pr.streams.iter().find(|s| {
                s.codec_type == "video"
                    && s.disposition.attached_pic == 0
                    && selected.is_none_or(|i| i == s.index)
            })
        });
        if vstream.is_none() && (selected.is_some() || probe_res.is_some()) {
            return Err("This clip does not include the selected video stream.".into());
        }
        let video_map_spec = vstream
            .map(|s| format!("0:{}", s.index))
            .unwrap_or_else(|| "0:v:0".into());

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

        let retain_sessions = RECENT_PLAYGROUND_SESSIONS.max(req.batch_source_paths.len());
        let mgr = self.clone();
        let on_update = Arc::new(on_update);
        std::thread::spawn(move || {
            mgr.execute_run_worker(
                my_seq,
                session_id,
                ffmpeg_path,
                src_path,
                video_map_spec,
                probe_res,
                start_secs,
                sample_dur,
                total_dur,
                stop_flag,
                retain_sessions,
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
        video_map_spec: String,
        probe_res: Option<ProbeResult>,
        start_secs: f64,
        sample_dur: f64,
        total_dur: Option<f64>,
        stop_flag: Arc<AtomicBool>,
        retain_sessions: usize,
        on_update: Arc<dyn Fn(&PlaygroundSession) + Send + Sync>,
    ) {
        let session_dir = self.playground_root().join(&session_id);
        if let Err(e) = std::fs::create_dir_all(&session_dir) {
            eprintln!("[playground] failed to create session dir {}: {e}", session_dir.display());
        }
        prune_old_playground_sessions(&self.playground_root(), &session_id, retain_sessions);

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
                let (final_orig_path, final_orig_rel, orig_bytes) = match self.encrypt_clip(&orig_clip) {
                    Ok((enc_path, plain_len)) => (
                        enc_path.to_string_lossy().to_string(),
                        format!("{orig_rel}.msenc"),
                        Some(plain_len),
                    ),
                    Err(_) => (
                        orig_clip.to_string_lossy().to_string(),
                        orig_rel.clone(),
                        std::fs::metadata(&orig_clip).map(|m| m.len()).ok(),
                    ),
                };
                self.update_session_if_current(my_seq, &on_update, |sess| {
                    sess.original_sample_path = Some(final_orig_path);
                    sess.original_sample_rel_path = Some(final_orig_rel);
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
                    sess.error = if was_canceled {
                        None
                    } else {
                        Some(err.clone())
                    };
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
                    v.progress_pct = Some(0.0);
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
            let mgr_prog = self.clone();
            let on_upd_prog = on_update.clone();
            let res = run_cancellable_ffmpeg_with_progress(
                &ffmpeg_path,
                &enc_args,
                &stop_flag,
                sample_dur,
                Some(Box::new(move |pct| {
                    mgr_prog.update_session_if_current(my_seq, &on_upd_prog, |sess| {
                        if let Some(v) = sess.variants.get_mut(idx) {
                            if v.status == PlaygroundVariantStatus::Encoding {
                                v.progress_pct = Some(pct);
                            }
                        }
                    });
                })),
            );
            let elapsed_secs = t0.elapsed().as_secs_f64();

            match res {
                Ok(()) => {
                    let measured_bytes = std::fs::metadata(&out_clip).map(|m| m.len()).ok();
                    let mut play_enc_rel: Option<String> = None;
                    if variant_snapshot.recipe.container == ContainerFormat::Mkv {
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
                            play_enc_rel = match self.encrypt_clip(&play_clip) {
                                Ok(_) => Some(format!("{play_rel}.msenc")),
                                Err(_) => Some(play_rel),
                            };
                        }
                    }
                    let (final_out_path, final_out_rel) = match self.encrypt_clip(&out_clip) {
                        Ok((enc_path, _)) => (
                            enc_path.to_string_lossy().to_string(),
                            format!("{out_rel}.msenc"),
                        ),
                        Err(_) => (out_clip.to_string_lossy().to_string(), out_rel.clone()),
                    };
                    let playback_rel = play_enc_rel.or_else(|| Some(final_out_rel.clone()));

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
                            v.progress_pct = Some(100.0);
                            v.output_path = Some(final_out_path);
                            v.output_rel_path = Some(final_out_rel);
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
                            v.progress_pct = None;
                            v.elapsed_secs = Some(elapsed_secs);
                            v.error = if was_canceled {
                                None
                            } else {
                                Some(err.clone())
                            };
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
            // A new clip may have replaced the session while this worker waited.
            if self.run_seq.load(Ordering::SeqCst) != expected_seq {
                return;
            }
            let Some(ref mut sess) = *guard else {
                return;
            };
            mutate(sess);
            sess.clone()
        };
        if snapshot.original_sample_path.is_some() || !snapshot.running {
            self.persist_session_snapshot(&snapshot);
        }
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

    if recipe.tolerant_decode {
        // Keep this diagnostic sample non-destructive. Do not promote a
        // preview to a verified library output or relax the error-rate limit.
        args.splice(
            4..4,
            [
                "-err_detect".into(),
                "ignore_err".into(),
                "-fflags".into(),
                "+genpts".into(),
            ],
        );
    }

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
            p.streams.iter().find(|s| {
                s.codec_type == "video"
                    && s.disposition.attached_pic == 0
                    && recipe
                        .compat_overrides
                        .selected_video_stream
                        .is_none_or(|i| i == s.index)
            })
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
        args.push(
            if recipe.tolerant_decode {
                "vfr"
            } else {
                "passthrough"
            }
            .to_string(),
        );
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
    run_cancellable_ffmpeg_with_progress(ffmpeg_path, args, stop_flag, 0.0, None)
}

fn run_cancellable_ffmpeg_with_progress(
    ffmpeg_path: &Path,
    args: &[String],
    stop_flag: &AtomicBool,
    target_dur_secs: f64,
    on_progress: Option<Box<dyn Fn(f64) + Send>>,
) -> Result<(), String> {
    if stop_flag.load(Ordering::SeqCst) {
        return Err("Canceled".to_string());
    }
    let track_progress = target_dur_secs > 0.05 && on_progress.is_some();
    let mut cmd = Command::new(ffmpeg_path);
    if track_progress {
        cmd.args(["-progress", "pipe:1", "-nostats"]);
    }
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(if track_progress {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped());
    apply_no_window(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed launching FFmpeg: {e}"))?;

    let stdout_handle = if track_progress {
        match (child.stdout.take(), on_progress) {
            (Some(so), Some(cb)) => Some(std::thread::spawn(move || {
                use std::io::{BufRead, BufReader};
                let reader = BufReader::new(so);
                let mut last_emit = Instant::now();
                let mut last_pct: f64 = -1.0;
                for line in reader.lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    let secs_opt = if let Some(rest) = trimmed.strip_prefix("out_time_us=") {
                        rest.parse::<i64>()
                            .ok()
                            .filter(|&us| us >= 0)
                            .map(|us| us as f64 / 1_000_000.0)
                    } else if let Some(rest) = trimmed.strip_prefix("out_time_ms=") {
                        rest.parse::<i64>()
                            .ok()
                            .filter(|&us| us >= 0)
                            .map(|us| us as f64 / 1_000_000.0)
                    } else {
                        None
                    };
                    if let Some(secs) = secs_opt {
                        let pct = ((secs / target_dur_secs) * 100.0).clamp(0.0, 99.0);
                        if (pct - last_pct).abs() >= 1.0
                            && last_emit.elapsed() >= Duration::from_millis(120)
                        {
                            last_pct = pct;
                            last_emit = Instant::now();
                            cb(pct);
                        }
                    }
                }
            })),
            _ => None,
        }
    } else {
        None
    };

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
                    if let Some(h) = stdout_handle {
                        let _ = h.join();
                    }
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
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(format!("Failed waiting for FFmpeg: {e}"));
            }
        }
    };

    if let Some(h) = stdout_handle {
        let _ = h.join();
    }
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

fn cleanup_stale_runtime_dirs(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let my_dir = format!(".runtime-{}", std::process::id());
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with(".runtime-") && name != my_dir {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

fn load_persisted_sessions(app_data_dir: &Path, root: &Path) -> Vec<PlaygroundSession> {
    let index_path = root.join("sessions.msenc");
    if !index_path.is_file() {
        return Vec::new();
    }
    let Ok(bytes) = crate::cache_crypto::read_cache_file_bytes(app_data_dir, &index_path) else {
        return Vec::new();
    };
    let Ok(mut sessions) = serde_json::from_slice::<Vec<PlaygroundSession>>(&bytes) else {
        return Vec::new();
    };
    for sess in &mut sessions {
        sess.running = false;
        if let Some(ref orig) = sess.original_sample_path {
            if !Path::new(orig).is_file() {
                sess.original_sample_path = None;
                sess.original_sample_rel_path = None;
            }
        }
        for v in &mut sess.variants {
            match v.status {
                PlaygroundVariantStatus::Queued | PlaygroundVariantStatus::Encoding => {
                    v.status = PlaygroundVariantStatus::Canceled;
                }
                PlaygroundVariantStatus::Ready => {
                    if !v.output_path.as_deref().is_some_and(|p| Path::new(p).is_file()) {
                        v.status = PlaygroundVariantStatus::Failed;
                        v.output_path = None;
                        v.output_rel_path = None;
                        v.playback_rel_path = None;
                        v.error = Some("Cached output missing.".to_string());
                    }
                }
                _ => {}
            }
        }
        sess.completed_count = sess
            .variants
            .iter()
            .filter(|v| v.status == PlaygroundVariantStatus::Ready)
            .count();
        if sess.completed_count > 0 && sess.status_message.ends_with('…') {
            sess.status_message = format!(
                "Restored from encrypted scratchpad ({}/{} ready).",
                sess.completed_count, sess.total_count
            );
        }
    }
    sessions.retain(|s| s.original_sample_path.is_some() || s.completed_count > 0);
    sessions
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
        if name == keep_id || name.starts_with('.') {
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
            extra_axes: vec![],
            codec_matrices: Vec::new(),
            batch_source_paths: vec![],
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
            extra_axes: vec![],
            codec_matrices: Vec::new(),
            batch_source_paths: vec![],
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
    fn quality_matrix_uses_the_selected_encoders_and_exact_crf_arguments() {
        let request = |hevc_values: &[&str], av1_values: &[&str]| {
            let matrix = |codec: VideoCodec, values: &[&str]| {
                let mut recipe = EncodeRecipe::archive_balanced_default();
                recipe.codec = codec;
                recipe.crf = codec.playground_quality().0;
                recipe.effort = if codec == VideoCodec::Hevc { "slow" } else { "5" }.into();
                PlaygroundCodecMatrix {
                    base_recipe: recipe, fixed: Vec::new(),
                    axes: vec![PlaygroundAxis {
                        kind: PlaygroundAxisKind::Crf,
                        values: values.iter().map(|value| (*value).into()).collect(),
                    }],
                }
            };
            PlaygroundRunRequest {
                source_path: "/tmp/quality-demo.mp4".into(), extra_axes: Vec::new(),
                codec_matrices: vec![matrix(VideoCodec::Hevc, hevc_values), matrix(VideoCodec::Av1, av1_values)],
                batch_source_paths: Vec::new(), start_secs: None, duration_secs: None,
                mode: PlaygroundRunMode::Matrix, base_recipe: EncodeRecipe::archive_balanced_default(),
                presets: Vec::new(), axis_a: None, axis_b: None,
            }
        };
        let variants = expand_playground_variants(&request(&["0", "20", "51"], &["24", "27", "63"])).unwrap();
        let expected = [
            ("libx265", 0), ("libx265", 20), ("libx265", 51),
            ("libsvtav1", 24), ("libsvtav1", 27), ("libsvtav1", 63),
        ];
        assert_eq!(variants.len(), expected.len());
        for (variant, (encoder, crf)) in variants.iter().zip(expected) {
            assert_eq!(variant.recipe.crf, crf);
            // Preview and Playground share the same planner used for FFmpeg execution.
            let command = crate::planner::build_recipe_preview_command(&variant.recipe, None, None, None);
            assert!(command.contains(&format!("-c:v:0 {encoder} ")), "{command}");
            assert!(command.split_whitespace().collect::<Vec<_>>().windows(2)
                .any(|pair| pair[0] == "-crf:v:0" && pair[1] == crf.to_string()), "{command}");
        }
        assert!(expand_playground_variants(&request(&["52"], &["27"])).unwrap_err().contains("0–51"));
        assert!(expand_playground_variants(&request(&["20"], &["64"])).unwrap_err().contains("1–63"));
        assert!(expand_playground_variants(&request(&["20"], &["0"])).unwrap_err().contains("1–63"));
    }

    #[test]
    fn codec_axis_preserves_explicit_crf_and_uses_matching_effort() {
        let req = PlaygroundRunRequest {
            source_path: "/tmp/clip.mp4".to_string(),
            extra_axes: vec![],
            codec_matrices: Vec::new(),
            batch_source_paths: vec![],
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
    #[ignore = "requires local FFmpeg with libx265; synthetic clips only"]
    fn playground_real_sweep_finishes_twenty_four_and_can_stop() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("synthetic.mp4");
        let (ffmpeg, ffprobe) = crate::tools::find_tool_pair(None, None, None).unwrap();
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i",
                   "testsrc2=size=96x64:rate=8:duration=1", "-c:v", "mpeg4"])
            .arg(&source).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        let original = std::fs::read(&source).unwrap();
        let mut request = experiment();
        request.source_path = source.to_string_lossy().into_owned();
        request.batch_source_paths.clear();
        request.start_secs = Some(0.0);
        request.base_recipe.effort = "fast".into();
        request.base_recipe.custom_flags = None;
        request.axis_a.as_mut().unwrap().values = (16..40).map(|value| value.to_string()).collect();
        request.axis_b = None;
        request.extra_axes.clear();
        let manager = PlaygroundManager::new(dir.path().join("cache"));
        for stop in [false, true] {
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = manager.clone();
            let run = manager.start_run(ffmpeg.clone(), Some(ffprobe.clone()), request.clone(), move |session| {
                if stop && session.completed_count == 2 && session.running {
                    worker.cancel_run();
                }
                if !session.running {
                    let _ = tx.send(session.clone());
                }
            }).unwrap();
            assert_eq!(run.total_count, 24);
            let final_session = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
            assert_eq!(final_session.canceled, stop);
            assert_eq!(final_session.completed_count, if stop { 2 } else { 24 });
            assert!(final_session.error.is_none(), "{:?}", final_session.error);
            if stop {
                assert!(final_session.variants[2..].iter().all(|v| v.status == PlaygroundVariantStatus::Canceled));
            } else {
                assert!(final_session.variants.iter().all(|v| {
                    v.status == PlaygroundVariantStatus::Ready
                        && v.output_path.as_ref().is_some_and(|path| Path::new(path).is_file())
                }));
            }
        }
        assert_eq!(std::fs::read(source).unwrap(), original);
    }

    #[test]
    #[ignore = "requires local FFmpeg with libx265 and libsvtav1; synthetic clips only"]
    fn playground_real_explicit_settings_use_hevc_and_av1() {
        let dir = tempfile::tempdir().unwrap();
        let (ffmpeg, ffprobe) = crate::tools::find_tool_pair(None, None, None).unwrap();
        let source = dir.path().join("first.mp4");
        let status = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i",
                   "testsrc2=size=192x128:rate=12:duration=1", "-c:v", "mpeg4"])
            .arg(&source).status().unwrap();
        assert!(status.success());
        let second = dir.path().join("second.mp4");
        std::fs::copy(&source, &second).unwrap();
        let original = std::fs::read(&source).unwrap();
        let mut req = experiment();
        req.axis_a = None;
        req.axis_b = None;
        req.extra_axes.clear();
        req.start_secs = Some(0.0);
        req.batch_source_paths = [&source, &second].map(|p| p.to_string_lossy().into_owned()).into();
        let axis = |kind, vals: &[&str]| PlaygroundAxis { kind, values: vals.iter().map(|s| s.to_string()).collect() };
        let mut hevc = req.base_recipe.clone();
        hevc.custom_flags = None;
        hevc.preset_name = Some("Synthetic archive preset".into());
        let mut av1 = hevc.clone();
        av1.codec = VideoCodec::Av1;
        av1.effort = "8".into();
        req.codec_matrices = vec![
            PlaygroundCodecMatrix {
                base_recipe: hevc,
                fixed: vec![],
                axes: vec![
                    axis(PlaygroundAxisKind::Crf, &["20", "28"]),
                    axis(PlaygroundAxisKind::Effort, &["fast"]),
                    axis(PlaygroundAxisKind::TenBit, &["8", "10"]),
                ],
            },
            PlaygroundCodecMatrix {
                base_recipe: av1,
                fixed: vec![PlaygroundFixedSetting { kind: PlaygroundAxisKind::Crf, value: "36".into() }],
                axes: vec![axis(PlaygroundAxisKind::Effort, &["7", "8"])],
            },
        ];
        let manager = PlaygroundManager::new(dir.path().join("cache"));
        for path in req.batch_source_paths.clone() {
            req.source_path = path.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            manager.start_run(ffmpeg.clone(), Some(ffprobe.clone()), req.clone(), move |session| {
                if !session.running { let _ = tx.send(session.clone()); }
            }).unwrap();
            let finished = rx.recv_timeout(std::time::Duration::from_secs(90)).unwrap();
            assert_eq!(finished.source_path, path);
            assert_eq!(finished.completed_count, 6, "{:?}", finished.variants.iter().filter_map(|v| v.error.as_deref()).collect::<Vec<_>>());
            for (i, variant) in finished.variants.iter().enumerate() {
                let playback = manager.resolve_playback_path(Path::new(variant.output_path.as_ref().unwrap())).unwrap();
                let media = probe_file(&ffprobe, &playback).unwrap();
                let v = media.streams.iter().find(|s| s.codec_type == "video").unwrap();
                assert_eq!(v.codec_name, if i < 4 { "hevc" } else { "av1" });
                assert_eq!(variant.recipe.preset_name.as_deref(), Some("Synthetic archive preset"));
                if i >= 4 { assert_eq!(variant.recipe.crf, 36); }
            }
        }
        assert_eq!(std::fs::read(source).unwrap(), original);
        assert_eq!(std::fs::read(second).unwrap(), original);
    }

    fn experiment() -> PlaygroundRunRequest {
        let mut base = EncodeRecipe::archive_balanced_default();
        base.preset_name = Some("My archived film".into());
        base.container = ContainerFormat::Mkv;
        base.max_height = Some(720);
        base.ten_bit = true;
        base.custom_flags = Some("-metadata title=sample".into());
        base.effort = "fast".into();
        PlaygroundRunRequest {
            source_path: "one.mp4".into(),
            codec_matrices: Vec::new(),
            batch_source_paths: vec!["one.mp4".into(), "two.mp4".into()],
            start_secs: Some(1.25),
            duration_secs: Some(4.0),
            mode: PlaygroundRunMode::Matrix,
            base_recipe: base,
            presets: vec![],
            axis_a: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::Crf,
                values: vec!["18".into(), "22".into(), "24".into()],
            }),
            axis_b: Some(PlaygroundAxis {
                kind: PlaygroundAxisKind::HevcAq,
                values: vec!["1".into(), "3".into()],
            }),
            extra_axes: vec![PlaygroundAxis {
                kind: PlaygroundAxisKind::HevcDenoise,
                values: vec!["0".into(), "150".into()],
            }],
        }
    }

    #[test]
    fn explicit_matrix_uses_each_encoders_fixed_and_swept_values() {
        let mut req = experiment();
        req.axis_a = None;
        req.axis_b = None;
        req.extra_axes.clear();
        let mut hevc = req.base_recipe.clone();
        hevc.crf = 24;
        hevc.effort = "slow".into();
        let mut av1 = hevc.clone();
        av1.codec = VideoCodec::Av1;
        av1.crf = 34;
        av1.effort = "7".into();
        let axis = |kind, values: &[&str]| PlaygroundAxis {
            kind, values: values.iter().map(|v| v.to_string()).collect(),
        };
        req.codec_matrices = vec![
            PlaygroundCodecMatrix {
                base_recipe: hevc,
                fixed: vec![PlaygroundFixedSetting { kind: PlaygroundAxisKind::Crf, value: "25".into() }],
                axes: vec![
                    axis(PlaygroundAxisKind::Effort, &["fast", "slow"]),
                    axis(PlaygroundAxisKind::HevcAq, &["1", "2", "3"]),
                    axis(PlaygroundAxisKind::TenBit, &["8", "10"]),
                    axis(PlaygroundAxisKind::Container, &["mkv", "mp4"]),
                    axis(PlaygroundAxisKind::MaxHeight, &["480", "720"]),
                ],
            },
            PlaygroundCodecMatrix {
                base_recipe: av1,
                fixed: Vec::new(),
                axes: vec![axis(PlaygroundAxisKind::Crf, &["32", "34", "36"])],
            },
        ];
        let variants = expand_playground_variants(&req).unwrap();
        assert_eq!(variants.len(), 51);
        assert!(variants[..48].iter().all(|v| v.recipe.crf == 25 && v.recipe.codec == VideoCodec::Hevc));
        assert!(variants[48..].iter().all(|v| v.recipe.effort == "7" && v.recipe.codec == VideoCodec::Av1));
        assert_eq!(variants[50].id, "v-50");
        assert_eq!(variants[50].recipe.crf, 36);
        assert_eq!(variants[50].recipe.preset_name, req.base_recipe.preset_name);
        req.codec_matrices[1].axes.push(axis(PlaygroundAxisKind::Effort, &["slow"]));
        assert!(expand_playground_variants(&req).unwrap_err().contains("AV1"));
        req.codec_matrices[1].axes.clear();
        assert_eq!(expand_playground_variants(&req).unwrap().len(), 49);
        req.codec_matrices[0].axes.push(axis(PlaygroundAxisKind::Crf, &["18"]));
        assert!(expand_playground_variants(&req).unwrap_err().contains("either Fixed or Parameterized"));
    }

    #[test]
    fn three_axes_keep_saved_recipe_and_emit_the_exact_encoder_parameters() {
        let request = experiment();
        let variants = expand_playground_variants(&request).unwrap();
        assert_eq!(variants.len(), 12);
        let last = variants.last().unwrap();
        assert_eq!(last.label, "CRF 24 × AQ 3 × NR 150");
        let recipe = &last.recipe;
        assert_eq!(recipe.preset_name, request.base_recipe.preset_name);
        assert_eq!(recipe.max_height, Some(720));
        assert_eq!(recipe.container, ContainerFormat::Mkv);
        assert!(recipe.ten_bit);
        assert_eq!(recipe.effort, "fast");
        let args = build_playground_encode_args(
            Path::new("one.mp4"),
            None,
            "0:v:0",
            recipe,
            1.25,
            4.,
            Path::new("out.mkv"),
        );
        for pair in [
            ["-preset:v:0", "fast"],
            ["-crf:v:0", "24"],
            ["-c:v:0", "libx265"],
            ["-x265-params", "aq-mode=3:nr-inter=150:nr-intra=150"],
            ["-metadata", "title=sample"],
            ["-pix_fmt:v:0", "yuv420p10le"],
        ] {
            assert!(args.windows(2).any(|w| w == pair), "{pair:?}: {args:?}");
        }
    }

    #[test]
    fn codec_applies_before_all_axes_and_rejects_ignored_or_out_of_range_controls() {
        let mut req = experiment();
        req.axis_a.as_mut().unwrap().kind = PlaygroundAxisKind::FilmGrain;
        req.axis_b = Some(PlaygroundAxis {
            kind: PlaygroundAxisKind::GrainDenoise,
            values: vec!["off".into(), "on".into()],
        });
        req.extra_axes = vec![
            PlaygroundAxis {
                kind: PlaygroundAxisKind::Codec,
                values: vec!["av1".into()],
            },
            PlaygroundAxis {
                kind: PlaygroundAxisKind::Effort,
                values: vec!["8".into(), "6".into()],
            },
        ];
        let variants = expand_playground_variants(&req).unwrap();
        assert_eq!(variants.len(), 12);
        let v = &variants[0];
        assert_eq!(v.recipe.codec, VideoCodec::Av1);
        let args = build_playground_encode_args(
            Path::new("in"),
            None,
            "0:v:0",
            &v.recipe,
            0.,
            3.,
            Path::new("out"),
        );
        for pair in [
            ["-preset:v:0", "8"],
            ["-c:v:0", "libsvtav1"],
            ["-svtav1-params", "film-grain=18:film-grain-denoise=0"],
        ] {
            assert!(args.windows(2).any(|w| w == pair), "{args:?}");
        }
        req.extra_axes[0].values = vec!["hevc".into()];
        assert!(expand_playground_variants(&req)
            .unwrap_err()
            .contains("requires AV1"));
        req.extra_axes[0].values = vec!["av1".into()];
        req.axis_a.as_mut().unwrap().values = vec!["0".into()];
        assert!(expand_playground_variants(&req)
            .unwrap_err()
            .contains("nonzero"));
        req.axis_a.as_mut().unwrap().values = vec!["90".into()];
        assert!(expand_playground_variants(&req)
            .unwrap_err()
            .contains("0–50"));
        req.axis_a.as_mut().unwrap().values = vec!["8".into()];
        req.extra_axes[1].values = vec!["slow".into()];
        assert!(expand_playground_variants(&req)
            .unwrap_err()
            .contains("effort"));
    }

    #[test]
    fn legacy_two_axis_wire_payload_keeps_single_clip_behavior() {
        let mut request = experiment();
        request.extra_axes.clear();
        let mut wire = serde_json::to_value(&request).unwrap();
        wire.as_object_mut().unwrap().remove("extra_axes");
        wire.as_object_mut().unwrap().remove("batch_source_paths");
        let restored: PlaygroundRunRequest = serde_json::from_value(wire).unwrap();
        assert!(restored.extra_axes.is_empty() && restored.batch_source_paths.is_empty());
        assert_eq!(expand_playground_variants(&restored).unwrap().len(), 6);
    }

    #[test]
    fn rejects_conflicting_axes_and_custom_flags_before_execution() {
        let mut req = experiment();
        req.extra_axes[0].kind = PlaygroundAxisKind::Crf;
        assert!(expand_playground_variants(&req)
            .unwrap_err()
            .contains("already selected"));
        req.extra_axes.clear();
        req.base_recipe.custom_flags = Some("-crf:v:0 45".into());
        assert!(expand_playground_variants(&req)
            .unwrap_err()
            .contains("can override"));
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
            extra_axes: vec![],
            codec_matrices: Vec::new(),
            batch_source_paths: vec![],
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

    #[test]
    fn encrypted_scratchpad_persists_and_reloads_across_restart() {
        let dir = tempfile::tempdir().unwrap();
        let app_data_dir = dir.path().to_path_buf();
        let preview_dir = app_data_dir.join("previews");
        let mgr = PlaygroundManager::new_with_app_data_dir(preview_dir.clone(), app_data_dir.clone());
        let sess_dir = mgr.playground_root().join("sess123");
        std::fs::create_dir_all(&sess_dir).unwrap();

        let plain_orig = sess_dir.join("original_sample.mp4");
        std::fs::write(&plain_orig, b"\x00\x00\x00\x18ftypmp42sample-orig").unwrap();
        let (enc_orig, orig_len) = mgr.encrypt_clip(&plain_orig).unwrap();
        assert!(!plain_orig.exists(), "plaintext clip must be removed after encryption");
        assert!(crate::cache_crypto::is_encrypted_path(&enc_orig));
        assert_eq!(orig_len, 23);

        let plain_var = sess_dir.join("variant_0.mp4");
        std::fs::write(&plain_var, b"\x00\x00\x00\x18ftypmp42sample-var0").unwrap();
        let (enc_var, var_len) = mgr.encrypt_clip(&plain_var).unwrap();
        assert!(!plain_var.exists());
        assert!(crate::cache_crypto::is_encrypted_path(&enc_var));

        let mut variant = queued_variant(0, EncodeRecipe::archive_balanced_default(), vec!["CRF 20".into()]);
        variant.status = PlaygroundVariantStatus::Ready;
        variant.output_path = Some(enc_var.to_string_lossy().to_string());
        variant.output_rel_path = Some("playground/sess123/variant_0.mp4.msenc".into());
        variant.playback_rel_path = Some("playground/sess123/variant_0.mp4.msenc".into());
        variant.measured_bytes = Some(var_len);

        let sess = PlaygroundSession {
            session_id: "sess123".into(),
            source_path: "/tmp/demo.mp4".into(),
            source_name: "demo.mp4".into(),
            source_bytes: 1000,
            duration_secs: 10.0,
            original_sample_path: Some(enc_orig.to_string_lossy().to_string()),
            original_sample_rel_path: Some("playground/sess123/original_sample.mp4.msenc".into()),
            original_sample_bytes: Some(orig_len),
            running: true,
            completed_count: 1,
            total_count: 1,
            status_message: "Encoding…".into(),
            variants: vec![variant],
            ..Default::default()
        };
        mgr.persist_session_snapshot(&sess);

        // Simulate app restart with a fresh PlaygroundManager
        let reloaded = PlaygroundManager::new_with_app_data_dir(preview_dir, app_data_dir);
        let list = reloaded.list_sessions();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].session_id, "sess123");
        assert!(!list[0].running, "reloaded session must not be marked running");
        assert_eq!(list[0].completed_count, 1);

        // Verify on-demand decryption for native playback
        let playback = reloaded.resolve_playback_path(&enc_var).unwrap();
        assert_eq!(std::fs::read(&playback).unwrap(), b"\x00\x00\x00\x18ftypmp42sample-var0");

        // Verify clear_cache wipes everything
        reloaded.clear_cache().unwrap();
        assert!(reloaded.list_sessions().is_empty());
        assert!(!enc_var.exists());
    }
}
