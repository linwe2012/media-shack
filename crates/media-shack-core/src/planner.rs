use crate::models::*;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const BLOCKED_PLAYLIST_EXTS: &[&str] = &[
    "m3u", "m3u8", "pls", "xspf", "mpd", "ism", "isml", "asx", "ram", "strm",
];

pub const VIDEO_HINT_EXTS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "avi", "webm", "mts", "m2ts", "ts", "mpg", "mpeg", "wmv", "flv",
    "3gp", "3g2", "vob", "ogv", "mxf", "dv", "divx", "asf", "rmvb",
];

pub fn is_blocked_input_path(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    if s.contains("://") && !s.starts_with("file://") {
        return Some("Network protocols and remote URLs are blocked.".to_string());
    }
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if BLOCKED_PLAYLIST_EXTS.contains(&lower.as_str()) {
            return Some(format!(
                "Playlist or manifest files (.{lower}) are blocked."
            ));
        }
    }
    None
}

pub fn is_video_hint_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| VIDEO_HINT_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Returns true for legacy container/demuxer formats (such as RealMedia `.rm`/`.rmvb`)
/// or fragile legacy video codecs (such as Intel Indeo `indeo2`–`indeo5` and RealVideo `rv10`–`rv40`)
/// whose non-fatal seek-index warnings or isolated corrupt frames cause strict `-xerror` to abort immediately.
pub fn requires_tolerant_decode(input_path: &Path, probe: &ProbeResult) -> bool {
    let rm_demuxer = probe
        .format
        .format_name
        .split(',')
        .any(|f| f.trim().eq_ignore_ascii_case("rm"));
    if rm_demuxer {
        return true;
    }
    if input_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("rmvb") || e.eq_ignore_ascii_case("rm"))
    {
        return true;
    }
    probe.streams.iter().any(|s| {
        s.codec_type == "video"
            && s.disposition.attached_pic == 0
            && matches!(
                s.codec_name.to_ascii_lowercase().as_str(),
                "indeo2"
                    | "indeo3"
                    | "indeo4"
                    | "indeo5"
                    | "rv10"
                    | "rv20"
                    | "rv30"
                    | "rv40"
            )
    })
}

pub fn probe_file(ffprobe_path: &Path, input_path: &Path) -> Result<ProbeResult, String> {
    probe_file_with_cancel(ffprobe_path, input_path, None)
}

pub fn probe_file_with_cancel(
    ffprobe_path: &Path,
    input_path: &Path,
    cancel_flag: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ProbeResult, String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::atomic::Ordering;

    if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Probe canceled.".to_string());
    }
    if let Some(reason) = is_blocked_input_path(input_path) {
        return Err(reason);
    }
    let meta = std::fs::symlink_metadata(input_path)
        .map_err(|e| format!("Cannot access input file: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("Input must be a regular local file (not a directory or symlink).".to_string());
    }

    let build_cmd = |bin: &Path| {
        let mut cmd = Command::new(bin);
        cmd.args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-show_format",
            "-show_streams",
            "-show_chapters",
            "-of",
            "json",
        ])
        .arg(input_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    };

    let mut child = match build_cmd(ffprobe_path).spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Ok((_, fallback_fp)) = crate::tools::find_tool_pair(None, None, None) {
                if fallback_fp != ffprobe_path {
                    build_cmd(&fallback_fp).spawn().map_err(|e2| {
                        format!("Failed to run ffprobe ({}): {e2}", fallback_fp.display())
                    })?
                } else {
                    return Err(format!(
                        "Failed to run ffprobe ({}): {e}",
                        ffprobe_path.display()
                    ));
                }
            } else {
                return Err(format!(
                    "Failed to run ffprobe ({}): {e}",
                    ffprobe_path.display()
                ));
            }
        }
        Err(e) => {
            return Err(format!(
                "Failed to run ffprobe ({}): {e}",
                ffprobe_path.display()
            ));
        }
    };

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    let started = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(60);
    let status = loop {
        if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            return Err("Probe canceled.".to_string());
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err("ffprobe timed out after 60s.".to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(format!("Failed waiting for ffprobe: {e}"));
            }
        }
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        let err = String::from_utf8_lossy(&stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("ffprobe exited with {:?}", status.code())
        } else {
            err
        });
    }

    let root: Value = serde_json::from_slice(&stdout)
        .or_else(|_| {
            let lossy = String::from_utf8_lossy(&stdout);
            serde_json::from_str(&lossy)
        })
        .map_err(|e| format!("Invalid ffprobe JSON output: {e}"))?;
    parse_ffprobe_json(&root, meta.len())
}

pub fn parse_ffprobe_json(root: &Value, file_size_fallback: u64) -> Result<ProbeResult, String> {
    let fmt = root
        .get("format")
        .ok_or_else(|| "ffprobe JSON missing format object".to_string())?;
    let format_name = fmt
        .get("format_name")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    // Reject playlist/concat/network demuxers if ffprobe detected them by content
    let lower_fmt = format_name.to_ascii_lowercase();
    if lower_fmt.contains("hls")
        || lower_fmt.contains("dash")
        || lower_fmt.contains("concat")
        || lower_fmt.contains("tty")
    {
        return Err(format!(
            "Demuxer '{format_name}' is not supported for local files."
        ));
    }

    let format = FormatInfo {
        format_name,
        format_long_name: fmt
            .get("format_long_name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        duration_secs: parse_opt_f64(fmt.get("duration")),
        size_bytes: parse_opt_u64(fmt.get("size")).or(Some(file_size_fallback)),
        bit_rate: parse_opt_u64(fmt.get("bit_rate")),
        tags: parse_tags(fmt.get("tags")),
    };

    let mut streams = Vec::new();
    if let Some(arr) = root.get("streams").and_then(|v| v.as_array()) {
        for s in arr {
            let index = s.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let codec_type = s
                .get("codec_type")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let codec_name = s
                .get("codec_name")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let tags = parse_tags(s.get("tags"));
            let disp_val = s.get("disposition");
            let disposition = DispositionInfo {
                default: disp_flag(disp_val, "default"),
                dub: disp_flag(disp_val, "dub"),
                original: disp_flag(disp_val, "original"),
                comment: disp_flag(disp_val, "comment"),
                lyrics: disp_flag(disp_val, "lyrics"),
                karaoke: disp_flag(disp_val, "karaoke"),
                forced: disp_flag(disp_val, "forced"),
                hearing_impaired: disp_flag(disp_val, "hearing_impaired"),
                visual_impaired: disp_flag(disp_val, "visual_impaired"),
                attached_pic: disp_flag(disp_val, "attached_pic"),
            };

            let mut side_data_types = Vec::new();
            let mut rotation: Option<i32> = tags
                .get("rotate")
                .and_then(|r| r.trim().parse::<i32>().ok());
            if let Some(sd_arr) = s.get("side_data_list").and_then(|v| v.as_array()) {
                for sd in sd_arr {
                    if let Some(t) = sd.get("side_data_type").and_then(|v| v.as_str()) {
                        side_data_types.push(t.to_string());
                    }
                    if rotation.is_none() {
                        if let Some(rot) = sd.get("rotation").and_then(|v| v.as_i64()) {
                            rotation = Some(rot as i32);
                        } else if let Some(rotf) = sd.get("rotation").and_then(|v| v.as_f64()) {
                            rotation = Some(rotf.round() as i32);
                        }
                    }
                }
            }

            let pix_fmt = s
                .get("pix_fmt")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let bit_depth = parse_opt_u64(s.get("bits_per_raw_sample"))
                .map(|b| b as u8)
                .or_else(|| pix_fmt.as_deref().and_then(infer_bit_depth_from_pix_fmt));

            let r_fr = s
                .get("r_frame_rate")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let avg_fr = s
                .get("avg_frame_rate")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let is_vfr = detect_vfr(r_fr.as_deref(), avg_fr.as_deref());

            let language = find_tag_ci(&tags, "language");
            let title = find_tag_ci(&tags, "title");

            streams.push(StreamInfo {
                index,
                codec_type,
                codec_name,
                codec_long_name: s
                    .get("codec_long_name")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                profile: s
                    .get("profile")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                width: s.get("width").and_then(|v| v.as_u64()).map(|n| n as u32),
                height: s.get("height").and_then(|v| v.as_u64()).map(|n| n as u32),
                sample_aspect_ratio: s
                    .get("sample_aspect_ratio")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                display_aspect_ratio: s
                    .get("display_aspect_ratio")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                pix_fmt,
                bit_depth,
                color_range: s
                    .get("color_range")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                color_space: s
                    .get("color_space")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                color_transfer: s
                    .get("color_transfer")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                color_primaries: s
                    .get("color_primaries")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                field_order: s
                    .get("field_order")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                r_frame_rate: r_fr,
                avg_frame_rate: avg_fr,
                is_vfr,
                time_base: s
                    .get("time_base")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                duration_secs: parse_opt_f64(s.get("duration")).or(format.duration_secs),
                bit_rate: parse_opt_u64(s.get("bit_rate")),
                channels: s.get("channels").and_then(|v| v.as_u64()).map(|n| n as u32),
                channel_layout: s
                    .get("channel_layout")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                sample_rate: parse_opt_u64(s.get("sample_rate")).map(|n| n as u32),
                nb_frames: parse_opt_u64(s.get("nb_frames")),
                language,
                title,
                rotation,
                side_data_types,
                disposition,
                tags,
            });
        }
    }

    let mut chapters = Vec::new();
    if let Some(arr) = root.get("chapters").and_then(|v| v.as_array()) {
        for c in arr {
            let tags = parse_tags(c.get("tags"));
            chapters.push(ChapterInfo {
                id: c.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
                start_time: c
                    .get("start_time")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                end_time: c
                    .get("end_time")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                title: find_tag_ci(&tags, "title"),
            });
        }
    }

    Ok(ProbeResult {
        format,
        streams,
        chapters,
    })
}

fn disp_flag(v: Option<&Value>, key: &str) -> i32 {
    v.and_then(|o| o.get(key))
        .and_then(|x| x.as_i64())
        .unwrap_or(0) as i32
}

fn parse_tags(v: Option<&Value>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(obj) = v.and_then(|x| x.as_object()) {
        for (k, val) in obj {
            if let Some(s) = val.as_str() {
                map.insert(k.clone(), s.to_string());
            }
        }
    }
    map
}

fn find_tag_ci(tags: &HashMap<String, String>, target: &str) -> Option<String> {
    tags.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target))
        .map(|(_, v)| v.clone())
}

fn parse_opt_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn parse_opt_u64(v: Option<&Value>) -> Option<u64> {
    match v {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

pub fn parse_rational(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() == 2 {
        let num: f64 = parts[0].trim().parse().ok()?;
        let den: f64 = parts[1].trim().parse().ok()?;
        if den > 0.0 && num > 0.0 {
            return Some(num / den);
        }
    } else if let Ok(v) = s.trim().parse::<f64>() {
        if v > 0.0 {
            return Some(v);
        }
    }
    None
}

fn detect_vfr(r_fr: Option<&str>, avg_fr: Option<&str>) -> bool {
    match (
        r_fr.and_then(parse_rational),
        avg_fr.and_then(parse_rational),
    ) {
        (Some(r), Some(a)) => (r - a).abs() / r.max(a) > 0.02,
        _ => false,
    }
}

fn infer_bit_depth_from_pix_fmt(pf: &str) -> Option<u8> {
    if pf.contains("10") || pf.starts_with("p010") {
        Some(10)
    } else if pf.contains("12") || pf.starts_with("p012") {
        Some(12)
    } else if pf.contains("16") {
        Some(16)
    } else if pf.starts_with("yuv") || pf.starts_with("rgb") || pf.starts_with("nv") {
        Some(8)
    } else {
        None
    }
}

/// Single source of truth for detecting interlaced video streams.
pub fn stream_is_interlaced(s: &StreamInfo) -> bool {
    s.field_order
        .as_deref()
        .is_some_and(|fo| matches!(fo, "tt" | "bb" | "tb" | "bt"))
}

/// Single source of truth for detecting HDR / wide-gamut / dynamic-metadata video streams.
pub fn stream_is_hdr(s: &StreamInfo) -> bool {
    s.color_transfer
        .as_deref()
        .is_some_and(|tr| matches!(tr, "smpte2084" | "arib-std-b67"))
        || s.color_primaries.as_deref() == Some("bt2020")
        || s.color_space
            .as_deref()
            .is_some_and(|cs| matches!(cs, "bt2020nc" | "bt2020c"))
        || s.side_data_types.iter().any(|sd| {
            let sdl = sd.to_ascii_lowercase();
            sdl.contains("mastering display")
                || sdl.contains("content light")
                || sdl.contains("dovi")
                || sdl.contains("hdr")
                || sdl.contains("2094")
        })
}

/// Single source of truth for building the FFmpeg video filter chain (`-filter:v`).
/// Order: bwdif deinterlace -> lanczos scale -> HDR-to-SDR tonemap -> denoise -> video transform.
pub fn build_video_filter_chain(
    recipe: &EncodeRecipe,
    apply_deinterlace: bool,
    target_dimensions: Option<(u32, u32)>,
    apply_hdr_to_sdr: bool,
) -> Option<String> {
    let mut vf_parts: Vec<String> = Vec::new();
    if apply_deinterlace {
        vf_parts.push("bwdif=mode=send_frame:parity=auto:deint=all".to_string());
    }
    if let Some((tw, th)) = target_dimensions {
        vf_parts.push(format!("scale={tw}:{th}:flags=lanczos"));
    }
    if apply_hdr_to_sdr {
        vf_parts.push(
            "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv"
                .to_string(),
        );
    }
    if let Some(denoise_vf) = recipe.denoise_filter.ffmpeg_vf() {
        vf_parts.push(denoise_vf.to_string());
    }
    if let Some(transform_vf) = recipe.video_transform.ffmpeg_vf() {
        vf_parts.push(transform_vf.to_string());
    }
    if vf_parts.is_empty() {
        None
    } else {
        Some(vf_parts.join(","))
    }
}

// A custom CFR or frame-generating filter can synthesize the missing PTS.
// Only check custom tokens: the planner's own processing chain does not
// synthesize frames, and strict/remux workflows retain their existing flags.
pub(crate) fn overrides_video_timing(recipe: &EncodeRecipe) -> bool {
    recipe.parsed_custom_flags().iter().any(|token| {
        let arg = token.trim_start_matches('-').trim_start_matches('/');
        let name = arg.split([':', '=']).next().unwrap_or("");
        token.starts_with('-') && matches!(name,
            "r" | "fps_mode" | "vsync" | "vf" | "filter_complex" | "filter_complex_script"
            | "filter_script" | "lavfi" | "framerate")
            || (token.starts_with('-') && name == "filter" && !arg.starts_with("filter:a"))
    })
}

pub(crate) const TIMING_OVERRIDE_MESSAGE: &str =
    "Remove custom frame-rate, sync or video-filter flags: tolerant verification needs original video timestamps.";

pub fn build_track_plan(
    input_path: &Path,
    probe: &ProbeResult,
    recipe: &EncodeRecipe,
    overrides: &CompatOverrides,
) -> TrackPlan {
    let eff = recipe.compat_overrides.merge_with(overrides);
    let overrides = &eff;
    let force_all = overrides.force_override_gates;
    let mut issues: Vec<CompatIssue> = Vec::new();
    let mut tracks: Vec<TrackDecision> = Vec::new();
    let mut target_pix_fmt: Option<String> = None;
    let mut preserve_rotation = false;
    let mut apply_hdr_to_sdr = false;

    let moving_videos: Vec<&StreamInfo> = probe
        .streams
        .iter()
        .filter(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
        .collect();

    if moving_videos.is_empty() {
        issues.push(CompatIssue {
            kind: CompatIssueKind::NoVideoStream,
            stream_index: None,
            summary: "No moving video stream found".to_string(),
            details: "This file does not contain a standard moving video stream.".to_string(),
            can_use_mkv: false,
            can_remux: false,
            can_opt_in_fallback: false,
            fallback_description: None,
        });
    }

    // An explicit selection is a source identity, not a preference for the
    // first angle. A stale index must never silently omit every video track
    // or pick a different one, even when compatibility fallbacks are enabled.
    let selected_video_idx = match overrides.selected_video_stream {
        Some(index) => moving_videos.iter().find(|s| s.index == index).map(|s| s.index),
        None if moving_videos.len() == 1 || force_all => moving_videos.first().map(|s| s.index),
        None => None,
    };
    if !moving_videos.is_empty() && selected_video_idx.is_none() {
        issues.push(CompatIssue {
            kind: CompatIssueKind::MultipleMovingVideoStreams,
            stream_index: overrides.selected_video_stream,
            summary: match overrides.selected_video_stream {
                Some(index) => format!("Selected video stream #{index} is no longer available"),
                None => format!("Select one of {} video streams", moving_videos.len()),
            },
            details: "Choose a moving video stream to keep. Other video angles will be omitted, even when remuxing.".to_string(),
            can_use_mkv: false,
            can_remux: false,
            can_opt_in_fallback: false,
            fallback_description: None,
        });
    }

    let mut out_audio_idx = 0usize;
    let mut out_sub_idx = 0usize;
    let mut mapped_streams: Vec<(usize, TrackAction, Option<String>)> = Vec::new();
    let mut encoded_video_source_stream: Option<&StreamInfo> = None;

    for s in &probe.streams {
        let is_attached_pic = s.codec_type == "video" && s.disposition.attached_pic != 0;

        if s.codec_type == "video" && !is_attached_pic {
            if Some(s.index) != selected_video_idx {
                tracks.push(TrackDecision {
                    stream_index: s.index,
                    codec_type: s.codec_type.clone(),
                    codec_name: s.codec_name.clone(),
                    language: s.language.clone(),
                    title: s.title.clone(),
                    action: TrackAction::Omit,
                    reason: Some("Unselected secondary video stream".to_string()),
                    is_attached_pic: false,
                    causes_lossy_conversion: false,
                    causes_omission: true,
                });
                continue;
            }

            if recipe.family == PresetFamily::Remux {
                tracks.push(TrackDecision {
                    stream_index: s.index,
                    codec_type: s.codec_type.clone(),
                    codec_name: s.codec_name.clone(),
                    language: s.language.clone(),
                    title: s.title.clone(),
                    action: TrackAction::Copy,
                    reason: Some("Stream copy (Remux)".to_string()),
                    is_attached_pic: false,
                    causes_lossy_conversion: false,
                    causes_omission: false,
                });
                mapped_streams.push((s.index, TrackAction::Copy, None));
                continue;
            }

            // Certify progressive SDR 8/10-bit 4:2:0 (with explicit opt-in or force-override)
            let mut unsupported_reasons: Vec<String> = Vec::new();
            let is_interlaced = stream_is_interlaced(s);
            let is_hdr = stream_is_hdr(s);
            let deinterlace_allowed = overrides.allow_deinterlace || force_all;
            let pix_fmt_allowed = overrides.allow_pix_fmt_convert || force_all;
            let hdr_allowed =
                overrides.allow_hdr_encode || overrides.tonemap_hdr_to_sdr || force_all;
            if is_interlaced && !deinterlace_allowed {
                let fo = s.field_order.as_deref().unwrap_or("interlaced");
                unsupported_reasons.push(format!("Interlaced video (field_order={fo})"));
            }
            if let Some(tr) = s.color_transfer.as_deref() {
                if matches!(tr, "smpte2084" | "arib-std-b67") && !hdr_allowed {
                    unsupported_reasons.push(format!("HDR transfer ({tr})"));
                }
            }
            if let Some(cp) = s.color_primaries.as_deref() {
                if cp == "bt2020" && !hdr_allowed {
                    unsupported_reasons.push(format!("HDR/wide-gamut primaries ({cp})"));
                }
            }
            if let Some(cs) = s.color_space.as_deref() {
                if matches!(cs, "bt2020nc" | "bt2020c") && !hdr_allowed {
                    unsupported_reasons.push(format!("HDR/wide-gamut colorspace ({cs})"));
                }
            }
            if !hdr_allowed {
                for sd in &s.side_data_types {
                    let sdl = sd.to_ascii_lowercase();
                    if sdl.contains("mastering display")
                        || sdl.contains("content light")
                        || sdl.contains("dovi")
                        || sdl.contains("hdr")
                        || sdl.contains("2094")
                    {
                        unsupported_reasons.push(format!("HDR/dynamic metadata ({sd})"));
                    }
                }
            }
            let pf = s.pix_fmt.as_deref().unwrap_or("");
            let certified_pix = match pf {
                "yuv420p" | "yuvj420p" => Some("yuv420p".to_string()),
                "yuv420p10le" | "yuv420p10be" | "p010le" => Some("yuv420p10le".to_string()),
                "" => {
                    if pix_fmt_allowed {
                        Some(
                            if recipe.ten_bit {
                                "yuv420p10le"
                            } else {
                                "yuv420p"
                            }
                            .to_string(),
                        )
                    } else {
                        unsupported_reasons.push("Unknown pixel format".to_string());
                        None
                    }
                }
                other => {
                    if pix_fmt_allowed {
                        Some(
                            if recipe.ten_bit {
                                "yuv420p10le"
                            } else {
                                "yuv420p"
                            }
                            .to_string(),
                        )
                    } else {
                        unsupported_reasons.push(format!(
                            "Unsupported pixel format '{other}' (certified: 8/10-bit SDR 4:2:0)"
                        ));
                        None
                    }
                }
            };

            if !unsupported_reasons.is_empty() {
                issues.push(CompatIssue {
                    kind: CompatIssueKind::UnsupportedVideoFeature,
                    stream_index: Some(s.index),
                    summary: format!("Gated video format: {}", unsupported_reasons.join("; ")),
                    details: format!(
                        "{}. Choose an explicit encode option (deinterlace, 4:2:0 conversion, HDR → SDR tonemap, or 10-bit HDR output) or Remux (stream copy).",
                        unsupported_reasons.join("; ")
                    ),
                    can_use_mkv: false,
                    can_remux: true,
                    can_opt_in_fallback: true,
                    fallback_description: Some("Opt in to explicit deinterlace / pixel-format / HDR → SDR tonemap or HDR output".to_string()),
                });
            }

            let stream_hdr_to_sdr = overrides.tonemap_hdr_to_sdr && is_hdr;
            apply_hdr_to_sdr = stream_hdr_to_sdr;
            target_pix_fmt = if recipe.family == PresetFamily::Archive
                && (recipe.ten_bit || (is_hdr && !stream_hdr_to_sdr))
                && certified_pix.is_some()
            {
                Some("yuv420p10le".to_string())
            } else if stream_hdr_to_sdr && certified_pix.is_some() {
                Some("yuv420p".to_string())
            } else {
                certified_pix
            };
            let _ = is_interlaced;
            if s.rotation.unwrap_or(0) != 0 && !recipe.video_transform.is_active() {
                preserve_rotation = true;
            }
            encoded_video_source_stream = Some(s);

            tracks.push(TrackDecision {
                stream_index: s.index,
                codec_type: s.codec_type.clone(),
                codec_name: s.codec_name.clone(),
                language: s.language.clone(),
                title: s.title.clone(),
                action: TrackAction::EncodeVideo,
                reason: Some(format!(
                    "Encode with {} ({}{})",
                    recipe.codec.encoder_name(),
                    target_pix_fmt.as_deref().unwrap_or("review"),
                    if stream_hdr_to_sdr { ", HDR → SDR" } else { "" }
                )),
                is_attached_pic: false,
                causes_lossy_conversion: true,
                causes_omission: false,
            });
            mapped_streams.push((s.index, TrackAction::EncodeVideo, None));
        } else if is_attached_pic {
            // Cover art: MKV supports attached pics cleanly; MP4 supports mjpeg/png attached pics too in most cases,
            // though some non-standard attached pics can be problematic; copy as attached_pic.
            tracks.push(TrackDecision {
                stream_index: s.index,
                codec_type: "cover".to_string(),
                codec_name: s.codec_name.clone(),
                language: s.language.clone(),
                title: s.title.clone(),
                action: TrackAction::Copy,
                reason: Some("Copy cover artwork".to_string()),
                is_attached_pic: true,
                causes_lossy_conversion: false,
                causes_omission: false,
            });
            mapped_streams.push((s.index, TrackAction::Copy, None));
        } else if s.codec_type == "audio" {
            let compatible = match recipe.container {
                ContainerFormat::Mkv => is_mkv_compatible_audio(&s.codec_name),
                ContainerFormat::Mp4 => is_mp4_compatible_audio(&s.codec_name),
            };
            if compatible {
                tracks.push(TrackDecision {
                    stream_index: s.index,
                    codec_type: s.codec_type.clone(),
                    codec_name: s.codec_name.clone(),
                    language: s.language.clone(),
                    title: s.title.clone(),
                    action: TrackAction::Copy,
                    reason: Some("Copy compatible audio".to_string()),
                    is_attached_pic: false,
                    causes_lossy_conversion: false,
                    causes_omission: false,
                });
                mapped_streams.push((
                    s.index,
                    TrackAction::Copy,
                    Some(format!("a:{out_audio_idx}")),
                ));
                out_audio_idx += 1;
            } else if recipe.container == ContainerFormat::Mkv {
                // FFmpeg's Matroska muxer cannot stream-copy legacy RealAudio codecs (cook, sipr,
                // ra_288, atrac3, etc.). Automatically transcode to AAC so MKV archives succeed.
                tracks.push(TrackDecision {
                    stream_index: s.index,
                    codec_type: s.codec_type.clone(),
                    codec_name: s.codec_name.clone(),
                    language: s.language.clone(),
                    title: s.title.clone(),
                    action: TrackAction::TranscodeAudioAac,
                    reason: Some(format!(
                        "Transcode {} → AAC (MKV muxer cannot copy)",
                        s.codec_name
                    )),
                    is_attached_pic: false,
                    causes_lossy_conversion: true,
                    causes_omission: false,
                });
                mapped_streams.push((
                    s.index,
                    TrackAction::TranscodeAudioAac,
                    Some(format!("a:{out_audio_idx}")),
                ));
                out_audio_idx += 1;
            } else if overrides.allow_mp4_audio_aac_fallback || force_all {
                tracks.push(TrackDecision {
                    stream_index: s.index,
                    codec_type: s.codec_type.clone(),
                    codec_name: s.codec_name.clone(),
                    language: s.language.clone(),
                    title: s.title.clone(),
                    action: TrackAction::TranscodeAudioAac,
                    reason: Some(format!("Transcode {} → AAC for MP4", s.codec_name)),
                    is_attached_pic: false,
                    causes_lossy_conversion: true,
                    causes_omission: false,
                });
                mapped_streams.push((
                    s.index,
                    TrackAction::TranscodeAudioAac,
                    Some(format!("a:{out_audio_idx}")),
                ));
                out_audio_idx += 1;
            } else if overrides.omit_incompatible_tracks || force_all {
                tracks.push(TrackDecision {
                    stream_index: s.index,
                    codec_type: s.codec_type.clone(),
                    codec_name: s.codec_name.clone(),
                    language: s.language.clone(),
                    title: s.title.clone(),
                    action: TrackAction::Omit,
                    reason: Some(format!("Omitted incompatible MP4 audio ({})", s.codec_name)),
                    is_attached_pic: false,
                    causes_lossy_conversion: false,
                    causes_omission: true,
                });
            } else {
                issues.push(CompatIssue {
                    kind: CompatIssueKind::Mp4IncompatibleAudio,
                    stream_index: Some(s.index),
                    summary: format!("MP4 does not accept '{}' audio directly", s.codec_name),
                    details: format!(
                        "Stream #{} ({}) cannot be copied into MP4 cleanly. Use MKV to copy lossless/bitstream audio unchanged, or opt in to AAC conversion.",
                        s.index, s.codec_name
                    ),
                    can_use_mkv: true,
                    can_remux: false,
                    can_opt_in_fallback: true,
                    fallback_description: Some(format!("Transcode {} audio to AAC (lossy)", s.codec_name)),
                });
                tracks.push(TrackDecision {
                    stream_index: s.index,
                    codec_type: s.codec_type.clone(),
                    codec_name: s.codec_name.clone(),
                    language: s.language.clone(),
                    title: s.title.clone(),
                    action: TrackAction::Copy,
                    reason: Some("Blocked: incompatible with MP4".to_string()),
                    is_attached_pic: false,
                    causes_lossy_conversion: false,
                    causes_omission: false,
                });
            }
        } else if s.codec_type == "subtitle" {
            match recipe.container {
                ContainerFormat::Mkv => {
                    tracks.push(TrackDecision {
                        stream_index: s.index,
                        codec_type: s.codec_type.clone(),
                        codec_name: s.codec_name.clone(),
                        language: s.language.clone(),
                        title: s.title.clone(),
                        action: TrackAction::Copy,
                        reason: Some("Copy subtitles".to_string()),
                        is_attached_pic: false,
                        causes_lossy_conversion: false,
                        causes_omission: false,
                    });
                    mapped_streams.push((
                        s.index,
                        TrackAction::Copy,
                        Some(format!("s:{out_sub_idx}")),
                    ));
                    out_sub_idx += 1;
                }
                ContainerFormat::Mp4 => {
                    let lower = s.codec_name.to_ascii_lowercase();
                    if lower == "mov_text" {
                        tracks.push(TrackDecision {
                            stream_index: s.index,
                            codec_type: s.codec_type.clone(),
                            codec_name: s.codec_name.clone(),
                            language: s.language.clone(),
                            title: s.title.clone(),
                            action: TrackAction::Copy,
                            reason: Some("Copy mov_text subtitles".to_string()),
                            is_attached_pic: false,
                            causes_lossy_conversion: false,
                            causes_omission: false,
                        });
                        mapped_streams.push((
                            s.index,
                            TrackAction::Copy,
                            Some(format!("s:{out_sub_idx}")),
                        ));
                        out_sub_idx += 1;
                    } else if is_convertible_text_sub(&lower)
                        && (overrides.allow_mp4_sub_mov_text_fallback || force_all)
                    {
                        tracks.push(TrackDecision {
                            stream_index: s.index,
                            codec_type: s.codec_type.clone(),
                            codec_name: s.codec_name.clone(),
                            language: s.language.clone(),
                            title: s.title.clone(),
                            action: TrackAction::ConvertSubMovText,
                            reason: Some(format!(
                                "Convert {} → mov_text (loses styling)",
                                s.codec_name
                            )),
                            is_attached_pic: false,
                            causes_lossy_conversion: true,
                            causes_omission: false,
                        });
                        mapped_streams.push((
                            s.index,
                            TrackAction::ConvertSubMovText,
                            Some(format!("s:{out_sub_idx}")),
                        ));
                        out_sub_idx += 1;
                    } else if overrides.omit_incompatible_tracks || force_all {
                        tracks.push(TrackDecision {
                            stream_index: s.index,
                            codec_type: s.codec_type.clone(),
                            codec_name: s.codec_name.clone(),
                            language: s.language.clone(),
                            title: s.title.clone(),
                            action: TrackAction::Omit,
                            reason: Some(format!(
                                "Omitted incompatible MP4 subtitle ({})",
                                s.codec_name
                            )),
                            is_attached_pic: false,
                            causes_lossy_conversion: false,
                            causes_omission: true,
                        });
                    } else {
                        let convertible = is_convertible_text_sub(&lower);
                        issues.push(CompatIssue {
                            kind: CompatIssueKind::Mp4IncompatibleSubtitle,
                            stream_index: Some(s.index),
                            summary: format!("MP4 cannot copy '{}' subtitles", s.codec_name),
                            details: if convertible {
                                format!(
                                    "Subtitle stream #{} ({}) requires MKV to keep styling/formatting, or explicit conversion to mov_text.",
                                    s.index, s.codec_name
                                )
                            } else {
                                format!(
                                    "Bitmap subtitle stream #{} ({}) cannot be stored in MP4. Use MKV to keep it or omit the track.",
                                    s.index, s.codec_name
                                )
                            },
                            can_use_mkv: true,
                            can_remux: false,
                            can_opt_in_fallback: convertible,
                            fallback_description: if convertible {
                                Some(format!("Convert {} text to mov_text (ASS styling lost)", s.codec_name))
                            } else {
                                None
                            },
                        });
                        tracks.push(TrackDecision {
                            stream_index: s.index,
                            codec_type: s.codec_type.clone(),
                            codec_name: s.codec_name.clone(),
                            language: s.language.clone(),
                            title: s.title.clone(),
                            action: TrackAction::Copy,
                            reason: Some("Blocked: incompatible with MP4".to_string()),
                            is_attached_pic: false,
                            causes_lossy_conversion: false,
                            causes_omission: false,
                        });
                    }
                }
            }
        } else if s.codec_type == "attachment" {
            match recipe.container {
                ContainerFormat::Mkv => {
                    tracks.push(TrackDecision {
                        stream_index: s.index,
                        codec_type: s.codec_type.clone(),
                        codec_name: s.codec_name.clone(),
                        language: s.language.clone(),
                        title: s.title.clone(),
                        action: TrackAction::Copy,
                        reason: Some("Copy attachment (font/asset)".to_string()),
                        is_attached_pic: false,
                        causes_lossy_conversion: false,
                        causes_omission: false,
                    });
                    mapped_streams.push((s.index, TrackAction::Copy, None));
                }
                ContainerFormat::Mp4 => {
                    if overrides.omit_incompatible_tracks || force_all {
                        tracks.push(TrackDecision {
                            stream_index: s.index,
                            codec_type: s.codec_type.clone(),
                            codec_name: s.codec_name.clone(),
                            language: s.language.clone(),
                            title: s.title.clone(),
                            action: TrackAction::Omit,
                            reason: Some("Omitted attachment (unsupported in MP4)".to_string()),
                            is_attached_pic: false,
                            causes_lossy_conversion: false,
                            causes_omission: true,
                        });
                    } else {
                        issues.push(CompatIssue {
                            kind: CompatIssueKind::Mp4IncompatibleAttachment,
                            stream_index: Some(s.index),
                            summary: "MP4 does not support embedded font/file attachments".to_string(),
                            details: format!(
                                "Attachment stream #{} ({}) cannot be muxed into MP4. Use MKV to preserve fonts and attachments.",
                                s.index, s.codec_name
                            ),
                            can_use_mkv: true,
                            can_remux: false,
                            can_opt_in_fallback: false,
                            fallback_description: None,
                        });
                        tracks.push(TrackDecision {
                            stream_index: s.index,
                            codec_type: s.codec_type.clone(),
                            codec_name: s.codec_name.clone(),
                            language: s.language.clone(),
                            title: s.title.clone(),
                            action: TrackAction::Copy,
                            reason: Some("Blocked: attachment unsupported in MP4".to_string()),
                            is_attached_pic: false,
                            causes_lossy_conversion: false,
                            causes_omission: false,
                        });
                    }
                }
            }
        } else {
            // Data / unknown streams (e.g. timecode track tmcd in MOV): omit cleanly without failing if non-essential
            tracks.push(TrackDecision {
                stream_index: s.index,
                codec_type: s.codec_type.clone(),
                codec_name: s.codec_name.clone(),
                language: s.language.clone(),
                title: s.title.clone(),
                action: TrackAction::Omit,
                reason: Some(format!("Omitted non-AV {} stream", s.codec_type)),
                is_attached_pic: false,
                causes_lossy_conversion: false,
                causes_omission: true,
            });
        }
    }

    let tolerant_decode = recipe.tolerant_decode || requires_tolerant_decode(input_path, probe);
    if tolerant_decode && recipe.family == PresetFamily::Archive && overrides_video_timing(recipe) {
        issues.push(CompatIssue {
            kind: CompatIssueKind::UnsupportedVideoFeature,
            stream_index: None,
            summary: "Custom flags can conceal missing video".into(),
            details: TIMING_OVERRIDE_MESSAGE.into(),
            can_use_mkv: false,
            can_remux: false,
            can_opt_in_fallback: false,
            fallback_description: None,
        });
    }
    let is_ready = issues.is_empty();
    let has_omitted_tracks = tracks.iter().any(|t| t.causes_omission);
    let has_approved_conversions = tracks.iter().any(|t| {
        matches!(
            t.action,
            TrackAction::TranscodeAudioAac | TrackAction::ConvertSubMovText
        )
    });

    let apply_deinterlace = (overrides.allow_deinterlace || force_all)
        && encoded_video_source_stream
            .map(stream_is_interlaced)
            .unwrap_or(false);

    let scale_dimensions = if recipe.family == PresetFamily::Archive {
        recipe.max_height.filter(|&mh| mh > 0).and_then(|mh| {
            let s = encoded_video_source_stream?;
            let (mut w, mut h) = (s.width?, s.height?);
            if !preserve_rotation
                && matches!(s.rotation.map(|r| r.rem_euclid(360)), Some(90 | 270))
            {
                std::mem::swap(&mut w, &mut h);
            }
            crate::models::compute_downsample_dimensions(w, h, mh)
        })
    } else {
        None
    };
    let target_dimensions = scale_dimensions.map(|(tw, th)| {
        if recipe.video_transform.swaps_dimensions() {
            (th, tw)
        } else {
            (tw, th)
        }
    });

    let muxer = recipe.container.muxer().to_string();
    let argv = assemble_ffmpeg_argv(
        input_path,
        "${UNIQUE_PARTIAL}",
        recipe,
        tolerant_decode,
        &tracks,
        &mapped_streams,
        target_pix_fmt.as_deref(),
        scale_dimensions,
        preserve_rotation,
        apply_deinterlace,
        apply_hdr_to_sdr,
        encoded_video_source_stream,
    );
    let printable_command = format!("ffmpeg {}", shell_join_preview(&argv));

    TrackPlan {
        tracks,
        issues,
        is_ready,
        has_omitted_tracks,
        has_approved_conversions,
        argv,
        printable_command,
        target_pix_fmt,
        target_dimensions,
        preserve_rotation,
        muxer,
    }
}

/// Builds the live printable FFmpeg command for an `EncodeRecipe`, using a real job's
/// path, probe, and overrides when provided, or a representative 1080p SDR H.264 + AAC
/// sample input otherwise. Reuses `build_track_plan` directly so preview output never
/// drifts from actual execution.
pub fn build_recipe_preview_command(
    recipe: &EncodeRecipe,
    input_path: Option<&Path>,
    probe: Option<&ProbeResult>,
    overrides: Option<&CompatOverrides>,
) -> String {
    let path = input_path.unwrap_or_else(|| Path::new("<input.mp4>"));
    let default_overrides = CompatOverrides::default();
    let eff_overrides = overrides.unwrap_or(&default_overrides);
    if let Some(p) = probe {
        return build_track_plan(path, p, recipe, eff_overrides).printable_command;
    }
    let sample = ProbeResult {
        format: FormatInfo {
            format_name: "mov,mp4".to_string(),
            format_long_name: Some("QuickTime / MOV".to_string()),
            duration_secs: Some(60.0),
            size_bytes: Some(10_000_000),
            bit_rate: Some(1_400_000),
            tags: HashMap::new(),
        },
        streams: vec![
            StreamInfo {
                index: 0,
                codec_type: "video".to_string(),
                codec_name: "h264".to_string(),
                codec_long_name: None,
                profile: Some("High".to_string()),
                width: Some(1920),
                height: Some(1080),
                sample_aspect_ratio: None,
                display_aspect_ratio: None,
                pix_fmt: Some("yuv420p".to_string()),
                bit_depth: Some(8),
                color_range: Some("tv".to_string()),
                color_space: Some("bt709".to_string()),
                color_transfer: Some("bt709".to_string()),
                color_primaries: Some("bt709".to_string()),
                field_order: Some("progressive".to_string()),
                r_frame_rate: Some("24/1".to_string()),
                avg_frame_rate: Some("24/1".to_string()),
                is_vfr: false,
                time_base: None,
                duration_secs: Some(60.0),
                bit_rate: Some(1_200_000),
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
            },
            StreamInfo {
                index: 1,
                codec_type: "audio".to_string(),
                codec_name: "aac".to_string(),
                codec_long_name: None,
                profile: Some("LC".to_string()),
                width: None,
                height: None,
                sample_aspect_ratio: None,
                display_aspect_ratio: None,
                pix_fmt: None,
                bit_depth: None,
                color_range: None,
                color_space: None,
                color_transfer: None,
                color_primaries: None,
                field_order: None,
                r_frame_rate: None,
                avg_frame_rate: None,
                is_vfr: false,
                time_base: None,
                duration_secs: Some(60.0),
                bit_rate: Some(192_000),
                channels: Some(2),
                channel_layout: Some("stereo".to_string()),
                sample_rate: Some(48000),
                nb_frames: None,
                language: None,
                title: None,
                rotation: None,
                side_data_types: Vec::new(),
                disposition: DispositionInfo::default(),
                tags: HashMap::new(),
            },
        ],
        chapters: Vec::new(),
    };
    build_track_plan(path, &sample, recipe, eff_overrides).printable_command
}

#[allow(clippy::too_many_arguments)]
fn assemble_ffmpeg_argv(
    input_path: &Path,
    output_placeholder: &str,
    recipe: &EncodeRecipe,
    tolerant_decode: bool,
    tracks: &[TrackDecision],
    mapped_streams: &[(usize, TrackAction, Option<String>)],
    target_pix_fmt: Option<&str>,
    target_dimensions: Option<(u32, u32)>,
    preserve_rotation: bool,
    apply_deinterlace: bool,
    apply_hdr_to_sdr: bool,
    encoded_video: Option<&StreamInfo>,
) -> Vec<String> {
    let mut args = vec!["-hide_banner".to_string(), "-n".to_string()];
    if !tolerant_decode {
        args.push("-xerror".to_string());
    }
    args.extend([
        "-nostats".to_string(),
        "-progress".to_string(),
        "pipe:1".to_string(),
        "-protocol_whitelist".to_string(),
        "file,pipe".to_string(),
    ]);
    if tolerant_decode {
        args.push("-err_detect".to_string());
        args.push("ignore_err".to_string());
        args.push("-fflags".to_string());
        // Avoid +discardcorrupt here: dropping flagged keyframes/reference packets in legacy
        // codecs like indeo5 or rv40 can stall the decoder on a frozen frame for the rest of the GOP.
        args.push("+genpts".to_string());
        args.push("-max_error_rate".to_string());
        args.push("1.0".to_string());
    } else {
        args.push("-fflags".to_string());
        args.push("+genpts".to_string());
    }

    if preserve_rotation && recipe.family == PresetFamily::Archive {
        args.push("-noautorotate".to_string());
    }

    args.push("-i".to_string());
    args.push(input_path.to_string_lossy().to_string());

    for (idx, _, _) in mapped_streams {
        args.push("-map".to_string());
        args.push(format!("0:{idx}"));
    }

    args.push("-map_metadata".to_string());
    args.push("0".to_string());
    args.push("-map_chapters".to_string());
    args.push("0".to_string());
    args.push("-c".to_string());
    args.push("copy".to_string());

    if recipe.family == PresetFamily::Archive {
        let mut vid_ordinal = 0usize;
        for (idx, action, _) in mapped_streams {
            if matches!(action, TrackAction::EncodeVideo) {
                break;
            }
            if let Some(ev) = encoded_video {
                if *idx != ev.index {
                    // Check if earlier mapped stream is a cover art (attached_pic) which also uses v:N
                    if tracks.iter().any(|t| {
                        t.stream_index == *idx && (t.codec_type == "video" || t.is_attached_pic)
                    }) {
                        vid_ordinal += 1;
                    }
                }
            }
        }
        let v_spec = format!("v:{vid_ordinal}");

        let encoder = recipe.codec.encoder_name();
        args.push(format!("-c:{v_spec}"));
        args.push(encoder.to_string());

        match recipe.codec {
            VideoCodec::Hevc => {
                args.push(format!("-preset:{v_spec}"));
                args.push(recipe.effort.clone());
                args.push(format!("-crf:{v_spec}"));
                args.push(recipe.crf.to_string());
                if let Some(ref tune) = recipe.tune {
                    let t = tune.trim();
                    if !t.is_empty() {
                        args.push(format!("-tune:{v_spec}"));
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
                    args.push(format!("-tag:{v_spec}"));
                    args.push("hvc1".to_string());
                }
            }
            VideoCodec::Av1 => {
                args.push(format!("-preset:{v_spec}"));
                args.push(recipe.effort.clone());
                args.push(format!("-crf:{v_spec}"));
                args.push(recipe.crf.to_string());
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
        }

        if let Some(vf_chain) = build_video_filter_chain(
            recipe,
            apply_deinterlace,
            target_dimensions,
            apply_hdr_to_sdr,
        ) {
            args.push(format!("-filter:{v_spec}"));
            args.push(vf_chain);
        }
        if let Some(pf) = target_pix_fmt {
            args.push(format!("-pix_fmt:{v_spec}"));
            args.push(pf.to_string());
        }
        args.push(format!("-fps_mode:{v_spec}"));
        args.push(if tolerant_decode { "vfr" } else { "passthrough" }.to_string());

        if apply_hdr_to_sdr {
            args.push(format!("-color_primaries:{v_spec}"));
            args.push("bt709".to_string());
            args.push(format!("-color_trc:{v_spec}"));
            args.push("bt709".to_string());
            args.push(format!("-colorspace:{v_spec}"));
            args.push("bt709".to_string());
            args.push(format!("-color_range:{v_spec}"));
            args.push("tv".to_string());
        } else if let Some(ev) = encoded_video {
            if let Some(ref cp) = ev.color_primaries {
                if cp != "unknown" {
                    args.push(format!("-color_primaries:{v_spec}"));
                    args.push(cp.clone());
                }
            }
            if let Some(ref ct) = ev.color_transfer {
                if ct != "unknown" {
                    args.push(format!("-color_trc:{v_spec}"));
                    args.push(ct.clone());
                }
            }
            if let Some(ref cs) = ev.color_space {
                if cs != "unknown" {
                    args.push(format!("-colorspace:{v_spec}"));
                    args.push(cs.clone());
                }
            }
            if let Some(ref cr) = ev.color_range {
                if cr != "unknown" {
                    args.push(format!("-color_range:{v_spec}"));
                    args.push(cr.clone());
                }
            }
        }
    }

    for (_, action, out_spec) in mapped_streams {
        if let Some(spec) = out_spec {
            match action {
                TrackAction::TranscodeAudioAac => {
                    args.push(format!("-c:{spec}"));
                    args.push("aac".to_string());
                    args.push(format!("-b:{spec}"));
                    args.push("192k".to_string());
                }
                TrackAction::ConvertSubMovText => {
                    args.push(format!("-c:{spec}"));
                    args.push("mov_text".to_string());
                }
                _ => {}
            }
        }
    }

    let extra_flags = recipe.parsed_custom_flags();
    if !extra_flags.is_empty() {
        args.extend(extra_flags);
    }

    args.push("-avoid_negative_ts".to_string());
    args.push("make_zero".to_string());

    if recipe.container == ContainerFormat::Mp4 {
        args.push("-movflags".to_string());
        args.push("+faststart".to_string());
    }

    args.push("-f".to_string());
    args.push(recipe.container.muxer().to_string());
    args.push(output_placeholder.to_string());
    args
}

pub fn materialize_argv(template: &[String], partial_path: &Path) -> Vec<String> {
    let p_str = partial_path.to_string_lossy().to_string();
    template
        .iter()
        .map(|arg| {
            if arg == "${UNIQUE_PARTIAL}" {
                p_str.clone()
            } else {
                arg.clone()
            }
        })
        .collect()
}

fn is_mkv_compatible_audio(codec: &str) -> bool {
    !matches!(
        codec.to_ascii_lowercase().as_str(),
        "cook" | "sipr" | "ra_144" | "ra_288" | "atrac3" | "atrc" | "ralf"
    )
}

fn is_mp4_compatible_audio(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "aac" | "ac3" | "eac3" | "mp3" | "alac" | "flac" | "mp2" | "opus"
    )
}

fn is_convertible_text_sub(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "text" | "mov_text"
    )
}

fn shell_join_preview(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            if a.contains(' ') || a.contains('"') || a.contains('\'') {
                format!("\"{}\"", a.replace('"', "\\\""))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Resolve a non-colliding destination path mirroring relative subdirectories,
/// preserving stems with internal dots, handling Windows reserved names & length limits,
/// and never aliasing the input path.
pub fn resolve_destination_path(
    input_path: &Path,
    source_rel_path: &Path,
    dest_root: &Path,
    recipe: &EncodeRecipe,
    reserved_ci: &mut HashSet<String>,
) -> PathBuf {
    resolve_destination_path_with_config(
        input_path,
        source_rel_path,
        dest_root,
        recipe,
        &OutputConfig::default(),
        reserved_ci,
    )
    .unwrap_or_else(|_| {
        let parent = dest_root.to_path_buf();
        parent.join(format!(
            "video.{}.{}",
            recipe.filename_tag(),
            recipe.container.ext()
        ))
    })
}

/// Apply optional regex find/replace to a filename stem.
pub fn apply_output_regex_to_stem(stem: &str, cfg: &OutputConfig) -> Result<String, String> {
    let find = cfg.regex_find.as_deref().unwrap_or("").trim();
    if find.is_empty() {
        return Ok(stem.to_string());
    }
    let re = regex::Regex::new(find).map_err(|e| format!("Invalid output filename regex: {e}"))?;
    let rep = cfg.regex_replace.as_deref().unwrap_or("");
    let replaced = re.replace_all(stem, rep).to_string();
    let trimmed = replaced.trim();
    if trimmed.is_empty() {
        Ok(stem.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

/// Lexically normalize `.` and `..` segments without hitting the filesystem,
/// so expressions like `$sourceFilePath/../foo.mkv` or `$sourceFolder/../foo.mkv` resolve cleanly.
fn normalize_lexical_path(raw: &str, anchor_if_relative: &Path) -> PathBuf {
    let mut normalized = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch == '\\' {
            normalized.push('/');
        } else {
            normalized.push(ch);
        }
    }
    let candidate = Path::new(&normalized);
    let base = if candidate.is_absolute() || raw.starts_with("\\\\") {
        PathBuf::from(raw)
    } else {
        anchor_if_relative.join(candidate)
    };

    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    let mut has_root = false;
    let mut prefix_comp: Option<std::ffi::OsString> = None;
    for comp in base.components() {
        match comp {
            Component::Prefix(p) => {
                prefix_comp = Some(p.as_os_str().to_os_string());
            }
            Component::RootDir => {
                has_root = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if let Some(last) = stack.last() {
                    if last != ".." {
                        stack.pop();
                    } else if !has_root {
                        stack.push(std::ffi::OsString::from(".."));
                    }
                } else if !has_root {
                    stack.push(std::ffi::OsString::from(".."));
                }
            }
            Component::Normal(seg) => {
                stack.push(seg.to_os_string());
            }
        }
    }

    let mut out = PathBuf::new();
    if let Some(p) = prefix_comp {
        out.push(p);
    }
    if has_root {
        out.push(std::path::MAIN_SEPARATOR_STR);
    }
    for seg in stack {
        out.push(seg);
    }
    out
}

/// Evaluate raw target directory and base filename (before collision numbering) for the given config.
pub fn evaluate_output_target(
    input_path: &Path,
    source_rel_path: &Path,
    dest_root: &Path,
    recipe: &EncodeRecipe,
    output_config: &OutputConfig,
) -> Result<(PathBuf, String, String), String> {
    let raw_stem = input_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "video".to_string());
    let transformed_stem = apply_output_regex_to_stem(&raw_stem, output_config)?;
    let safe_stem = sanitize_path_segment(&transformed_stem);
    let raw_safe_stem = sanitize_path_segment(&raw_stem);
    let src_ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_string();
    let ext = recipe.container.ext().to_string();
    let tag = recipe.filename_tag();

    if output_config.mode == OutputMode::ReplaceOriginal {
        let src_dir = input_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        return Ok((src_dir, safe_stem, ext));
    }

    let rel_parent = source_rel_path.parent().unwrap_or_else(|| Path::new(""));
    let mut sanitized_rel_dir = PathBuf::new();
    for comp in rel_parent.components() {
        if let Component::Normal(seg) = comp {
            sanitized_rel_dir.push(sanitize_path_segment(&seg.to_string_lossy()));
        }
    }

    let tmpl = output_config.path_template.as_deref().unwrap_or("").trim();

    if !tmpl.is_empty() {
        let src_folder = input_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_string_lossy()
            .to_string();
        let src_file_path = input_path.to_string_lossy().to_string();
        let src_file_name = format!("{safe_stem}.{ext}");
        let src_file_name_orig = if src_ext.is_empty() {
            raw_safe_stem.clone()
        } else {
            format!("{raw_safe_stem}.{src_ext}")
        };
        let rel_dir_str = sanitized_rel_dir.to_string_lossy().to_string();
        let dest_root_str = dest_root.to_string_lossy().to_string();
        let crf_str = recipe.crf.to_string();
        let codec_str = recipe.codec.short_tag().to_string();

        // Replace longest tokens first, supporting both `${var}` and `$var` syntax.
        let tokens: &[(&str, &str)] = &[
            ("rawSourceFileNameStem", raw_safe_stem.as_str()),
            ("sourceFileNameStem", safe_stem.as_str()),
            ("sourceFileNameOrig", src_file_name_orig.as_str()),
            ("sourceFileName", src_file_name.as_str()),
            ("sourceFilePath", src_file_path.as_str()),
            ("sourceFolder", src_folder.as_str()),
            ("sourceExt", src_ext.as_str()),
            ("destRoot", dest_root_str.as_str()),
            ("relDir", rel_dir_str.as_str()),
            ("container", ext.as_str()),
            ("codec", codec_str.as_str()),
            ("stem", safe_stem.as_str()),
            ("crf", crf_str.as_str()),
            ("tag", tag.as_str()),
            ("ext", ext.as_str()),
        ];

        let mut expanded = tmpl.to_string();
        for (name, val) in tokens {
            let braced = format!("${{{name}}}");
            let plain = format!("${name}");
            expanded = expanded.replace(&braced, val).replace(&plain, val);
        }

        let norm = normalize_lexical_path(&expanded, dest_root);
        let target_dir = norm
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(dest_root)
            .to_path_buf();
        let final_ext = norm
            .extension()
            .and_then(|e| e.to_str())
            .filter(|s| !s.is_empty())
            .map(sanitize_path_segment)
            .unwrap_or_else(|| ext.clone());
        let final_stem = norm
            .file_stem()
            .map(|s| sanitize_path_segment(&s.to_string_lossy()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| safe_stem.clone());

        return Ok((target_dir, final_stem, final_ext));
    }

    // Default template-less layout: keep all outputs for a tab in one flat folder
    // (`dest_root`) instead of mirroring every nested source subfolder.
    let target_dir = dest_root.to_path_buf();
    let base_name = format!("{safe_stem}.{tag}");
    Ok((target_dir, base_name, ext))
}

/// Legacy destination target evaluator preserving the pre-flat mirrored subfolder
/// (`dest_root.join(&sanitized_rel_dir)`). Used exclusively when re-associating
/// previously encoded/leaked outputs created under the old default layout.
pub fn evaluate_output_target_legacy(
    input_path: &Path,
    source_rel_path: &Path,
    dest_root: &Path,
    recipe: &EncodeRecipe,
    output_config: &OutputConfig,
) -> Result<(PathBuf, String, String), String> {
    let tmpl = output_config.path_template.as_deref().unwrap_or("").trim();
    if output_config.mode == OutputMode::ReplaceOriginal || !tmpl.is_empty() {
        return evaluate_output_target(input_path, source_rel_path, dest_root, recipe, output_config);
    }
    let raw_stem = input_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "video".to_string());
    let transformed_stem = apply_output_regex_to_stem(&raw_stem, output_config)?;
    let safe_stem = sanitize_path_segment(&transformed_stem);
    let ext = recipe.container.ext().to_string();
    let tag = recipe.filename_tag();

    let rel_parent = source_rel_path.parent().unwrap_or_else(|| Path::new(""));
    let mut sanitized_rel_dir = PathBuf::new();
    for comp in rel_parent.components() {
        if let Component::Normal(seg) = comp {
            sanitized_rel_dir.push(sanitize_path_segment(&seg.to_string_lossy()));
        }
    }
    let target_dir = dest_root.join(&sanitized_rel_dir);
    let base_name = format!("{safe_stem}.{tag}");
    Ok((target_dir, base_name, ext))
}

/// Resolve destination path supporting OutputMode (TemplateFolder vs ReplaceOriginal),
/// custom path templates (`$sourceFolder/encoded/$sourceFileName`, etc.), and filename regex.
pub fn resolve_destination_path_with_config(
    input_path: &Path,
    source_rel_path: &Path,
    dest_root: &Path,
    recipe: &EncodeRecipe,
    output_config: &OutputConfig,
    reserved_ci: &mut HashSet<String>,
) -> Result<PathBuf, String> {
    resolve_destination_path_with_reserved_prefix(
        input_path, source_rel_path, dest_root, recipe, output_config, reserved_ci, None,
    )
}

/// Use within one batch whose reservation set only grows. Files encountered on
/// disk are NOT memoized: an earlier suffix may become available after a removal.
pub(crate) fn resolve_destination_path_with_reserved_prefix(
    input_path: &Path,
    source_rel_path: &Path,
    dest_root: &Path,
    recipe: &EncodeRecipe,
    output_config: &OutputConfig,
    reserved_ci: &mut HashSet<String>,
    reserved_prefixes: Option<&mut std::collections::HashMap<String, u32>>,
) -> Result<PathBuf, String> {
    let (target_dir, mut base_name, ext) = evaluate_output_target(
        input_path,
        source_rel_path,
        dest_root,
        recipe,
        output_config,
    )?;

    // Enforce conservative component & Windows MAX_PATH margin (240 chars)
    let max_dir_len = target_dir.to_string_lossy().len();
    if max_dir_len + base_name.len() + ext.len() + 12 > 240 {
        let allowed_base = 240usize
            .saturating_sub(max_dir_len + ext.len() + 16)
            .max(12);
        base_name = base_name.chars().take(allowed_base).collect();
    }

    if output_config.mode == OutputMode::ReplaceOriginal {
        let candidate = target_dir.join(format!("{base_name}.{ext}"));
        reserved_ci.insert(candidate.to_string_lossy().to_ascii_lowercase());
        return Ok(candidate);
    }

    let input_canon = input_path.canonicalize().ok();

    let base_key = reserved_prefixes.as_ref().map(|_| {
        target_dir
            .join(format!("{base_name}.{ext}"))
            .to_string_lossy()
            .to_ascii_lowercase()
    });
    let mut contiguous = reserved_prefixes
        .as_ref()
        .zip(base_key.as_ref())
        .and_then(|(prefixes, key)| prefixes.get(key))
        .copied()
        .unwrap_or(0);
    for n in contiguous..10_000 {
        let file_name = if n == 0 {
            format!("{base_name}.{ext}")
        } else {
            format!("{base_name} ({n}).{ext}")
        };
        let candidate = target_dir.join(&file_name);
        let ci_key = candidate.to_string_lossy().to_ascii_lowercase();
        if reserved_ci.contains(&ci_key) {
            if n == contiguous {
                contiguous += 1;
            }
            continue;
        }
        if candidate.exists() {
            continue;
        }
        if let Some(ref ic) = input_canon {
            if let Ok(cc) = candidate.canonicalize() {
                if &cc == ic {
                    continue;
                }
            } else if candidate == input_path {
                continue;
            }
        }
        reserved_ci.insert(ci_key);
        if n == contiguous {
            contiguous += 1;
        }
        // Avoid an entry for every unique target (the common case).
        if contiguous >= 4 {
            if let Some((prefixes, key)) = reserved_prefixes.zip(base_key) {
                prefixes.insert(key, contiguous);
            }
        }
        return Ok(candidate);
    }

    if contiguous >= 4 {
        if let Some((prefixes, key)) = reserved_prefixes.zip(base_key) {
            prefixes.insert(key, contiguous);
        }
    }
    let fallback = target_dir.join(format!("{base_name}.{}.{ext}", uuid::Uuid::new_v4()));
    reserved_ci.insert(fallback.to_string_lossy().to_ascii_lowercase());
    Ok(fallback)
}

/// Derive destination root from an existing job's destination path.
/// For legacy mirrored layouts, strips the trailing mirrored `source_rel_path`
/// directory suffix; for the flat per-tab default layout, returns `dest_path.parent()`.
pub fn derive_destination_root_from_job(dest_path: &Path, source_rel_path: &Path) -> PathBuf {
    let root = dest_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    if let Some(rel_parent) = source_rel_path.parent() {
        let mut sanitized_rel_dir = PathBuf::new();
        for comp in rel_parent.components() {
            if let Component::Normal(seg) = comp {
                sanitized_rel_dir.push(sanitize_path_segment(&seg.to_string_lossy()));
            }
        }
        if !sanitized_rel_dir.as_os_str().is_empty() && root.ends_with(&sanitized_rel_dir) {
            let mut stripped = root.clone();
            let depth = sanitized_rel_dir.components().count();
            for _ in 0..depth {
                if !stripped.pop() {
                    return root;
                }
            }
            return stripped;
        }
    }
    root
}

pub fn sanitize_path_segment(seg: &str) -> String {
    let mut cleaned: String = seg
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    cleaned = cleaned.trim_end_matches(['.', ' ']).to_string();
    if cleaned.is_empty() {
        cleaned = "item".to_string();
    }
    let upper_stem = cleaned.split('.').next().unwrap_or("").to_ascii_uppercase();
    let is_win_reserved = matches!(
        upper_stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_win_reserved {
        format!("_{cleaned}")
    } else {
        cleaned
    }
}

#[cfg(test)]
mod batch_destination_tests {
    use super::*;

    #[test]
    fn reservation_prefix_matches_sequential_resolution_and_rechecks_disk_gaps() {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("input.mp4");
        let relative = Path::new("input.mp4");
        let dest = root.path().join("dest");
        std::fs::create_dir(&dest).unwrap();
        let recipe = EncodeRecipe::archive_balanced_default();
        let config = OutputConfig::default();
        let mut original = HashSet::new();
        let mut batched = HashSet::new();
        let mut prefixes = Default::default();
        let n0 = resolve_destination_path_with_config(
            &input, relative, &dest, &recipe, &config, &mut HashSet::new(),
        ).unwrap();
        std::fs::write(&n0, b"existing output").unwrap();
        for i in 0..32 {
            if i == 10 {
                std::fs::remove_file(&n0).unwrap();
            }
            let expected = resolve_destination_path_with_config(
                &input, relative, &dest, &recipe, &config, &mut original,
            ).unwrap();
            let actual = resolve_destination_path_with_reserved_prefix(
                &input, relative, &dest, &recipe, &config, &mut batched, Some(&mut prefixes),
            ).unwrap();
            assert_eq!(expected, actual);
            if i < 10 {
                assert_ne!(actual, n0);
            } else if i == 10 {
                assert_eq!(actual, n0, "a slot occupied only on disk can become available");
            }
        }
        assert_eq!(original, batched);
        assert_eq!(prefixes.values().copied().collect::<Vec<_>>(), [32]);
    }

    #[test]
    #[ignore = "manual same-basename destination benchmark"]
    fn benchmark_same_basename_reservations() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("same.mp4");
        std::fs::write(&source, b"input").unwrap();
        let dest = dir.path().join("dest");
        std::fs::create_dir(&dest).unwrap();
        let recipe = EncodeRecipe::archive_balanced_default();
        let config = OutputConfig::default();
        let run = |batched: bool| {
            let mut reserved = HashSet::new();
            let mut prefixes = Default::default();
            let start = std::time::Instant::now();
            for _ in 0..1_500 {
                resolve_destination_path_with_reserved_prefix(
                    &source, Path::new("same.mp4"), &dest, &recipe, &config, &mut reserved,
                    batched.then_some(&mut prefixes),
                ).unwrap();
            }
            (reserved, start.elapsed())
        };
        let (baseline, before) = run(false);
        let (candidate, after) = run(true);
        assert_eq!(baseline.len(), 1_500);
        assert_eq!(baseline, candidate);
        eprintln!("1500 same-basename reservations: {:.2} -> {:.2} ms",
            before.as_secs_f64() * 1000.0, after.as_secs_f64() * 1000.0);
    }
}

#[cfg(test)]
mod fgs_denoise_tests {
    use super::*;
    use crate::models::{
        ContainerFormat, DispositionInfo, FormatInfo, PresetFamily, PresetVariant, ProbeResult,
        StreamInfo, VideoCodec,
    };
    use std::collections::HashMap;

    fn sample_probe() -> ProbeResult {
        ProbeResult {
            format: FormatInfo {
                format_name: "mov,mp4".to_string(),
                format_long_name: Some("QuickTime / MOV".to_string()),
                duration_secs: Some(60.0),
                size_bytes: Some(10_000_000),
                bit_rate: Some(1_300_000),
                tags: HashMap::new(),
            },
            streams: vec![StreamInfo {
                index: 0,
                codec_type: "video".to_string(),
                codec_name: "h264".to_string(),
                codec_long_name: None,
                profile: Some("High".to_string()),
                width: Some(1920),
                height: Some(1080),
                sample_aspect_ratio: None,
                display_aspect_ratio: None,
                pix_fmt: Some("yuv420p".to_string()),
                bit_depth: Some(8),
                color_range: Some("tv".to_string()),
                color_space: Some("bt709".to_string()),
                color_transfer: Some("bt709".to_string()),
                color_primaries: Some("bt709".to_string()),
                field_order: Some("progressive".to_string()),
                r_frame_rate: Some("24/1".to_string()),
                avg_frame_rate: Some("24/1".to_string()),
                is_vfr: false,
                time_base: None,
                duration_secs: Some(60.0),
                bit_rate: Some(1_200_000),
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
        }
    }

    #[test]
    fn video_selection_must_map_a_real_angle_even_for_remux_and_fallbacks() {
        let mut probe = sample_probe();
        let mut second = probe.streams[0].clone();
        second.index = 4;
        probe.streams.push(second);
        let mut cover = probe.streams[0].clone();
        cover.index = 9;
        cover.disposition.attached_pic = 1;
        probe.streams.push(cover);

        for family in [PresetFamily::Archive, PresetFamily::Remux] {
            let recipe = EncodeRecipe::default_for(
                family,
                PresetVariant::Balanced,
                VideoCodec::Hevc,
                ContainerFormat::Mkv,
            );
            let plan_for = |index, force| {
                let ov = CompatOverrides {
                    selected_video_stream: index,
                    force_override_gates: force,
                    ..CompatOverrides::default()
                };
                build_track_plan(Path::new("/tmp/angles.mkv"), &probe, &recipe, &ov)
            };
            for (index, force) in [(None, false), (Some(9), true), (Some(7), false)] {
                let blocked = plan_for(index, force);
                assert!(!blocked.is_ready);
                assert!(blocked.issues.iter().any(|issue| {
                    issue.kind == CompatIssueKind::MultipleMovingVideoStreams
                        && !issue.can_remux && !issue.can_opt_in_fallback
                }));
            }
            for (index, force, expected) in [(Some(4), false, 4), (None, true, 0)] {
                let ready = plan_for(index, force);
                assert!(ready.is_ready, "{:?}", ready.issues);
                let mapped: Vec<_> = ready.tracks.iter()
                    .filter(|t| t.codec_type == "video" && !t.is_attached_pic && t.action != TrackAction::Omit)
                    .map(|t| t.stream_index)
                    .collect();
                assert_eq!(mapped, vec![expected]);
            }
        }
    }

    #[test]
    fn missing_video_and_stale_explicit_selection_are_not_soft_gates() {
        let mut probe = sample_probe();
        let mut recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Hevc,
            ContainerFormat::Mkv,
        );
        recipe.compat_overrides.force_override_gates = true;
        let mut ov = CompatOverrides::default();
        ov.selected_video_stream = Some(2);
        let path = Path::new("/tmp/cover.mkv");
        assert!(!build_track_plan(path, &probe, &recipe, &ov).is_ready);
        probe.streams[0].disposition.attached_pic = 1;
        let blocked = build_track_plan(path, &probe, &recipe, &ov);
        assert!(!blocked.is_ready);
        assert!(blocked.issues.iter().any(|issue| issue.kind == CompatIssueKind::NoVideoStream));
    }

    #[test]
    fn av1_fgs_emits_svtav1_params() {
        let probe = sample_probe();
        let mut recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Av1,
            ContainerFormat::Mkv,
        );
        recipe.film_grain = Some(15);
        recipe.film_grain_denoise = true;
        let plan = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        let idx = plan
            .argv
            .iter()
            .position(|a| a == "-svtav1-params")
            .expect("expected -svtav1-params");
        assert_eq!(plan.argv[idx + 1], "film-grain=15:film-grain-denoise=1");

        recipe.film_grain = Some(8);
        recipe.film_grain_denoise = false;
        let plan2 = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        let idx2 = plan2
            .argv
            .iter()
            .position(|a| a == "-svtav1-params")
            .expect("expected -svtav1-params");
        assert_eq!(plan2.argv[idx2 + 1], "film-grain=8:film-grain-denoise=0");

        // When Pre-Encode Video Denoise is active, SVT-AV1 must force film-grain-denoise=0
        // even if film_grain_denoise is true, avoiding double denoising.
        recipe.film_grain = Some(15);
        recipe.film_grain_denoise = true;
        recipe.denoise_filter = DenoiseFilter::Temporal;
        let plan3 = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        let idx3 = plan3
            .argv
            .iter()
            .position(|a| a == "-svtav1-params")
            .expect("expected -svtav1-params with pre-encode denoise");
        assert_eq!(plan3.argv[idx3 + 1], "film-grain=15:film-grain-denoise=0");
    }

    #[test]
    fn hevc_denoise_combines_with_aq_mode() {
        let probe = sample_probe();
        let mut recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Hevc,
            ContainerFormat::Mkv,
        );
        recipe.aq_mode = Some(3);
        recipe.hevc_denoise = Some(300);
        let plan = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        let idx = plan
            .argv
            .iter()
            .position(|a| a == "-x265-params")
            .expect("expected -x265-params");
        assert_eq!(plan.argv[idx + 1], "aq-mode=3:nr-inter=300:nr-intra=300");
        assert_eq!(plan.argv.iter().filter(|a| *a == "-x265-params").count(), 1);
    }

    #[test]
    fn chroma_speckles_denoise_filter_emits_hqdn3d_vf() {
        let probe = sample_probe();
        let mut recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Hevc,
            ContainerFormat::Mkv,
        );
        recipe.denoise_filter = DenoiseFilter::Temporal;
        let plan_t = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        let idx_t = plan_t
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected -filter:v:0 for temporal");
        assert_eq!(plan_t.argv[idx_t + 1], "atadenoise");

        recipe.denoise_filter = DenoiseFilter::ChromaSpeckles;
        let plan = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        let idx = plan
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected -filter:v:0");
        assert_eq!(plan.argv[idx + 1], "hqdn3d=1.5:6:3:8");

        recipe.denoise_filter = DenoiseFilter::General;
        recipe.max_height = Some(720);
        let plan2 = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        let idx2 = plan2
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected -filter:v:0 with scale+denoise");
        assert!(plan2.argv[idx2 + 1].ends_with(",hqdn3d=1.5:2:4:5"));
    }

    #[test]
    fn video_transform_emits_rotate_and_flip_filters_and_bakes_rotation_metadata() {
        let mut probe = sample_probe();
        let mut recipe = EncodeRecipe::archive_balanced_default();

        for (transform, expected_vf) in [
            (VideoTransform::Rotate90Cw, "transpose=1"),
            (VideoTransform::Rotate180, "hflip,vflip"),
            (VideoTransform::Rotate90Ccw, "transpose=2"),
            (VideoTransform::FlipHorizontal, "hflip"),
            (VideoTransform::FlipVertical, "vflip"),
        ] {
            recipe.video_transform = transform;
            let plan = build_track_plan(
                Path::new("/tmp/in.mp4"),
                &probe,
                &recipe,
                &CompatOverrides::default(),
            );
            let idx = plan
                .argv
                .iter()
                .position(|a| a == "-filter:v:0")
                .expect("expected -filter:v:0");
            assert_eq!(plan.argv[idx + 1], expected_vf);
        }

        // Rotation-tagged 4K source + max_height 1080 + Rotate90Cw:
        // drops -noautorotate so FFmpeg auto-orients first (2160x3840 -> scale 1080x1920 -> transpose=1 -> 1920x1080).
        probe.streams[0].width = Some(3840);
        probe.streams[0].height = Some(2160);
        probe.streams[0].rotation = Some(90);
        recipe.max_height = Some(1080);
        recipe.video_transform = VideoTransform::Rotate90Cw;
        let plan_rot = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(!plan_rot.preserve_rotation);
        assert!(!plan_rot.argv.iter().any(|a| a == "-noautorotate"));
        let idx = plan_rot
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected -filter:v:0");
        assert_eq!(plan_rot.argv[idx + 1], "scale=1080:1920:flags=lanczos,transpose=1");
        assert_eq!(plan_rot.target_dimensions, Some((1920, 1080)));
    }

    #[test]
    fn tolerant_decode_drops_xerror_and_adds_resilient_input_flags() {
        let probe = sample_probe();
        let mut recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Av1,
            ContainerFormat::Mkv,
        );
        let strict = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(strict.argv.iter().any(|a| a == "-xerror"));
        assert!(!strict.argv.iter().any(|a| a == "-err_detect"));
        let ff_idx = strict.argv.iter().position(|a| a == "-fflags").unwrap();
        assert_eq!(strict.argv[ff_idx + 1], "+genpts");

        recipe.tolerant_decode = true;
        let tolerant = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(!tolerant.argv.iter().any(|a| a == "-xerror"));
        let ed_idx = tolerant
            .argv
            .iter()
            .position(|a| a == "-err_detect")
            .expect("expected -err_detect");
        assert_eq!(tolerant.argv[ed_idx + 1], "ignore_err");
        let ff_idx2 = tolerant.argv.iter().position(|a| a == "-fflags").unwrap();
        assert_eq!(tolerant.argv[ff_idx2 + 1], "+genpts");
        let fps_idx = tolerant.argv.iter().position(|a| a == "-fps_mode:v:0").unwrap();
        assert_eq!(tolerant.argv[fps_idx + 1], "vfr");
        let in_idx = tolerant.argv.iter().position(|a| a == "-i").unwrap();
        assert!(ed_idx < in_idx && ff_idx2 < in_idx);
    }

    #[test]
    fn rmvb_and_rm_demuxer_inputs_auto_enable_tolerant_decode_and_cook_aac_fallback() {
        let mut probe = sample_probe();
        probe.format.format_name = "rm".to_string();
        let mut cook_audio = probe.streams[0].clone();
        cook_audio.index = 1;
        cook_audio.codec_type = "audio".to_string();
        cook_audio.codec_name = "cook".to_string();
        probe.streams.push(cook_audio);
        let recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Hevc,
            ContainerFormat::Mkv,
        );
        assert!(!recipe.tolerant_decode);

        let plan = build_track_plan(
            Path::new("/tmp/movie.rmvb"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(plan.is_ready);
        assert!(!plan.argv.iter().any(|a| a == "-xerror"));
        let ed_idx = plan
            .argv
            .iter()
            .position(|a| a == "-err_detect")
            .expect("expected -err_detect for rmvb");
        assert_eq!(plan.argv[ed_idx + 1], "ignore_err");
        let ff_idx = plan.argv.iter().position(|a| a == "-fflags").unwrap();
        assert_eq!(plan.argv[ff_idx + 1], "+genpts");
        let fps_idx = plan.argv.iter().position(|a| a == "-fps_mode:v:0").unwrap();
        assert_eq!(plan.argv[fps_idx + 1], "vfr");
        // RealAudio cook cannot be stream-copied by FFmpeg's Matroska muxer; must auto-transcode to AAC
        assert!(plan
            .tracks
            .iter()
            .any(|t| t.stream_index == 1 && t.action == TrackAction::TranscodeAudioAac));
        let ca_idx = plan.argv.iter().position(|a| a == "-c:a:0").unwrap();
        assert_eq!(plan.argv[ca_idx + 1], "aac");

        // Extension alone also enables tolerant decode even if format_name differs
        let mp4_probe = sample_probe();
        assert!(requires_tolerant_decode(Path::new("/tmp/clip.RMVB"), &mp4_probe));
        assert!(requires_tolerant_decode(Path::new("/tmp/clip.rm"), &mp4_probe));
        assert!(!requires_tolerant_decode(Path::new("/tmp/clip.mp4"), &mp4_probe));

        // Legacy fragile codecs like indeo5 also auto-enable tolerant decode, -max_error_rate 1.0, and vfr
        let mut indeo_probe = sample_probe();
        indeo_probe.format.format_name = "avi".to_string();
        indeo_probe.streams[0].codec_name = "indeo5".to_string();
        assert!(requires_tolerant_decode(Path::new("/tmp/old.avi"), &indeo_probe));
        let indeo_plan = build_track_plan(
            Path::new("/tmp/old.avi"),
            &indeo_probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(!indeo_plan.argv.iter().any(|a| a == "-xerror"));
        let mer_idx = indeo_plan
            .argv
            .iter()
            .position(|a| a == "-max_error_rate")
            .expect("expected -max_error_rate for indeo5");
        assert_eq!(indeo_plan.argv[mer_idx + 1], "1.0");
        let fps_idx2 = indeo_plan.argv.iter().position(|a| a == "-fps_mode:v:0").unwrap();
        assert_eq!(indeo_plan.argv[fps_idx2 + 1], "vfr");
        for flags in ["-fps_mode:v:0 cfr", "-r 30", "-vsync 1", "-vf fps=30", "-filter:v:0 'fps=24'"] {
            let mut custom = recipe.clone();
            custom.custom_flags = Some(flags.into());
            let blocked = build_track_plan(Path::new("/tmp/old.avi"), &indeo_probe,
                &custom, &CompatOverrides { force_override_gates: true, ..Default::default() });
            assert!(!blocked.is_ready);
            assert!(blocked.issues.iter().any(|i| i.details == TIMING_OVERRIDE_MESSAGE));
        }
        let mut benign = recipe.clone();
        benign.custom_flags = Some("-metadata title=unchanged -filter:a volume=1".into());
        assert!(!overrides_video_timing(&benign));
    }

    #[test]
    fn compute_downsample_dimensions_preserves_aspect_and_never_upscales() {
        use crate::models::compute_downsample_dimensions;

        // 4K landscape -> 1080p
        assert_eq!(
            compute_downsample_dimensions(3840, 2160, 1080),
            Some((1920, 1080))
        );
        // 4K portrait -> 1080x1920 (caps short edge)
        assert_eq!(
            compute_downsample_dimensions(2160, 3840, 1080),
            Some((1080, 1920))
        );
        // Ultrawide 4K -> even width at 1080 height
        assert_eq!(
            compute_downsample_dimensions(3840, 1600, 1080),
            Some((2592, 1080))
        );
        // Already at or below cap -> None (never upscales)
        assert_eq!(compute_downsample_dimensions(1920, 1080, 1080), None);
        assert_eq!(compute_downsample_dimensions(1280, 720, 1080), None);
        // 4K -> 720p
        assert_eq!(
            compute_downsample_dimensions(3840, 2160, 720),
            Some((1280, 720))
        );
    }

    #[test]
    fn build_track_plan_adds_lanczos_scale_filter_when_max_height_caps_4k() {
        let mut probe = sample_probe();
        probe.streams[0].width = Some(3840);
        probe.streams[0].height = Some(2160);

        let mut recipe = EncodeRecipe::archive_balanced_default();
        recipe.max_height = Some(1080);

        let plan = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert_eq!(plan.target_dimensions, Some((1920, 1080)));
        let vf_idx = plan
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected -filter:v:0");
        assert_eq!(plan.argv[vf_idx + 1], "scale=1920:1080:flags=lanczos");
        assert_eq!(recipe.filename_tag(), "hevc.1080p");

        // Smaller input should not add a scale filter
        probe.streams[0].width = Some(1920);
        probe.streams[0].height = Some(1080);
        let untouched = build_track_plan(
            Path::new("/tmp/in.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert_eq!(untouched.target_dimensions, None);
        assert!(!untouched.argv.iter().any(|a| a == "-filter:v:0"));
    }

    #[test]
    fn hdr_gating_supports_sdr_tonemap_and_hdr_output() {
        let mut probe = sample_probe();
        probe.streams[0].pix_fmt = Some("yuv420p10le".to_string());
        probe.streams[0].bit_depth = Some(10);
        probe.streams[0].color_primaries = Some("bt2020".to_string());
        probe.streams[0].color_transfer = Some("smpte2084".to_string());
        probe.streams[0].color_space = Some("bt2020nc".to_string());

        let mut recipe = EncodeRecipe::archive_balanced_default();
        recipe.ten_bit = false;

        // Default: gated
        let gated = build_track_plan(
            Path::new("/tmp/hdr.mp4"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(!gated.is_ready);
        assert_eq!(gated.issues.len(), 1);
        assert!(gated.issues[0].summary.contains("HDR transfer (smpte2084)"));

        // Option 1: Tonemap HDR -> SDR Rec.709
        let sdr_plan = build_track_plan(
            Path::new("/tmp/hdr.mp4"),
            &probe,
            &recipe,
            &CompatOverrides {
                tonemap_hdr_to_sdr: true,
                ..Default::default()
            },
        );
        assert!(sdr_plan.is_ready);
        assert_eq!(sdr_plan.target_pix_fmt.as_deref(), Some("yuv420p"));
        let vf_idx = sdr_plan
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected tonemap -filter:v:0");
        assert!(sdr_plan.argv[vf_idx + 1].contains("tonemap=tonemap=hable"));
        let trc_idx = sdr_plan
            .argv
            .iter()
            .position(|a| a == "-color_trc:v:0")
            .expect("expected -color_trc:v:0");
        assert_eq!(sdr_plan.argv[trc_idx + 1], "bt709");
        assert!(sdr_plan.tracks[0]
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("HDR → SDR"));

        // Option 2: Allow HDR output (10-bit HDR preserved)
        let hdr_plan = build_track_plan(
            Path::new("/tmp/hdr.mp4"),
            &probe,
            &recipe,
            &CompatOverrides {
                allow_hdr_encode: true,
                ..Default::default()
            },
        );
        assert!(hdr_plan.is_ready);
        assert_eq!(hdr_plan.target_pix_fmt.as_deref(), Some("yuv420p10le"));
        assert!(!hdr_plan.argv.iter().any(|a| a == "-filter:v:0"));
        let hdr_trc_idx = hdr_plan
            .argv
            .iter()
            .position(|a| a == "-color_trc:v:0")
            .expect("expected -color_trc:v:0");
        assert_eq!(hdr_plan.argv[hdr_trc_idx + 1], "smpte2084");
    }

    #[test]
    fn recipe_preview_command_reflects_recipe_without_probe_and_with_probe() {
        let mut recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Av1,
            ContainerFormat::Mkv,
        );
        recipe.crf = 30;
        recipe.film_grain = Some(12);
        recipe.denoise_filter = DenoiseFilter::Temporal;

        let sample_cmd = build_recipe_preview_command(&recipe, None, None, None);
        assert!(sample_cmd.starts_with("ffmpeg "));
        assert!(sample_cmd.contains("<input.mp4>"));
        assert!(sample_cmd.contains("-c:v:0 libsvtav1"));
        assert!(sample_cmd.contains("-crf:v:0 30"));
        assert!(sample_cmd.contains("film-grain=12:film-grain-denoise=0"));
        assert!(sample_cmd.contains("-filter:v:0 atadenoise"));

        let probe = sample_probe();
        let real_cmd = build_recipe_preview_command(
            &recipe,
            Some(Path::new("/videos/holiday clip.mp4")),
            Some(&probe),
            None,
        );
        assert!(real_cmd.contains("\"/videos/holiday clip.mp4\""));
        assert!(real_cmd.contains("-crf:v:0 30"));
    }

    #[test]
    fn recipe_level_deinterlace_unblocks_interlaced_video_and_runs_before_denoise() {
        let mut probe = sample_probe();
        probe.streams[0].field_order = Some("tt".to_string());
        probe.streams[0].width = Some(1920);
        probe.streams[0].height = Some(1080);

        let mut recipe = EncodeRecipe::archive_balanced_default();
        recipe.denoise_filter = DenoiseFilter::Temporal;
        recipe.max_height = Some(720);

        // Default: gated when neither recipe nor job overrides allow deinterlace
        let gated = build_track_plan(
            Path::new("/tmp/interlaced.ts"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(!gated.is_ready);
        assert!(gated.issues[0].summary.contains("Interlaced video"));

        // Recipe-level allow_deinterlace unblocks automatically and runs bwdif FIRST
        recipe.compat_overrides.allow_deinterlace = true;
        let ready = build_track_plan(
            Path::new("/tmp/interlaced.ts"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(ready.is_ready);
        let vf_idx = ready
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected -filter:v:0");
        assert_eq!(
            ready.argv[vf_idx + 1],
            "bwdif=mode=send_frame:parity=auto:deint=all,scale=1280:720:flags=lanczos,atadenoise"
        );
    }

    #[test]
    fn force_override_gates_bypasses_all_soft_gates_without_blocking() {
        let mut probe = sample_probe();
        probe.streams[0].field_order = Some("tt".to_string());
        probe.streams[0].pix_fmt = Some("yuv422p10le".to_string());
        probe.streams[0].color_transfer = Some("smpte2084".to_string());
        probe.streams[0].color_primaries = Some("bt2020".to_string());
        probe.streams[0].color_space = Some("bt2020nc".to_string());
        let mut audio = probe.streams[0].clone();
        audio.index = 1;
        audio.codec_type = "audio".to_string();
        audio.codec_name = "dts".to_string();
        let mut sub = probe.streams[0].clone();
        sub.index = 2;
        sub.codec_type = "subtitle".to_string();
        sub.codec_name = "hdmv_pgs_subtitle".to_string();
        probe.streams.push(audio);
        probe.streams.push(sub);

        let mut recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Hevc,
            ContainerFormat::Mp4,
        );

        let gated = build_track_plan(
            Path::new("/tmp/complex.mkv"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(!gated.is_ready);
        assert!(!gated.issues.is_empty());

        recipe.compat_overrides.force_override_gates = true;
        let forced = build_track_plan(
            Path::new("/tmp/complex.mkv"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(forced.is_ready, "force_override_gates must never block");
        assert!(forced.issues.is_empty());
        let vf_idx = forced
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected bwdif filter for interlaced video");
        assert!(forced.argv[vf_idx + 1].contains("bwdif"));
        assert_eq!(forced.target_pix_fmt.as_deref(), Some("yuv420p10le"));
        assert!(forced
            .tracks
            .iter()
            .any(|t| t.stream_index == 1 && t.action == TrackAction::TranscodeAudioAac));
        assert!(forced
            .tracks
            .iter()
            .any(|t| t.stream_index == 2 && t.action == TrackAction::Omit));
    }

    #[test]
    fn interlaced_bt_and_unsupported_pix_fmt_recover_individually_and_via_remux() {
        let mut probe = sample_probe();
        probe.streams[0].field_order = Some("bt".to_string());
        probe.streams[0].pix_fmt = Some("yuv422p".to_string());
        probe.streams[0].bit_depth = Some(8);

        let mut recipe = EncodeRecipe::default_for(
            PresetFamily::Archive,
            PresetVariant::Balanced,
            VideoCodec::Hevc,
            ContainerFormat::Mkv,
        );
        recipe.crf = 19;
        recipe.effort = "slow".to_string();
        recipe.ten_bit = true;

        // Default: gated with both reasons in one actionable issue
        let gated = build_track_plan(
            Path::new("/tmp/capture.mpg"),
            &probe,
            &recipe,
            &CompatOverrides::default(),
        );
        assert!(!gated.is_ready);
        assert_eq!(gated.issues.len(), 1);
        assert!(gated.issues[0]
            .summary
            .contains("Interlaced video (field_order=bt)"));
        assert!(gated.issues[0]
            .summary
            .contains("Unsupported pixel format 'yuv422p'"));
        assert!(gated.issues[0].can_remux);
        assert!(gated.issues[0].can_opt_in_fallback);

        // Enabling only deinterlace clears field_order=bt while keeping pix_fmt gated
        let only_deint = build_track_plan(
            Path::new("/tmp/capture.mpg"),
            &probe,
            &recipe,
            &CompatOverrides {
                allow_deinterlace: true,
                ..Default::default()
            },
        );
        assert!(!only_deint.is_ready);
        assert!(!only_deint.issues[0].summary.contains("Interlaced"));
        assert!(only_deint.issues[0]
            .summary
            .contains("Unsupported pixel format 'yuv422p'"));

        // Enabling only pix_fmt convert clears yuv422p while keeping field_order=bt gated
        let only_pix = build_track_plan(
            Path::new("/tmp/capture.mpg"),
            &probe,
            &recipe,
            &CompatOverrides {
                allow_pix_fmt_convert: true,
                ..Default::default()
            },
        );
        assert!(!only_pix.is_ready);
        assert!(only_pix.issues[0]
            .summary
            .contains("Interlaced video (field_order=bt)"));
        assert!(!only_pix.issues[0].summary.contains("pixel format"));

        // Enabling both unblocks cleanly with bwdif + yuv420p10le (respecting recipe.ten_bit)
        let both = build_track_plan(
            Path::new("/tmp/capture.mpg"),
            &probe,
            &recipe,
            &CompatOverrides {
                allow_deinterlace: true,
                allow_pix_fmt_convert: true,
                ..Default::default()
            },
        );
        assert!(both.is_ready);
        assert!(both.issues.is_empty());
        let vf_idx = both
            .argv
            .iter()
            .position(|a| a == "-filter:v:0")
            .expect("expected bwdif filter for field_order=bt");
        assert_eq!(both.argv[vf_idx + 1], "bwdif=mode=send_frame:parity=auto:deint=all");
        assert_eq!(both.target_pix_fmt.as_deref(), Some("yuv420p10le"));

        // Remux bypasses both gates via stream copy without mutating crf/effort
        let mut remux_recipe = recipe.clone();
        remux_recipe.family = PresetFamily::Remux;
        let remux = build_track_plan(
            Path::new("/tmp/capture.mpg"),
            &probe,
            &remux_recipe,
            &CompatOverrides::default(),
        );
        assert!(remux.is_ready);
        assert_eq!(remux_recipe.crf, 19);
        assert_eq!(remux_recipe.effort, "slow");
    }
}
