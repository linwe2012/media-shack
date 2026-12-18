//! Fast, mostly-lossless video editing operations for the Edit workspace:
//! - Multi-clip Merge (with first-class `.m2ts`/`.mts`/`.ts` stream-level and demuxer concat)
//! - Rotate / Flip (instant lossless metadata rotation or pixel-baked re-encode)

use crate::models::{ContainerFormat, ProbeResult, ProcessPriority, VideoTransform};
use crate::planner::{is_blocked_input_path, probe_file, sanitize_path_segment};
use crate::platform::spawn_supervised_ffmpeg;
use crate::runner::{drain_lossy_lines, summarize_ffmpeg_error};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub use crate::hls_ops::{
    build_hls_ffmpeg_argv, default_hls_output_path, inspect_hls_input, is_m3u8_path,
    run_hls_merge_operation, HlsInspection, HlsMergeRequest, HlsMissingGap, HlsPlaylistCandidate,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMode {
    /// Picks `SeamlessTs` when all inputs are `.m2ts`/`.mts`/`.ts` and `add_chapters` is false,
    /// otherwise `StandardConcat`.
    #[default]
    Auto,
    /// Uses FFmpeg `concat:file1|file2|...` stream-level protocol (ideal for FAT32-split AVCHD
    /// `.m2ts`/`.mts` and continuous `.ts` recordings).
    SeamlessTs,
    /// Uses FFmpeg `-f concat -safe 0 -i <list>` demuxer (works across `.m2ts`, `.ts`, `.mp4`,
    /// `.mkv`, `.mov` and supports auto-generated chapter markers at clip boundaries).
    StandardConcat,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RotateMode {
    /// Instant `-c copy` display-matrix rotation (zero quality loss).
    /// Note: `.m2ts`/`.mts`/`.ts` containers cannot store display-matrix rotation and are
    /// automatically remuxed into the selected `.mkv`/`.mp4` container.
    #[default]
    LosslessMetadata,
    /// Transposes pixels via FFmpeg video filter and re-encodes with `libx265`.
    BakePixels,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeClipInspection {
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub duration_secs: Option<f64>,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<String>,
    pub pix_fmt: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<u32>,
    pub audio_sample_rate: Option<u32>,
    pub has_subtitle: bool,
    pub is_mpeg_ts: bool,
    pub compatible: bool,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergePreflightReport {
    pub clips: Vec<MergeClipInspection>,
    pub all_compatible: bool,
    pub all_mpeg_ts: bool,
    pub recommended_mode: MergeMode,
    pub recommended_container: ContainerFormat,
    pub suggested_output_path: String,
    pub total_duration_secs: f64,
    pub total_bytes: u64,
    pub warnings: Vec<String>,
    pub blocking_errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeRequest {
    pub queue_id: String,
    pub input_paths: Vec<String>,
    pub output_path: Option<String>,
    #[serde(default = "default_mkv")]
    pub container: ContainerFormat,
    #[serde(default)]
    pub mode: MergeMode,
    #[serde(default = "default_true")]
    pub add_chapters: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RotateRequest {
    pub queue_id: String,
    pub input_path: String,
    pub output_path: Option<String>,
    pub transform: VideoTransform,
    #[serde(default)]
    pub mode: RotateMode,
    #[serde(default = "default_mkv")]
    pub container: ContainerFormat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChapterMarker {
    pub start_secs: f64,
    #[serde(default)]
    pub end_secs: Option<f64>,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoChaptersInspection {
    pub path: String,
    pub file_name: String,
    pub container: Option<String>,
    pub duration_secs: Option<f64>,
    pub is_mpeg_ts: bool,
    pub recommended_container: ContainerFormat,
    pub suggested_output_path: String,
    pub chapters: Vec<ChapterMarker>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChaptersRequest {
    pub queue_id: String,
    pub input_path: String,
    pub output_path: Option<String>,
    #[serde(default = "default_mkv")]
    pub container: ContainerFormat,
    pub chapters: Vec<ChapterMarker>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoOpProgress {
    pub op_id: String,
    pub queue_id: String,
    pub kind: String,
    pub stage: String,
    pub percent: f64,
    pub out_time_secs: f64,
    pub total_duration_secs: Option<f64>,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoOpResult {
    pub op_id: String,
    pub kind: String,
    pub output_path: String,
    pub output_bytes: u64,
    pub duration_secs: Option<f64>,
    pub elapsed_secs: f64,
    pub warnings: Vec<String>,
}

fn default_mkv() -> ContainerFormat {
    ContainerFormat::Mkv
}

fn default_true() -> bool {
    true
}

pub fn is_mpeg_ts_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "m2ts" | "mts" | "ts"))
        .unwrap_or(false)
}

/// Natural sort key that orders `00002.MTS` before `00010.MTS` and `clip2.ts` before `clip10.ts`.
pub fn natural_sort_key(s: &str) -> Vec<(bool, u64, String)> {
    let mut parts = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            let mut num_str = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_ascii_digit() {
                    num_str.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            let num = num_str.parse::<u64>().unwrap_or(u64::MAX);
            parts.push((true, num, num_str));
        } else {
            let mut text = String::new();
            while let Some(&ch) = chars.peek() {
                if !ch.is_ascii_digit() {
                    text.push(ch.to_ascii_lowercase());
                    chars.next();
                } else {
                    break;
                }
            }
            parts.push((false, 0, text));
        }
    }
    parts
}

pub fn sort_paths_naturally(paths: &[String]) -> Vec<String> {
    let mut out = paths.to_vec();
    out.sort_by(|a, b| {
        let a_name = Path::new(a)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| a.clone());
        let b_name = Path::new(b)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| b.clone());
        natural_sort_key(&a_name)
            .cmp(&natural_sort_key(&b_name))
            .then_with(|| a.cmp(b))
    });
    out
}

pub fn default_merge_output_path(input_paths: &[String], container: ContainerFormat) -> String {
    let Some(first) = input_paths.first() else {
        return format!("merged.{}", container.ext());
    };
    let first_path = Path::new(first);
    let parent = first_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let raw_stem = first_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "video".to_string());
    let safe_stem = sanitize_path_segment(&raw_stem);
    let ext = container.ext();
    let count = input_paths.len();
    for n in 0u32..1000 {
        let file_name = if n == 0 {
            format!("{safe_stem}.merged-{count}clips.{ext}")
        } else {
            format!("{safe_stem}.merged-{count}clips ({n}).{ext}")
        };
        let candidate = parent.join(file_name);
        if !candidate.exists() {
            return candidate.to_string_lossy().to_string();
        }
    }
    parent
        .join(format!("{safe_stem}.merged.{}.{ext}", Uuid::new_v4()))
        .to_string_lossy()
        .to_string()
}

pub fn default_rotate_output_path(
    input_path: &str,
    transform: VideoTransform,
    container: ContainerFormat,
) -> String {
    let src = Path::new(input_path);
    let parent = src
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let raw_stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "video".to_string());
    let safe_stem = sanitize_path_segment(&raw_stem);
    let tag = match transform {
        VideoTransform::Rotate90Cw => "rot90cw",
        VideoTransform::Rotate180 => "rot180",
        VideoTransform::Rotate90Ccw => "rot90ccw",
        VideoTransform::FlipHorizontal => "fliph",
        VideoTransform::FlipVertical => "flipv",
        VideoTransform::None => "edited",
    };
    let ext = container.ext();
    for n in 0u32..1000 {
        let file_name = if n == 0 {
            format!("{safe_stem}.{tag}.{ext}")
        } else {
            format!("{safe_stem}.{tag} ({n}).{ext}")
        };
        let candidate = parent.join(file_name);
        if !candidate.exists() {
            return candidate.to_string_lossy().to_string();
        }
    }
    parent
        .join(format!("{safe_stem}.{tag}.{}.{ext}", Uuid::new_v4()))
        .to_string_lossy()
        .to_string()
}

fn inspect_single_clip(ffprobe_path: &Path, path_str: &str) -> (MergeClipInspection, Option<ProbeResult>) {
    let p = Path::new(path_str);
    let file_name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path_str.to_string());
    let is_ts_ext = is_mpeg_ts_path(p);

    if let Some(blocked) = is_blocked_input_path(p) {
        return (
            MergeClipInspection {
                path: path_str.to_string(),
                file_name,
                size_bytes: 0,
                duration_secs: None,
                container: None,
                video_codec: None,
                width: None,
                height: None,
                fps: None,
                pix_fmt: None,
                audio_codec: None,
                audio_channels: None,
                audio_sample_rate: None,
                has_subtitle: false,
                is_mpeg_ts: is_ts_ext,
                compatible: false,
                warnings: Vec::new(),
                error: Some(blocked),
            },
            None,
        );
    }

    let size_bytes = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    match probe_file(ffprobe_path, p) {
        Ok(probe) => {
            let vid = probe
                .streams
                .iter()
                .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0);
            let aud = probe.streams.iter().find(|s| s.codec_type == "audio");
            let has_subtitle = probe.streams.iter().any(|s| s.codec_type == "subtitle");
            let fmt_lower = probe.format.format_name.to_ascii_lowercase();
            let is_mpeg_ts = is_ts_ext || fmt_lower.contains("mpegts");
            let err = if vid.is_none() {
                Some("No moving video stream found in this file.".to_string())
            } else {
                None
            };
            let insp = MergeClipInspection {
                path: path_str.to_string(),
                file_name,
                size_bytes: probe.format.size_bytes.unwrap_or(size_bytes),
                duration_secs: probe.format.duration_secs,
                container: Some(probe.format.format_name.clone()),
                video_codec: vid.map(|v| v.codec_name.clone()),
                width: vid.and_then(|v| v.width),
                height: vid.and_then(|v| v.height),
                fps: vid.and_then(|v| v.avg_frame_rate.clone().or_else(|| v.r_frame_rate.clone())),
                pix_fmt: vid.and_then(|v| v.pix_fmt.clone()),
                audio_codec: aud.map(|a| a.codec_name.clone()),
                audio_channels: aud.and_then(|a| a.channels),
                audio_sample_rate: aud.and_then(|a| a.sample_rate),
                has_subtitle,
                is_mpeg_ts,
                compatible: err.is_none(),
                warnings: Vec::new(),
                error: err,
            };
            (insp, Some(probe))
        }
        Err(e) => (
            MergeClipInspection {
                path: path_str.to_string(),
                file_name,
                size_bytes,
                duration_secs: None,
                container: None,
                video_codec: None,
                width: None,
                height: None,
                fps: None,
                pix_fmt: None,
                audio_codec: None,
                audio_channels: None,
                audio_sample_rate: None,
                has_subtitle: false,
                is_mpeg_ts: is_ts_ext,
                compatible: false,
                warnings: Vec::new(),
                error: Some(e),
            },
            None,
        ),
    }
}

/// Probe all selected clips and check whether they can be merged losslessly (`-c copy`).
pub fn analyze_merge_inputs(ffprobe_path: &Path, input_paths: &[String]) -> MergePreflightReport {
    let mut clips = Vec::with_capacity(input_paths.len());
    let mut warnings = Vec::new();
    let mut blocking_errors = Vec::new();

    if input_paths.len() < 2 {
        blocking_errors.push("Select at least 2 video files to merge.".to_string());
    }

    for p in input_paths {
        let (insp, _) = inspect_single_clip(ffprobe_path, p);
        if let Some(ref e) = insp.error {
            blocking_errors.push(format!("{}: {}", insp.file_name, e));
        }
        clips.push(insp);
    }

    let first_ok = clips.iter().find(|c| c.error.is_none()).cloned();
    let mut has_mismatch = false;

    if let Some(ref base) = first_ok {
        for clip in &mut clips {
            if clip.error.is_some() {
                continue;
            }
            if clip.video_codec != base.video_codec {
                clip.compatible = false;
                has_mismatch = true;
                clip.warnings.push(format!(
                    "Video codec mismatch ({} vs {})",
                    clip.video_codec.as_deref().unwrap_or("?"),
                    base.video_codec.as_deref().unwrap_or("?")
                ));
            }
            if clip.width != base.width || clip.height != base.height {
                clip.compatible = false;
                has_mismatch = true;
                clip.warnings.push(format!(
                    "Resolution mismatch ({}x{} vs {}x{})",
                    clip.width.unwrap_or(0),
                    clip.height.unwrap_or(0),
                    base.width.unwrap_or(0),
                    base.height.unwrap_or(0)
                ));
            }
            if clip.audio_codec != base.audio_codec {
                clip.compatible = false;
                has_mismatch = true;
                clip.warnings.push(format!(
                    "Audio codec mismatch ({} vs {})",
                    clip.audio_codec.as_deref().unwrap_or("none"),
                    base.audio_codec.as_deref().unwrap_or("none")
                ));
            } else if clip.audio_channels != base.audio_channels
                || clip.audio_sample_rate != base.audio_sample_rate
            {
                clip.warnings.push(format!(
                    "Audio layout differs ({}ch {}Hz vs {}ch {}Hz)",
                    clip.audio_channels.unwrap_or(0),
                    clip.audio_sample_rate.unwrap_or(0),
                    base.audio_channels.unwrap_or(0),
                    base.audio_sample_rate.unwrap_or(0)
                ));
            }
        }
    }

    if has_mismatch {
        warnings.push(
            "Some clips have mismatched codecs or resolutions. Lossless stream copy may fail or produce playback glitches at splice points."
                .to_string(),
        );
    }

    let all_mpeg_ts = !clips.is_empty() && clips.iter().all(|c| c.is_mpeg_ts);
    let recommended_mode = if all_mpeg_ts {
        MergeMode::SeamlessTs
    } else {
        MergeMode::StandardConcat
    };
    let has_non_mp4_audio_or_subs = clips.iter().any(|c| {
        c.has_subtitle
            || c.audio_codec.as_deref().is_some_and(|a| {
                !matches!(
                    a.to_ascii_lowercase().as_str(),
                    "aac" | "ac3" | "eac3" | "mp3" | "mp2" | "alac" | "flac" | "opus"
                )
            })
    });
    let recommended_container = if all_mpeg_ts || has_non_mp4_audio_or_subs {
        ContainerFormat::Mkv
    } else {
        ContainerFormat::Mp4
    };

    if all_mpeg_ts {
        warnings.push(
            "MPEG-TS / M2TS detected: MKV is recommended to preserve AC-3/LPCM audio and PGS subtitles losslessly."
                .to_string(),
        );
    }

    let total_duration_secs: f64 = clips.iter().filter_map(|c| c.duration_secs).sum();
    let total_bytes: u64 = clips.iter().map(|c| c.size_bytes).sum();
    let all_compatible = blocking_errors.is_empty() && clips.iter().all(|c| c.compatible);
    let suggested_output_path = default_merge_output_path(input_paths, recommended_container);

    MergePreflightReport {
        clips,
        all_compatible,
        all_mpeg_ts,
        recommended_mode,
        recommended_container,
        suggested_output_path,
        total_duration_secs,
        total_bytes,
        warnings,
        blocking_errors,
    }
}

/// Escape a file path for FFmpeg's `-f concat` list file (`file '...'`).
pub fn escape_concat_list_path(path: &str) -> String {
    path.replace('\'', "'\\''")
}

/// Build an FFMETADATA1 chapter file placing a chapter marker at each clip start boundary.
pub fn build_chapters_ffmetadata(clips: &[(String, f64)]) -> String {
    let mut out = String::from(";FFMETADATA1\n");
    let mut cursor_ms: i64 = 0;
    for (title, dur_secs) in clips {
        let dur_ms = ((*dur_secs).max(0.001) * 1000.0).round() as i64;
        let end_ms = cursor_ms + dur_ms;
        let escaped_title = title
            .replace('\\', "\\\\")
            .replace('=', "\\=")
            .replace(';', "\\;")
            .replace('#', "\\#")
            .replace('\n', " ");
        out.push_str("\n[CHAPTER]\nTIMEBASE=1/1000\n");
        out.push_str(&format!("START={cursor_ms}\nEND={end_ms}\ntitle={escaped_title}\n"));
        cursor_ms = end_ms;
    }
    out
}

pub fn resolve_effective_merge_mode(
    requested: MergeMode,
    all_mpeg_ts: bool,
    add_chapters: bool,
) -> MergeMode {
    match requested {
        MergeMode::Auto => {
            if all_mpeg_ts && !add_chapters {
                MergeMode::SeamlessTs
            } else {
                MergeMode::StandardConcat
            }
        }
        other => other,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_merge_ffmpeg_argv(
    input_paths: &[String],
    concat_list_path: Option<&Path>,
    chapters_meta_path: Option<&Path>,
    output_partial_path: &Path,
    container: ContainerFormat,
    effective_mode: MergeMode,
    needs_aac_adtstoasc: bool,
) -> Result<Vec<String>, String> {
    if input_paths.len() < 2 {
        return Err("At least 2 input files are required to merge.".to_string());
    }
    let mut args = vec![
        "-hide_banner".to_string(),
        "-y".to_string(),
        "-nostats".to_string(),
        "-progress".to_string(),
        "pipe:1".to_string(),
        "-fflags".to_string(),
        "+genpts".to_string(),
    ];

    match effective_mode {
        MergeMode::SeamlessTs => {
            // `concat:` protocol joins raw MPEG-TS packets seamlessly across FAT32 splits.
            let joined = input_paths.join("|");
            args.extend([
                "-protocol_whitelist".to_string(),
                "file,concat,pipe".to_string(),
                "-i".to_string(),
                format!("concat:{joined}"),
            ]);
        }
        MergeMode::StandardConcat | MergeMode::Auto => {
            let list_p = concat_list_path
                .ok_or_else(|| "Missing temporary concat list path".to_string())?;
            args.extend([
                "-protocol_whitelist".to_string(),
                "file,pipe".to_string(),
                "-f".to_string(),
                "concat".to_string(),
                "-safe".to_string(),
                "0".to_string(),
                "-i".to_string(),
                list_p.to_string_lossy().to_string(),
            ]);
        }
    }

    let has_chapters = chapters_meta_path.is_some();
    if let Some(chap_p) = chapters_meta_path {
        args.extend([
            "-i".to_string(),
            chap_p.to_string_lossy().to_string(),
        ]);
    }

    args.extend(["-map".to_string(), "0:v?".to_string()]);
    args.extend(["-map".to_string(), "0:a?".to_string()]);
    if container == ContainerFormat::Mkv {
        args.extend(["-map".to_string(), "0:s?".to_string()]);
    }
    if has_chapters {
        args.extend(["-map_metadata".to_string(), "1".to_string()]);
        args.extend(["-map_chapters".to_string(), "1".to_string()]);
    } else {
        args.extend(["-map_metadata".to_string(), "0".to_string()]);
    }

    args.extend(["-c".to_string(), "copy".to_string()]);

    if container == ContainerFormat::Mp4 {
        if needs_aac_adtstoasc {
            args.extend(["-bsf:a".to_string(), "aac_adtstoasc".to_string()]);
        }
        args.extend(["-movflags".to_string(), "+faststart".to_string()]);
    }

    args.extend([
        "-avoid_negative_ts".to_string(),
        "make_zero".to_string(),
        "-f".to_string(),
        container.muxer().to_string(),
        output_partial_path.to_string_lossy().to_string(),
    ]);

    Ok(args)
}

/// Compute target clockwise rotation in degrees (0, 90, 180, 270) when adding a transform to an
/// existing stream rotation. Returns `None` for flips (which require pixel baking).
pub fn compute_lossless_rotation_degrees(
    existing_rotation: Option<i32>,
    transform: VideoTransform,
) -> Option<i32> {
    let delta = match transform {
        VideoTransform::Rotate90Cw => 90,
        VideoTransform::Rotate180 => 180,
        VideoTransform::Rotate90Ccw => 270,
        VideoTransform::None => 0,
        VideoTransform::FlipHorizontal | VideoTransform::FlipVertical => return None,
    };
    let cur = existing_rotation.unwrap_or(0).rem_euclid(360);
    Some((cur + delta).rem_euclid(360))
}

pub fn build_rotate_ffmpeg_argv(
    input_path: &Path,
    output_partial_path: &Path,
    transform: VideoTransform,
    mode: RotateMode,
    container: ContainerFormat,
    existing_rotation: Option<i32>,
    needs_aac_adtstoasc: bool,
) -> Result<(Vec<String>, Vec<String>), String> {
    if !transform.is_active() {
        return Err("Choose a rotation or flip direction first.".to_string());
    }

    let mut warnings = Vec::new();
    let effective_mode = if matches!(
        transform,
        VideoTransform::FlipHorizontal | VideoTransform::FlipVertical
    ) && mode == RotateMode::LosslessMetadata
    {
        warnings.push(
            "Horizontal/vertical flip cannot be stored as lossless rotation metadata; baking pixels with HEVC."
                .to_string(),
        );
        RotateMode::BakePixels
    } else {
        mode
    };

    if effective_mode == RotateMode::LosslessMetadata && is_mpeg_ts_path(input_path) {
        warnings.push(format!(
            "MPEG-TS/M2TS containers do not store rotation metadata; remuxed losslessly to .{}.",
            container.ext()
        ));
    }

    let mut args = vec![
        "-hide_banner".to_string(),
        "-y".to_string(),
        "-nostats".to_string(),
        "-progress".to_string(),
        "pipe:1".to_string(),
        "-protocol_whitelist".to_string(),
        "file,pipe".to_string(),
        "-fflags".to_string(),
        "+genpts".to_string(),
    ];

    match effective_mode {
        RotateMode::LosslessMetadata => {
            let target_cw = compute_lossless_rotation_degrees(existing_rotation, transform)
                .ok_or_else(|| "Transform requires pixel baking.".to_string())?;
            // FFmpeg `-display_rotation` expects counter-clockwise degrees (e.g. 90° CW = -90°).
            let ccw_deg = match target_cw {
                90 => -90,
                180 => 180,
                270 => 90,
                _ => 0,
            };
            args.extend([
                "-display_rotation".to_string(),
                ccw_deg.to_string(),
                "-i".to_string(),
                input_path.to_string_lossy().to_string(),
                "-map".to_string(),
                "0:v?".to_string(),
                "-map".to_string(),
                "0:a?".to_string(),
            ]);
            if container == ContainerFormat::Mkv {
                args.extend(["-map".to_string(), "0:s?".to_string()]);
            }
            args.extend([
                "-map_metadata".to_string(),
                "0".to_string(),
                "-map_chapters".to_string(),
                "0".to_string(),
                "-c".to_string(),
                "copy".to_string(),
                "-metadata:s:v:0".to_string(),
                format!("rotate={target_cw}"),
            ]);
        }
        RotateMode::BakePixels => {
            let vf = transform
                .ffmpeg_vf()
                .ok_or_else(|| "Missing video transform filter.".to_string())?;
            args.extend([
                "-i".to_string(),
                input_path.to_string_lossy().to_string(),
                "-map".to_string(),
                "0:v:0".to_string(),
                "-map".to_string(),
                "0:a?".to_string(),
            ]);
            if container == ContainerFormat::Mkv {
                args.extend(["-map".to_string(), "0:s?".to_string()]);
            }
            args.extend([
                "-map_metadata".to_string(),
                "0".to_string(),
                "-map_chapters".to_string(),
                "0".to_string(),
                "-c".to_string(),
                "copy".to_string(),
                "-c:v:0".to_string(),
                "libx265".to_string(),
                "-preset:v:0".to_string(),
                "slow".to_string(),
                "-crf:v:0".to_string(),
                "20".to_string(),
                "-filter:v:0".to_string(),
                vf.to_string(),
                "-pix_fmt:v:0".to_string(),
                "yuv420p10le".to_string(),
                "-metadata:s:v:0".to_string(),
                "rotate=0".to_string(),
            ]);
            if container == ContainerFormat::Mp4 {
                args.extend(["-tag:v:0".to_string(), "hvc1".to_string()]);
            }
        }
    }

    if container == ContainerFormat::Mp4 {
        if needs_aac_adtstoasc {
            args.extend(["-bsf:a".to_string(), "aac_adtstoasc".to_string()]);
        }
        args.extend(["-movflags".to_string(), "+faststart".to_string()]);
    }

    args.extend([
        "-avoid_negative_ts".to_string(),
        "make_zero".to_string(),
        "-f".to_string(),
        container.muxer().to_string(),
        output_partial_path.to_string_lossy().to_string(),
    ]);

    Ok((args, warnings))
}

pub(crate) fn validate_video_op_output_path(input_paths: &[&Path], final_path: &Path) -> Result<(), String> {
    if crate::platform::path_exists_no_follow(final_path).unwrap_or(false) {
        return Err(format!(
            "Output path already exists: {}. Choose a new path so existing media is not overwritten.",
            final_path.display()
        ));
    }
    let resolved_final = final_path.canonicalize().ok().or_else(|| {
        let parent = final_path.parent()?.canonicalize().ok()?;
        let name = final_path.file_name()?;
        Some(parent.join(name))
    });
    for inp in input_paths {
        if *inp == final_path {
            return Err(
                "Output path must be different from the source file to keep the original safe."
                    .to_string(),
            );
        }
        if let (Some(rf), Ok(ri)) = (&resolved_final, inp.canonicalize()) {
            if *rf == ri {
                return Err(
                    "Output path resolves to the same file as a source input; choose a different path."
                        .to_string(),
                );
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_ffmpeg_video_op(
    ffmpeg_path: &Path,
    args: &[String],
    op_id: &str,
    queue_id: &str,
    kind: &str,
    stage: &str,
    total_duration_secs: Option<f64>,
    partial_path: &Path,
    final_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: &(dyn Fn(VideoOpProgress) + Send + Sync),
) -> Result<(u64, f64), String> {
    let started = Instant::now();
    if let Some(parent) = final_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create output directory: {e}"))?;
        }
    }

    let mut supervised = spawn_supervised_ffmpeg(ffmpeg_path, args, ProcessPriority::Normal)?;
    let mut stdin_opt = supervised.stdin.take();
    let stdout = supervised.stdout.take();
    let stderr = supervised.stderr.take();

    let stderr_lines = Arc::new(Mutex::new(VecDeque::<String>::with_capacity(120)));
    let stderr_clone = stderr_lines.clone();
    let stderr_handle = std::thread::spawn(move || {
        if let Some(se) = stderr {
            drain_lossy_lines(se, |line| {
                if let Ok(mut q) = stderr_clone.lock() {
                    if q.len() >= 120 {
                        q.pop_front();
                    }
                    q.push_back(line);
                }
            });
        }
    });

    let op_id_s = op_id.to_string();
    let queue_id_s = queue_id.to_string();
    let kind_s = kind.to_string();
    let stage_s = stage.to_string();
    let partial_clone = partial_path.to_path_buf();

    let (tx, rx) = std::sync::mpsc::channel::<VideoOpProgress>();
    let stdout_handle = std::thread::spawn(move || {
        let mut out_time_secs = 0.0f64;
        let mut total_size: Option<u64> = None;
        let mut last_emit = Instant::now() - Duration::from_secs(1);

        if let Some(so) = stdout {
            drain_lossy_lines(so, |line| {
                let Some((k, v)) = line.split_once('=') else {
                    return;
                };
                match k.trim() {
                    "out_time_us" | "out_time_ms" => {
                        if let Ok(us) = v.trim().parse::<i64>() {
                            if us >= 0 {
                                out_time_secs = us as f64 / 1_000_000.0;
                            }
                        }
                    }
                    "total_size" => {
                        if let Ok(sz) = v.trim().parse::<u64>() {
                            total_size = Some(sz);
                        }
                    }
                    "progress" => {
                        if last_emit.elapsed() >= Duration::from_millis(250)
                            || v.trim() == "end"
                        {
                            let fs_bytes = std::fs::metadata(&partial_clone)
                                .map(|m| m.len())
                                .unwrap_or(0);
                            let bytes_written = total_size.unwrap_or(0).max(fs_bytes);
                            let pct = match total_duration_secs {
                                Some(d) if d > 0.0 => {
                                    ((out_time_secs / d) * 100.0).clamp(0.0, 99.0)
                                }
                                _ => {
                                    if v.trim() == "end" {
                                        100.0
                                    } else {
                                        0.0
                                    }
                                }
                            };
                            last_emit = Instant::now();
                            let _ = tx.send(VideoOpProgress {
                                op_id: op_id_s.clone(),
                                queue_id: queue_id_s.clone(),
                                kind: kind_s.clone(),
                                stage: stage_s.clone(),
                                percent: pct,
                                out_time_secs,
                                total_duration_secs,
                                bytes_written,
                            });
                        }
                    }
                    _ => {}
                }
            });
        }
    });

    let mut was_canceled = false;
    let exit_status = loop {
        while let Ok(ev) = rx.try_recv() {
            on_progress(ev);
        }
        match supervised.child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {}
            Err(_) => break None,
        }
        if cancel_flag.load(Ordering::Relaxed) {
            was_canceled = true;
            if let Some(mut stdin) = stdin_opt.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
            let deadline = Instant::now() + Duration::from_millis(1200);
            let mut st_opt = None;
            while Instant::now() < deadline {
                match supervised.child.try_wait() {
                    Ok(Some(st)) => {
                        st_opt = Some(st);
                        break;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(30)),
                    Err(_) => break,
                }
            }
            if st_opt.is_some() {
                break st_opt;
            }
            supervised.kill_group();
            break supervised.child.wait().ok();
        }
        std::thread::sleep(Duration::from_millis(35));
    };

    drop(stdin_opt);
    let _ = stdout_handle.join();
    let _ = stderr_handle.join();
    while let Ok(ev) = rx.try_recv() {
        on_progress(ev);
    }

    if was_canceled || cancel_flag.load(Ordering::SeqCst) {
        let _ = std::fs::remove_file(partial_path);
        return Err("Operation canceled.".to_string());
    }

    let diagnostics = stderr_lines
        .lock()
        .map(|q| q.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();

    match exit_status {
        Some(st) if st.success() => {
            if cancel_flag.load(Ordering::SeqCst) {
                let _ = std::fs::remove_file(partial_path);
                return Err("Operation canceled.".to_string());
            }
            match crate::platform::atomic_publish_no_replace(partial_path, final_path) {
                crate::platform::PublishOutcome::Published => {}
                crate::platform::PublishOutcome::DestinationExists => {
                    let _ = std::fs::remove_file(partial_path);
                    return Err(format!(
                        "Output path already exists ({}); refusing to overwrite existing media.",
                        final_path.display()
                    ));
                }
                crate::platform::PublishOutcome::Error(e) => {
                    let _ = std::fs::remove_file(partial_path);
                    return Err(format!("Failed publishing output file: {e}"));
                }
            }
            let bytes = std::fs::metadata(final_path).map(|m| m.len()).unwrap_or(0);
            on_progress(VideoOpProgress {
                op_id: op_id.to_string(),
                queue_id: queue_id.to_string(),
                kind: kind.to_string(),
                stage: "Completed".to_string(),
                percent: 100.0,
                out_time_secs: total_duration_secs.unwrap_or(0.0),
                total_duration_secs,
                bytes_written: bytes,
            });
            Ok((bytes, started.elapsed().as_secs_f64()))
        }
        Some(st) => {
            let _ = std::fs::remove_file(partial_path);
            Err(summarize_ffmpeg_error(&diagnostics, st.code()))
        }
        None => {
            let _ = std::fs::remove_file(partial_path);
            Err("FFmpeg process terminated unexpectedly.".to_string())
        }
    }
}

pub fn run_merge_operation(
    ffmpeg_path: &Path,
    ffprobe_path: &Path,
    op_id: &str,
    req: &MergeRequest,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: &(dyn Fn(VideoOpProgress) + Send + Sync),
) -> Result<VideoOpResult, String> {
    if req.input_paths.len() < 2 {
        return Err("Select at least 2 video files to merge.".to_string());
    }
    let preflight = analyze_merge_inputs(ffprobe_path, &req.input_paths);
    if !preflight.blocking_errors.is_empty() {
        return Err(preflight.blocking_errors.join(" | "));
    }

    let final_output_str = req
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_merge_output_path(&req.input_paths, req.container));
    let final_path = PathBuf::from(&final_output_str);
    let input_refs: Vec<&Path> = req.input_paths.iter().map(Path::new).collect();
    validate_video_op_output_path(&input_refs, &final_path)?;
    let partial_path = final_path.with_extension(format!(
        "{}.ms-part-{}",
        req.container.ext(),
        &op_id[..op_id.len().min(8)]
    ));

    let effective_mode =
        resolve_effective_merge_mode(req.mode, preflight.all_mpeg_ts, req.add_chapters);

    let mut temp_files: Vec<PathBuf> = Vec::new();
    let concat_list_path = if effective_mode != MergeMode::SeamlessTs {
        let lp = std::env::temp_dir().join(format!("ms-concat-{op_id}.txt"));
        let mut body = String::new();
        for p in &req.input_paths {
            body.push_str(&format!("file '{}'\n", escape_concat_list_path(p)));
        }
        std::fs::write(&lp, body)
            .map_err(|e| format!("Failed writing temporary concat list: {e}"))?;
        temp_files.push(lp.clone());
        Some(lp)
    } else {
        None
    };

    let chapters_meta_path = if req.add_chapters && effective_mode != MergeMode::SeamlessTs {
        let clip_durs: Vec<(String, f64)> = preflight
            .clips
            .iter()
            .map(|c| (c.file_name.clone(), c.duration_secs.unwrap_or(0.0)))
            .collect();
        if clip_durs.iter().all(|(_, d)| *d > 0.0) {
            let mp = std::env::temp_dir().join(format!("ms-chapters-{op_id}.ffmeta"));
            std::fs::write(&mp, build_chapters_ffmetadata(&clip_durs))
                .map_err(|e| format!("Failed writing chapter metadata: {e}"))?;
            temp_files.push(mp.clone());
            Some(mp)
        } else {
            None
        }
    } else {
        None
    };

    let needs_aac_adtstoasc = req.container == ContainerFormat::Mp4
        && preflight.all_mpeg_ts
        && preflight
            .clips
            .iter()
            .any(|c| c.audio_codec.as_deref() == Some("aac"));

    let argv = build_merge_ffmpeg_argv(
        &req.input_paths,
        concat_list_path.as_deref(),
        chapters_meta_path.as_deref(),
        &partial_path,
        req.container,
        effective_mode,
        needs_aac_adtstoasc,
    )?;

    let stage = match effective_mode {
        MergeMode::SeamlessTs => "Merging MPEG-TS/M2TS stream",
        _ => "Merging clips",
    };

    let exec_res = execute_ffmpeg_video_op(
        ffmpeg_path,
        &argv,
        op_id,
        &req.queue_id,
        "merge",
        stage,
        if preflight.total_duration_secs > 0.0 {
            Some(preflight.total_duration_secs)
        } else {
            None
        },
        &partial_path,
        &final_path,
        cancel_flag,
        on_progress,
    );

    for tf in temp_files {
        let _ = std::fs::remove_file(tf);
    }

    let (output_bytes, elapsed_secs) = exec_res?;
    Ok(VideoOpResult {
        op_id: op_id.to_string(),
        kind: "merge".to_string(),
        output_path: final_output_str,
        output_bytes,
        duration_secs: if preflight.total_duration_secs > 0.0 {
            Some(preflight.total_duration_secs)
        } else {
            None
        },
        elapsed_secs,
        warnings: preflight.warnings,
    })
}

pub fn run_rotate_operation(
    ffmpeg_path: &Path,
    ffprobe_path: &Path,
    op_id: &str,
    req: &RotateRequest,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: &(dyn Fn(VideoOpProgress) + Send + Sync),
) -> Result<VideoOpResult, String> {
    let input_path = Path::new(&req.input_path);
    let probe = probe_file(ffprobe_path, input_path)?;
    let vid = probe
        .streams
        .iter()
        .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
        .ok_or_else(|| "No moving video stream found in this file.".to_string())?;
    let existing_rotation = vid.rotation;
    let has_aac = probe
        .streams
        .iter()
        .any(|s| s.codec_type == "audio" && s.codec_name.eq_ignore_ascii_case("aac"));
    let needs_aac_adtstoasc =
        req.container == ContainerFormat::Mp4 && is_mpeg_ts_path(input_path) && has_aac;

    let final_output_str = req
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_rotate_output_path(&req.input_path, req.transform, req.container));
    let final_path = PathBuf::from(&final_output_str);
    validate_video_op_output_path(&[input_path], &final_path)?;
    let partial_path = final_path.with_extension(format!(
        "{}.ms-part-{}",
        req.container.ext(),
        &op_id[..op_id.len().min(8)]
    ));

    let (argv, warnings) = build_rotate_ffmpeg_argv(
        input_path,
        &partial_path,
        req.transform,
        req.mode,
        req.container,
        existing_rotation,
        needs_aac_adtstoasc,
    )?;

    let stage = if req.mode == RotateMode::LosslessMetadata
        && !matches!(
            req.transform,
            VideoTransform::FlipHorizontal | VideoTransform::FlipVertical
        ) {
        "Updating rotation metadata"
    } else {
        "Baking video transform"
    };

    let (output_bytes, elapsed_secs) = execute_ffmpeg_video_op(
        ffmpeg_path,
        &argv,
        op_id,
        &req.queue_id,
        "rotate",
        stage,
        probe.format.duration_secs,
        &partial_path,
        &final_path,
        cancel_flag,
        on_progress,
    )?;

    Ok(VideoOpResult {
        op_id: op_id.to_string(),
        kind: "rotate".to_string(),
        output_path: final_output_str,
        output_bytes,
        duration_secs: probe.format.duration_secs,
        elapsed_secs,
        warnings,
    })
}

pub fn default_chapters_output_path(input_path: &str, container: ContainerFormat) -> String {
    let src = Path::new(input_path);
    let parent = src
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let raw_stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "video".to_string());
    let safe_stem = sanitize_path_segment(&raw_stem);
    let ext = container.ext();
    for n in 0u32..1000 {
        let file_name = if n == 0 {
            format!("{safe_stem}.chapters.{ext}")
        } else {
            format!("{safe_stem}.chapters ({n}).{ext}")
        };
        let candidate = parent.join(file_name);
        if !candidate.exists() {
            return candidate.to_string_lossy().to_string();
        }
    }
    parent
        .join(format!("{safe_stem}.chapters.{}.{ext}", Uuid::new_v4()))
        .to_string_lossy()
        .to_string()
}

/// Parse a timestamp like `1:02:03.500`, `02:15`, or `95.25` into seconds.
pub fn parse_timestamp_secs(raw: &str) -> Result<f64, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("Timestamp cannot be empty.".to_string());
    }
    let parts: Vec<&str> = s.split(':').collect();
    let secs = match parts.as_slice() {
        [sec] => sec
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("Invalid timestamp '{s}'. Use MM:SS or HH:MM:SS."))?,
        [min, sec] => {
            let m = min
                .trim()
                .parse::<u64>()
                .map_err(|_| format!("Invalid minutes in '{s}'."))?;
            let sc = sec
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("Invalid seconds in '{s}'."))?;
            if !(0.0..60.0).contains(&sc) {
                return Err(format!("Seconds must be between 0 and 59.999 in '{s}'."));
            }
            (m as f64) * 60.0 + sc
        }
        [hr, min, sec] => {
            let h = hr
                .trim()
                .parse::<u64>()
                .map_err(|_| format!("Invalid hours in '{s}'."))?;
            let m = min
                .trim()
                .parse::<u64>()
                .map_err(|_| format!("Invalid minutes in '{s}'."))?;
            let sc = sec
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("Invalid seconds in '{s}'."))?;
            if m >= 60 {
                return Err(format!("Minutes must be between 0 and 59 in '{s}'."));
            }
            if !(0.0..60.0).contains(&sc) {
                return Err(format!("Seconds must be between 0 and 59.999 in '{s}'."));
            }
            (h as f64) * 3600.0 + (m as f64) * 60.0 + sc
        }
        _ => {
            return Err(format!(
                "Invalid timestamp '{s}'. Use SS, MM:SS, or HH:MM:SS(.mmm)."
            ))
        }
    };
    if !secs.is_finite() || secs < 0.0 {
        return Err(format!("Timestamp '{s}' must be non-negative."));
    }
    Ok(secs)
}

/// Format seconds as `HH:MM:SS` (or `MM:SS` under 1 hour), preserving milliseconds when non-zero.
pub fn format_timestamp_hms(secs: f64) -> String {
    let clamped = if secs.is_finite() && secs >= 0.0 {
        secs
    } else {
        0.0
    };
    let total_ms = (clamped * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let h = total_s / 3600;
    let m = (total_s % 3600) / 60;
    let s = total_s % 60;
    let base = if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    };
    if ms > 0 {
        format!("{base}.{ms:03}")
    } else {
        base
    }
}

/// Parse YouTube-style chapter lines (`00:00 Intro`, `01:23 - Chapter 2`, `1:02:05.500 Finale`).
pub fn parse_chapter_list_text(text: &str) -> Result<Vec<ChapterMarker>, String> {
    let mut out = Vec::new();
    for (idx, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let mut split_iter = line.splitn(2, char::is_whitespace);
        let ts_token = split_iter.next().unwrap_or("");
        let rest = split_iter.next().unwrap_or("").trim();
        let start_secs = parse_timestamp_secs(ts_token)
            .map_err(|e| format!("Line {}: {e}", idx + 1))?;
        let cleaned_title = rest
            .trim_start_matches(['-', '–', '—', '|', ':'])
            .trim()
            .to_string();
        let title = if cleaned_title.is_empty() {
            format!("Chapter {}", out.len() + 1)
        } else {
            cleaned_title
        };
        out.push(ChapterMarker {
            start_secs,
            end_secs: None,
            title,
        });
    }
    if out.is_empty() {
        return Err("No valid chapter lines found. Example: 00:00 Intro".to_string());
    }
    out.sort_by(|a, b| {
        a.start_secs
            .partial_cmp(&b.start_secs)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(out)
}

pub fn format_chapter_list_text(chapters: &[ChapterMarker]) -> String {
    chapters
        .iter()
        .map(|c| format!("{} {}", format_timestamp_hms(c.start_secs), c.title.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn escape_ffmetadata_value(val: &str) -> String {
    val.replace('\\', "\\\\")
        .replace('=', "\\=")
        .replace(';', "\\;")
        .replace('#', "\\#")
        .replace('\r', "")
        .replace('\n', " ")
}

/// Sort, validate, and compute contiguous `end_secs` for a list of user chapter markers.
pub fn normalize_chapters(
    chapters: &[ChapterMarker],
    duration_secs: Option<f64>,
) -> Result<Vec<ChapterMarker>, String> {
    if chapters.is_empty() {
        return Ok(Vec::new());
    }
    let mut sorted: Vec<ChapterMarker> = chapters.to_vec();
    for c in &sorted {
        if !c.start_secs.is_finite() || c.start_secs < 0.0 {
            return Err("Chapter start times must be non-negative numbers.".to_string());
        }
    }
    sorted.sort_by(|a, b| {
        a.start_secs
            .partial_cmp(&b.start_secs)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut out = Vec::with_capacity(sorted.len());
    for i in 0..sorted.len() {
        let start_ms = (sorted[i].start_secs * 1000.0).round() as i64;
        if i > 0 {
            let prev_ms = (sorted[i - 1].start_secs * 1000.0).round() as i64;
            if start_ms <= prev_ms {
                return Err(format!(
                    "Duplicate chapter timestamp at {}. Each chapter must have a unique start time.",
                    format_timestamp_hms(sorted[i].start_secs)
                ));
            }
        }
        let next_start = sorted.get(i + 1).map(|n| n.start_secs);
        let computed_end = match next_start {
            Some(ns) => ns,
            None => match duration_secs {
                Some(d) if d.is_finite() && d > sorted[i].start_secs => d,
                _ => sorted[i]
                    .end_secs
                    .filter(|e| e.is_finite() && *e > sorted[i].start_secs)
                    .unwrap_or(sorted[i].start_secs + 1.0),
            },
        };
        let trimmed = sorted[i].title.trim();
        let title = if trimmed.is_empty() {
            format!("Chapter {}", i + 1)
        } else {
            trimmed.to_string()
        };
        out.push(ChapterMarker {
            start_secs: sorted[i].start_secs,
            end_secs: Some(computed_end),
            title,
        });
    }
    Ok(out)
}

/// Build an FFMETADATA1 chapter file from custom chapter markers.
pub fn build_custom_chapters_ffmetadata(
    chapters: &[ChapterMarker],
    duration_secs: Option<f64>,
) -> Result<String, String> {
    let normalized = normalize_chapters(chapters, duration_secs)?;
    let mut out = String::from(";FFMETADATA1\n");
    for ch in &normalized {
        let start_ms = (ch.start_secs * 1000.0).round() as i64;
        let end_secs = ch.end_secs.unwrap_or(ch.start_secs + 1.0);
        let end_ms = ((end_secs * 1000.0).round() as i64).max(start_ms + 1);
        let escaped_title = escape_ffmetadata_value(&ch.title);
        out.push_str("\n[CHAPTER]\nTIMEBASE=1/1000\n");
        out.push_str(&format!(
            "START={start_ms}\nEND={end_ms}\ntitle={escaped_title}\n"
        ));
    }
    Ok(out)
}

pub fn build_chapters_ffmpeg_argv(
    input_path: &Path,
    chapters_meta_path: Option<&Path>,
    output_partial_path: &Path,
    container: ContainerFormat,
    needs_aac_adtstoasc: bool,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut warnings = Vec::new();
    if is_mpeg_ts_path(input_path) {
        warnings.push(format!(
            "MPEG-TS/M2TS containers do not support chapters; remuxed losslessly to .{}.",
            container.ext()
        ));
    }

    let mut args = vec![
        "-hide_banner".to_string(),
        "-y".to_string(),
        "-nostats".to_string(),
        "-progress".to_string(),
        "pipe:1".to_string(),
        "-protocol_whitelist".to_string(),
        "file,pipe".to_string(),
        "-fflags".to_string(),
        "+genpts".to_string(),
        "-i".to_string(),
        input_path.to_string_lossy().to_string(),
    ];

    if let Some(chap_p) = chapters_meta_path {
        args.extend(["-i".to_string(), chap_p.to_string_lossy().to_string()]);
    }

    args.extend(["-map".to_string(), "0:v?".to_string()]);
    args.extend(["-map".to_string(), "0:a?".to_string()]);
    if container == ContainerFormat::Mkv {
        args.extend(["-map".to_string(), "0:s?".to_string()]);
    }
    args.extend(["-map_metadata".to_string(), "0".to_string()]);

    if chapters_meta_path.is_some() {
        args.extend(["-map_chapters".to_string(), "1".to_string()]);
    } else {
        args.extend(["-map_chapters".to_string(), "-1".to_string()]);
    }

    args.extend(["-c".to_string(), "copy".to_string()]);

    if container == ContainerFormat::Mp4 {
        if needs_aac_adtstoasc {
            args.extend(["-bsf:a".to_string(), "aac_adtstoasc".to_string()]);
        }
        args.extend(["-movflags".to_string(), "+faststart".to_string()]);
    }

    args.extend([
        "-avoid_negative_ts".to_string(),
        "make_zero".to_string(),
        "-f".to_string(),
        container.muxer().to_string(),
        output_partial_path.to_string_lossy().to_string(),
    ]);

    Ok((args, warnings))
}

pub fn inspect_video_chapters(
    ffprobe_path: &Path,
    input_path: &str,
) -> Result<VideoChaptersInspection, String> {
    let p = Path::new(input_path);
    if let Some(blocked) = is_blocked_input_path(p) {
        return Err(blocked);
    }
    let probe = probe_file(ffprobe_path, p)?;
    let file_name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| input_path.to_string());
    let fmt_lower = probe.format.format_name.to_ascii_lowercase();
    let is_mpeg_ts = is_mpeg_ts_path(p) || fmt_lower.contains("mpegts");
    let has_non_mp4_audio_or_subs = probe.streams.iter().any(|s| {
        s.codec_type == "subtitle"
            || (s.codec_type == "audio"
                && !matches!(
                    s.codec_name.to_ascii_lowercase().as_str(),
                    "aac" | "ac3" | "eac3" | "mp3" | "mp2" | "alac" | "flac" | "opus"
                ))
    });
    let ext_is_mp4_family = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "mp4" | "m4v" | "mov"))
        .unwrap_or(false);
    let recommended_container = if !is_mpeg_ts && ext_is_mp4_family && !has_non_mp4_audio_or_subs {
        ContainerFormat::Mp4
    } else {
        ContainerFormat::Mkv
    };

    let mut warnings = Vec::new();
    if is_mpeg_ts {
        warnings.push(
            "MPEG-TS / M2TS containers do not support chapters natively; saving will losslessly remux into MKV or MP4."
                .to_string(),
        );
    }

    let chapters: Vec<ChapterMarker> = probe
        .chapters
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let start_secs = c
                .start_time
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            let end_secs = c.end_time.as_deref().and_then(|s| s.parse::<f64>().ok());
            let title = c
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Chapter {}", i + 1));
            ChapterMarker {
                start_secs,
                end_secs,
                title,
            }
        })
        .collect();

    let suggested_output_path = default_chapters_output_path(input_path, recommended_container);
    Ok(VideoChaptersInspection {
        path: input_path.to_string(),
        file_name,
        container: Some(probe.format.format_name),
        duration_secs: probe.format.duration_secs,
        is_mpeg_ts,
        recommended_container,
        suggested_output_path,
        chapters,
        warnings,
    })
}

pub fn run_chapters_operation(
    ffmpeg_path: &Path,
    ffprobe_path: &Path,
    op_id: &str,
    req: &ChaptersRequest,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: &(dyn Fn(VideoOpProgress) + Send + Sync),
) -> Result<VideoOpResult, String> {
    let input_path = Path::new(&req.input_path);
    if let Some(blocked) = is_blocked_input_path(input_path) {
        return Err(blocked);
    }
    let probe = probe_file(ffprobe_path, input_path)?;
    let has_aac = probe
        .streams
        .iter()
        .any(|s| s.codec_type == "audio" && s.codec_name.eq_ignore_ascii_case("aac"));
    let needs_aac_adtstoasc =
        req.container == ContainerFormat::Mp4 && is_mpeg_ts_path(input_path) && has_aac;

    let final_output_str = req
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_chapters_output_path(&req.input_path, req.container));
    let final_path = PathBuf::from(&final_output_str);
    validate_video_op_output_path(&[input_path], &final_path)?;
    let partial_path = final_path.with_extension(format!(
        "{}.ms-part-{}",
        req.container.ext(),
        &op_id[..op_id.len().min(8)]
    ));

    let mut temp_file: Option<PathBuf> = None;
    let chapters_meta_path = if req.chapters.is_empty() {
        None
    } else {
        let ffmeta = build_custom_chapters_ffmetadata(&req.chapters, probe.format.duration_secs)?;
        let mp = std::env::temp_dir().join(format!("ms-chapters-{op_id}.ffmeta"));
        std::fs::write(&mp, ffmeta)
            .map_err(|e| format!("Failed writing chapter metadata: {e}"))?;
        temp_file = Some(mp.clone());
        Some(mp)
    };

    let (argv, warnings) = build_chapters_ffmpeg_argv(
        input_path,
        chapters_meta_path.as_deref(),
        &partial_path,
        req.container,
        needs_aac_adtstoasc,
    )?;

    let stage = if req.chapters.is_empty() {
        "Clearing chapter markers"
    } else {
        "Writing chapter markers"
    };

    let exec_res = execute_ffmpeg_video_op(
        ffmpeg_path,
        &argv,
        op_id,
        &req.queue_id,
        "chapters",
        stage,
        probe.format.duration_secs,
        &partial_path,
        &final_path,
        cancel_flag,
        on_progress,
    );

    if let Some(tf) = temp_file {
        let _ = std::fs::remove_file(tf);
    }

    let (output_bytes, elapsed_secs) = exec_res?;
    Ok(VideoOpResult {
        op_id: op_id.to_string(),
        kind: "chapters".to_string(),
        output_path: final_output_str,
        output_bytes,
        duration_secs: probe.format.duration_secs,
        elapsed_secs,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sort_orders_camcorder_m2ts_files_numerically() {
        let input = vec![
            "/cam/00010.MTS".to_string(),
            "/cam/00002.MTS".to_string(),
            "/cam/00001.MTS".to_string(),
            "/cam/00009.MTS".to_string(),
        ];
        let sorted = sort_paths_naturally(&input);
        assert_eq!(
            sorted,
            vec![
                "/cam/00001.MTS",
                "/cam/00002.MTS",
                "/cam/00009.MTS",
                "/cam/00010.MTS",
            ]
        );
    }

    #[test]
    fn seamless_ts_merge_argv_uses_concat_protocol_and_genpts() {
        let inputs = vec!["/a/00000.m2ts".to_string(), "/a/00001.m2ts".to_string()];
        let argv = build_merge_ffmpeg_argv(
            &inputs,
            None,
            None,
            Path::new("/a/out.mkv.part"),
            ContainerFormat::Mkv,
            MergeMode::SeamlessTs,
            false,
        )
        .expect("argv");
        let wl = argv.iter().position(|a| a == "-protocol_whitelist").unwrap();
        assert_eq!(argv[wl + 1], "file,concat,pipe");
        let i_idx = argv.iter().position(|a| a == "-i").unwrap();
        assert_eq!(argv[i_idx + 1], "concat:/a/00000.m2ts|/a/00001.m2ts");
        assert!(argv.contains(&"+genpts".to_string()));
        assert!(argv.contains(&"matroska".to_string()));
    }

    #[test]
    fn standard_concat_mp4_applies_aac_adtstoasc_and_chapters() {
        let inputs = vec!["/a/part1.ts".to_string(), "/a/part2.ts".to_string()];
        let argv = build_merge_ffmpeg_argv(
            &inputs,
            Some(Path::new("/tmp/list.txt")),
            Some(Path::new("/tmp/chap.ffmeta")),
            Path::new("/a/out.mp4.part"),
            ContainerFormat::Mp4,
            MergeMode::StandardConcat,
            true,
        )
        .expect("argv");
        assert!(argv.contains(&"concat".to_string()));
        assert!(argv.contains(&"aac_adtstoasc".to_string()));
        assert!(argv.contains(&"+faststart".to_string()));
        assert!(argv.contains(&"-map_chapters".to_string()));
    }

    #[test]
    fn lossless_rotation_combines_existing_angle_and_warns_for_m2ts() {
        assert_eq!(
            compute_lossless_rotation_degrees(Some(90), VideoTransform::Rotate90Cw),
            Some(180)
        );
        assert_eq!(
            compute_lossless_rotation_degrees(Some(270), VideoTransform::Rotate90Cw),
            Some(0)
        );
        assert_eq!(
            compute_lossless_rotation_degrees(None, VideoTransform::FlipHorizontal),
            None
        );

        let (argv, warnings) = build_rotate_ffmpeg_argv(
            Path::new("/cam/00001.m2ts"),
            Path::new("/cam/00001.rot90cw.mkv.part"),
            VideoTransform::Rotate90Cw,
            RotateMode::LosslessMetadata,
            ContainerFormat::Mkv,
            None,
            false,
        )
        .expect("rotate argv");
        let dr = argv.iter().position(|a| a == "-display_rotation").unwrap();
        assert_eq!(argv[dr + 1], "-90");
        assert!(argv.contains(&"copy".to_string()));
        assert!(warnings.iter().any(|w| w.contains("MPEG-TS/M2TS")));
    }

    #[test]
    fn chapters_ffmetadata_writes_contiguous_boundaries() {
        let meta = build_chapters_ffmetadata(&[
            ("00000.MTS".to_string(), 10.5),
            ("00001.MTS".to_string(), 20.0),
        ]);
        assert!(meta.contains(";FFMETADATA1"));
        assert!(meta.contains("START=0\nEND=10500\ntitle=00000.MTS"));
        assert!(meta.contains("START=10500\nEND=30500\ntitle=00001.MTS"));
    }

    #[test]
    fn parse_and_format_timestamps_and_youtube_chapter_list() {
        assert!((parse_timestamp_secs("00:00").unwrap() - 0.0).abs() < 1e-6);
        assert!((parse_timestamp_secs("02:15.5").unwrap() - 135.5).abs() < 1e-6);
        assert!((parse_timestamp_secs("1:02:03").unwrap() - 3723.0).abs() < 1e-6);
        assert!(parse_timestamp_secs("01:75").is_err());
        assert_eq!(format_timestamp_hms(135.5), "02:15.500");
        assert_eq!(format_timestamp_hms(3723.0), "01:02:03");

        let parsed = parse_chapter_list_text(
            "01:30 - Second Part\n00:00 Intro\n# comment\n05:00 Finale",
        )
        .expect("parse list");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].title, "Intro");
        assert_eq!(parsed[1].title, "Second Part");
        assert_eq!(parsed[2].title, "Finale");
        assert_eq!(
            format_chapter_list_text(&parsed),
            "00:00 Intro\n01:30 Second Part\n05:00 Finale"
        );
    }

    #[test]
    fn custom_chapters_ffmetadata_and_argv_support_write_and_clear() {
        let markers = vec![
            ChapterMarker {
                start_secs: 15.0,
                end_secs: None,
                title: "Act 1 = Start".to_string(),
            },
            ChapterMarker {
                start_secs: 0.0,
                end_secs: None,
                title: "Intro".to_string(),
            },
        ];
        let meta = build_custom_chapters_ffmetadata(&markers, Some(60.0)).expect("ffmeta");
        assert!(meta.contains("START=0\nEND=15000\ntitle=Intro"));
        assert!(meta.contains("START=15000\nEND=60000\ntitle=Act 1 \\= Start"));

        let (write_argv, warnings) = build_chapters_ffmpeg_argv(
            Path::new("/cam/clip.m2ts"),
            Some(Path::new("/tmp/ch.ffmeta")),
            Path::new("/cam/clip.chapters.mp4.part"),
            ContainerFormat::Mp4,
            true,
        )
        .expect("write argv");
        assert!(write_argv.contains(&"-map_chapters".to_string()));
        let mc_idx = write_argv.iter().position(|a| a == "-map_chapters").unwrap();
        assert_eq!(write_argv[mc_idx + 1], "1");
        assert!(write_argv.contains(&"aac_adtstoasc".to_string()));
        assert!(warnings.iter().any(|w| w.contains("MPEG-TS/M2TS")));

        let (clear_argv, _) = build_chapters_ffmpeg_argv(
            Path::new("/vid/movie.mkv"),
            None,
            Path::new("/vid/movie.chapters.mkv.part"),
            ContainerFormat::Mkv,
            false,
        )
        .expect("clear argv");
        let mc_idx = clear_argv.iter().position(|a| a == "-map_chapters").unwrap();
        assert_eq!(clear_argv[mc_idx + 1], "-1");
    }
}
