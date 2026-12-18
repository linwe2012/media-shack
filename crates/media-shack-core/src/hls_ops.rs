//! Offline HLS / M3U8 playlist inspection and lossless remux/merge operations.
//!
//! Designed for the Edit workspace's ephemeral `M3U8 Util` sub-tool:
//! - Accepts either a `.m3u8` / `.m3u` playlist file or a folder containing playlists + segments.
//! - Resolves local segment files (including disguised extensions like `.js`) and local AES-128
//!   key files (`.key` / `.key.txt`) strictly offline (`-protocol_whitelist file,crypto,data,pipe`).
//! - Tolerates missing segments by omitting gaps, inserting `#EXT-X-DISCONTINUITY`, preserving
//!   RFC 8216 per-segment AES-128 IVs (`IV=0x{seq:032x}`), and reporting non-blocking warnings.

use crate::models::ContainerFormat;
use crate::planner::sanitize_path_segment;
use crate::video_ops::{
    execute_ffmpeg_video_op, sort_paths_naturally, validate_video_op_output_path, VideoOpProgress,
    VideoOpResult,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsPlaylistCandidate {
    pub path: String,
    pub file_name: String,
    pub is_master: bool,
    pub segment_count: usize,
    pub missing_count: usize,
    pub duration_secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsMissingGap {
    pub start_index: usize,
    pub end_index: usize,
    pub missing_count: usize,
    pub missing_duration_secs: f64,
    pub first_uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsInspection {
    pub input_path: String,
    pub is_directory: bool,
    pub source_label: String,
    pub playlists: Vec<HlsPlaylistCandidate>,
    pub selected_playlist: String,
    pub total_segments: usize,
    pub present_segments: usize,
    pub missing_segments: usize,
    pub missing_gaps: Vec<HlsMissingGap>,
    pub total_duration_secs: f64,
    pub present_duration_secs: f64,
    pub missing_duration_secs: f64,
    pub present_bytes: u64,
    pub encryption_method: Option<String>,
    pub key_resolved: bool,
    pub key_path: Option<String>,
    pub video_codec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub audio_codec: Option<String>,
    pub recommended_container: ContainerFormat,
    pub suggested_output_path: String,
    pub warnings: Vec<String>,
    pub blocking_errors: Vec<String>,
    pub can_merge: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsMergeRequest {
    pub queue_id: String,
    pub input_path: String,
    #[serde(default)]
    pub playlist_path: Option<String>,
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default = "default_mp4")]
    pub container: ContainerFormat,
}

fn default_mp4() -> ContainerFormat {
    ContainerFormat::Mp4
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HlsKeyState {
    method: String,
    raw_uri: Option<String>,
    resolved_uri: Option<String>,
    explicit_iv: Option<String>,
}

#[derive(Debug, Clone)]
struct ResolvedSegment {
    index: usize,
    media_seq: u64,
    duration_secs: f64,
    raw_uri: String,
    resolved_path: Option<PathBuf>,
    size_bytes: u64,
    key: Option<HlsKeyState>,
    map_path: Option<PathBuf>,
    explicit_discontinuity: bool,
}

#[derive(Debug, Clone)]
struct ParsedMediaPlaylist {
    is_master: bool,
    target_duration: f64,
    segments: Vec<ResolvedSegment>,
    missing_gaps: Vec<HlsMissingGap>,
    total_duration_secs: f64,
    present_duration_secs: f64,
    missing_duration_secs: f64,
    present_bytes: u64,
    encryption_method: Option<String>,
    key_resolved: bool,
    key_path: Option<String>,
    unsupported_encryption: Option<String>,
    missing_key_uris: Vec<String>,
    disguised_extensions: Vec<String>,
}

pub fn is_m3u8_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "m3u8" | "m3u"))
        .unwrap_or(false)
}

/// Default output path for an HLS merge:
/// - For a dropped folder `/a/b/merge`, defaults to `/a/b/merge.mp4` (beside the folder, not inside).
/// - For a dropped playlist `/a/b/index.m3u8`, defaults to `/a/b/index.mp4`.
pub fn default_hls_output_path(input_path: &str, container: ContainerFormat) -> String {
    let p = Path::new(input_path);
    let is_dir = p.is_dir();
    let parent = p
        .parent()
        .filter(|par| !par.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let raw_stem = if is_dir {
        p.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "hls_video".to_string())
    } else {
        p.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "hls_video".to_string())
    };
    let safe_stem = sanitize_path_segment(&raw_stem);
    let ext = container.ext();
    for n in 0u32..1000 {
        let file_name = if n == 0 {
            format!("{safe_stem}.{ext}")
        } else {
            format!("{safe_stem} ({n}).{ext}")
        };
        let candidate = parent.join(file_name);
        if !candidate.exists() {
            return candidate.to_string_lossy().to_string();
        }
    }
    parent
        .join(format!("{safe_stem}.{}.{ext}", Uuid::new_v4()))
        .to_string_lossy()
        .to_string()
}

/// Parse an HLS attribute list such as `METHOD=AES-128,URI="enc.key",IV=0x0001`.
fn parse_hls_attributes(attr_str: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = attr_str.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b',' || bytes[i].is_ascii_whitespace()) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        let key = attr_str[key_start..i].trim().to_ascii_uppercase();
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1; // skip '='
        let val = if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let v = attr_str[val_start..i].to_string();
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
            }
            v
        } else {
            let val_start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            attr_str[val_start..i].trim().to_string()
        };
        if !key.is_empty() {
            out.push((key, val));
        }
    }
    out
}

fn strip_uri_query_and_fragment(raw: &str) -> &str {
    let no_frag = raw.split('#').next().unwrap_or(raw);
    no_frag.split('?').next().unwrap_or(no_frag).trim()
}

fn extract_uri_basename(clean_uri: &str) -> Option<&str> {
    let trimmed = clean_uri.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
}

/// Resolve a segment or key URI strictly against the local filesystem (no network access).
fn resolve_local_file(playlist_dir: &Path, raw_uri: &str, is_key: bool) -> Option<PathBuf> {
    let clean = strip_uri_query_and_fragment(raw_uri);
    if clean.is_empty() {
        return None;
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    let is_remote = clean.contains("://");
    if let Some(file_rest) = clean.strip_prefix("file://") {
        let p = PathBuf::from(file_rest);
        if p.is_file() {
            return Some(p);
        }
    }
    if !is_remote {
        let rel = Path::new(clean);
        if rel.is_absolute() {
            candidates.push(rel.to_path_buf());
        } else {
            candidates.push(playlist_dir.join(rel));
        }
    }
    if let Some(base) = extract_uri_basename(clean) {
        candidates.push(playlist_dir.join(base));
    }

    if is_key {
        let mut extra = Vec::new();
        for c in &candidates {
            let s = c.to_string_lossy();
            if s.to_ascii_lowercase().ends_with(".key") {
                extra.push(PathBuf::from(format!("{s}.txt")));
            } else if s.to_ascii_lowercase().ends_with(".key.txt") {
                extra.push(PathBuf::from(&s[..s.len() - 4]));
            }
        }
        candidates.extend(extra);
    }

    for cand in candidates {
        if let Ok(meta) = std::fs::metadata(&cand) {
            if meta.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn format_path_for_m3u8(path: &Path) -> String {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    #[cfg(target_os = "windows")]
    {
        // Strip extended-length verbatim prefix `\\?\` and use forward slashes for FFmpeg HLS demuxer.
        let s = canonical.to_string_lossy();
        let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
        stripped.replace('\\', "/")
    }
    #[cfg(not(target_os = "windows"))]
    {
        canonical.to_string_lossy().to_string()
    }
}

fn parse_media_playlist_file(playlist_path: &Path) -> Result<ParsedMediaPlaylist, String> {
    let raw_bytes = std::fs::read(playlist_path)
        .map_err(|e| format!("Cannot read playlist {}: {e}", playlist_path.display()))?;
    let content = String::from_utf8_lossy(&raw_bytes);
    let playlist_dir = playlist_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let mut is_master = false;
    let mut media_sequence: u64 = 0;
    let mut target_duration: f64 = 10.0;
    let mut pending_duration: Option<f64> = None;
    let mut pending_discontinuity = false;
    let mut current_key: Option<HlsKeyState> = None;
    let mut current_map: Option<PathBuf> = None;
    let mut segments: Vec<ResolvedSegment> = Vec::new();
    let mut missing_key_uris: Vec<String> = Vec::new();
    let mut unsupported_encryption: Option<String> = None;
    let mut encryption_method: Option<String> = None;
    let mut first_key_path: Option<String> = None;
    let mut disguised_exts: Vec<String> = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXT-X-STREAM-INF") {
            is_master = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            if let Ok(seq) = rest.trim().parse::<u64>() {
                media_sequence = seq;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            if let Ok(td) = rest.trim().parse::<f64>() {
                if td.is_finite() && td > 0.0 {
                    target_duration = td;
                }
            }
            continue;
        }
        if line == "#EXT-X-DISCONTINUITY" {
            pending_discontinuity = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_hls_attributes(rest);
            let method = attrs
                .iter()
                .find(|(k, _)| k == "METHOD")
                .map(|(_, v)| v.to_ascii_uppercase())
                .unwrap_or_else(|| "NONE".to_string());
            if method == "NONE" {
                current_key = None;
            } else {
                if encryption_method.is_none() {
                    encryption_method = Some(method.clone());
                }
                let raw_uri = attrs
                    .iter()
                    .find(|(k, _)| k == "URI")
                    .map(|(_, v)| v.clone());
                let explicit_iv = attrs
                    .iter()
                    .find(|(k, _)| k == "IV")
                    .map(|(_, v)| v.clone());

                if method != "AES-128" {
                    unsupported_encryption = Some(format!(
                        "Unsupported HLS encryption method '{method}'. Only unencrypted and local AES-128 playlists are supported."
                    ));
                }

                let resolved_uri = match raw_uri.as_deref() {
                    Some(u) if u.to_ascii_lowercase().starts_with("data:") => Some(u.to_string()),
                    Some(u) => {
                        if let Some(local_key) = resolve_local_file(playlist_dir, u, true) {
                            let formatted = format_path_for_m3u8(&local_key);
                            if first_key_path.is_none() {
                                first_key_path = Some(local_key.to_string_lossy().to_string());
                            }
                            Some(formatted)
                        } else {
                            if !missing_key_uris.iter().any(|x| x == u) {
                                missing_key_uris.push(u.to_string());
                            }
                            None
                        }
                    }
                    None => {
                        if !missing_key_uris.iter().any(|x| x == "(missing URI)") {
                            missing_key_uris.push("(missing URI)".to_string());
                        }
                        None
                    }
                };

                current_key = Some(HlsKeyState {
                    method,
                    raw_uri,
                    resolved_uri,
                    explicit_iv,
                });
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = parse_hls_attributes(rest);
            if let Some((_, uri)) = attrs.iter().find(|(k, _)| k == "URI") {
                current_map = resolve_local_file(playlist_dir, uri, false);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let dur_part = rest.split(',').next().unwrap_or("").trim();
            let dur = dur_part.parse::<f64>().unwrap_or(0.0);
            pending_duration = Some(if dur.is_finite() && dur >= 0.0 {
                dur
            } else {
                0.0
            });
            continue;
        }
        if line.starts_with('#') {
            continue;
        }

        // Non-comment URI line
        if let Some(dur) = pending_duration.take() {
            let index = segments.len();
            let media_seq = media_sequence.saturating_add(index as u64);
            let resolved_path = resolve_local_file(playlist_dir, line, false);
            let size_bytes = resolved_path
                .as_deref()
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| m.len())
                .unwrap_or(0);
            if let Some(ref rp) = resolved_path {
                if let Some(ext) = rp.extension().and_then(|e| e.to_str()) {
                    let lower = ext.to_ascii_lowercase();
                    if !matches!(
                        lower.as_str(),
                        "ts" | "m2ts" | "mts" | "m4s" | "mp4" | "aac" | "mp3" | "vtt"
                    ) && !disguised_exts.iter().any(|e| e == &lower)
                    {
                        disguised_exts.push(lower);
                    }
                }
            }
            segments.push(ResolvedSegment {
                index,
                media_seq,
                duration_secs: dur,
                raw_uri: line.to_string(),
                resolved_path,
                size_bytes,
                key: current_key.clone(),
                map_path: current_map.clone(),
                explicit_discontinuity: pending_discontinuity,
            });
            pending_discontinuity = false;
        }
    }

    let mut missing_gaps: Vec<HlsMissingGap> = Vec::new();
    let mut total_duration_secs = 0.0f64;
    let mut present_duration_secs = 0.0f64;
    let mut missing_duration_secs = 0.0f64;
    let mut present_bytes = 0u64;

    for seg in &segments {
        total_duration_secs += seg.duration_secs;
        if seg.resolved_path.is_some() {
            present_duration_secs += seg.duration_secs;
            present_bytes = present_bytes.saturating_add(seg.size_bytes);
        } else {
            missing_duration_secs += seg.duration_secs;
            if let Some(last) = missing_gaps.last_mut() {
                if last.end_index + 1 == seg.index {
                    last.end_index = seg.index;
                    last.missing_count += 1;
                    last.missing_duration_secs += seg.duration_secs;
                    continue;
                }
            }
            missing_gaps.push(HlsMissingGap {
                start_index: seg.index,
                end_index: seg.index,
                missing_count: 1,
                missing_duration_secs: seg.duration_secs,
                first_uri: seg.raw_uri.clone(),
            });
        }
    }

    let key_resolved = missing_key_uris.is_empty() && unsupported_encryption.is_none();

    Ok(ParsedMediaPlaylist {
        is_master,
        target_duration,
        segments,
        missing_gaps,
        total_duration_secs,
        present_duration_secs,
        missing_duration_secs,
        present_bytes,
        encryption_method,
        key_resolved,
        key_path: first_key_path,
        unsupported_encryption,
        missing_key_uris,
        disguised_extensions: disguised_exts,
    })
}

fn discover_m3u8_files(input: &Path) -> Result<Vec<PathBuf>, String> {
    if input.is_file() {
        if !is_m3u8_path(input) {
            return Err(format!(
                "Expected a .m3u8/.m3u playlist or a folder containing one (got {}).",
                input.display()
            ));
        }
        return Ok(vec![input.to_path_buf()]);
    }
    if !input.is_dir() {
        return Err(format!("Path does not exist: {}", input.display()));
    }

    let mut found: Vec<String> = Vec::new();
    let mut subdirs: Vec<PathBuf> = Vec::new();
    let entries = std::fs::read_dir(input)
        .map_err(|e| format!("Cannot read folder {}: {e}", input.display()))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && is_m3u8_path(&p) {
            found.push(p.to_string_lossy().to_string());
        } else if p.is_dir() {
            subdirs.push(p);
        }
    }

    // If no playlists live directly at the root, check immediate child folders (1 level deep).
    if found.is_empty() {
        for sub in subdirs {
            if let Ok(sub_entries) = std::fs::read_dir(&sub) {
                for entry in sub_entries.flatten() {
                    let p = entry.path();
                    if p.is_file() && is_m3u8_path(&p) {
                        found.push(p.to_string_lossy().to_string());
                    }
                }
            }
        }
    }

    let sorted = sort_paths_naturally(&found);
    Ok(sorted.into_iter().map(PathBuf::from).collect())
}

/// Build a sanitized, strictly-local `.m3u8` playlist from present segments.
///
/// - Omits missing segments and inserts `#EXT-X-DISCONTINUITY` at every gap boundary.
/// - For `AES-128` segments without an explicit `IV=...`, writes `IV=0x{media_seq:032x}` so
///   dropping leading or intermediate missing segments never shifts decryption IVs (RFC 8216 §5.2).
fn build_sanitized_m3u8(parsed: &ParsedMediaPlaylist, max_segments: Option<usize>) -> String {
    let max_dur = parsed
        .segments
        .iter()
        .filter(|s| s.resolved_path.is_some())
        .map(|s| s.duration_secs)
        .fold(parsed.target_duration, f64::max)
        .ceil()
        .max(1.0) as u64;

    let mut out = String::new();
    out.push_str("#EXTM3U\n");
    out.push_str("#EXT-X-VERSION:3\n");
    out.push_str(&format!("#EXT-X-TARGETDURATION:{max_dur}\n"));
    out.push_str("#EXT-X-MEDIA-SEQUENCE:0\n");
    out.push_str("#EXT-X-PLAYLIST-TYPE:VOD\n");

    let mut emitted_count = 0usize;
    let mut had_gap_since_last = false;
    let mut last_key_line: Option<String> = None;
    let mut last_map_path: Option<PathBuf> = None;

    for seg in &parsed.segments {
        let Some(ref resolved_path) = seg.resolved_path else {
            had_gap_since_last = true;
            continue;
        };

        if let Some(limit) = max_segments {
            if emitted_count >= limit {
                break;
            }
        }

        if emitted_count > 0 && (had_gap_since_last || seg.explicit_discontinuity) {
            out.push_str("#EXT-X-DISCONTINUITY\n");
        }
        had_gap_since_last = false;

        if seg.map_path != last_map_path {
            if let Some(ref mp) = seg.map_path {
                let mp_str = format_path_for_m3u8(mp).replace('"', "\\\"");
                out.push_str(&format!("#EXT-X-MAP:URI=\"{mp_str}\"\n"));
            }
            last_map_path = seg.map_path.clone();
        }

        let desired_key_line = match &seg.key {
            Some(k) if k.method == "AES-128" => {
                if let Some(ref uri) = k.resolved_uri {
                    let iv = k
                        .explicit_iv
                        .clone()
                        .unwrap_or_else(|| format!("0x{:032x}", seg.media_seq));
                    let escaped_uri = uri.replace('"', "\\\"");
                    Some(format!(
                        "#EXT-X-KEY:METHOD=AES-128,URI=\"{escaped_uri}\",IV={iv}"
                    ))
                } else {
                    None
                }
            }
            None if last_key_line.is_some() => Some("#EXT-X-KEY:METHOD=NONE".to_string()),
            _ => None,
        };

        if let Some(ref kl) = desired_key_line {
            if last_key_line.as_deref() != Some(kl.as_str()) {
                out.push_str(kl);
                out.push('\n');
                last_key_line = if kl == "#EXT-X-KEY:METHOD=NONE" {
                    None
                } else {
                    Some(kl.clone())
                };
            }
        }

        out.push_str(&format!("#EXTINF:{:.6},\n", seg.duration_secs.max(0.001)));
        out.push_str(&format_path_for_m3u8(resolved_path));
        out.push('\n');
        emitted_count += 1;
    }

    out.push_str("#EXT-X-ENDLIST\n");
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HlsDemuxerCaps {
    pub allowed_segment_extensions: bool,
    pub extension_picky: bool,
}

static HLS_DEMUXER_CAPS_CACHE: OnceLock<Mutex<HashMap<PathBuf, HlsDemuxerCaps>>> = OnceLock::new();

fn detect_hls_demuxer_caps(tool_path: &Path) -> HlsDemuxerCaps {
    let cache = HLS_DEMUXER_CAPS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(&caps) = guard.get(tool_path) {
            return caps;
        }
    }

    let mut cmd = Command::new(tool_path);
    cmd.args(["-hide_banner", "-h", "demuxer=hls"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let caps = match cmd.output() {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            HlsDemuxerCaps {
                allowed_segment_extensions: text.contains("allowed_segment_extensions"),
                extension_picky: text.contains("extension_picky"),
            }
        }
        Err(_) => HlsDemuxerCaps::default(),
    };

    if let Ok(mut guard) = cache.lock() {
        guard.insert(tool_path.to_path_buf(), caps);
    }
    caps
}

#[derive(Debug, Default)]
struct HlsStreamProbe {
    video_codec: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    audio_codec: Option<String>,
    has_subtitle: bool,
}

fn probe_hls_sample_segment(ffprobe_path: &Path, parsed: &ParsedMediaPlaylist) -> HlsStreamProbe {
    if !parsed.key_resolved || !parsed.segments.iter().any(|s| s.resolved_path.is_some()) {
        return HlsStreamProbe::default();
    }
    let sample_m3u8 = build_sanitized_m3u8(parsed, Some(1));
    let temp_path = std::env::temp_dir().join(format!("ms-hls-probe-{}.m3u8", Uuid::new_v4()));
    if std::fs::write(&temp_path, sample_m3u8).is_err() {
        return HlsStreamProbe::default();
    }

    let caps = detect_hls_demuxer_caps(ffprobe_path);
    let mut cmd = Command::new(ffprobe_path);
    cmd.args(["-v", "error", "-allowed_extensions", "ALL"]);
    if caps.allowed_segment_extensions {
        cmd.args(["-allowed_segment_extensions", "ALL"]);
    }
    if caps.extension_picky {
        cmd.args(["-extension_picky", "0"]);
    }
    cmd.args([
        "-protocol_whitelist",
        "file,crypto,data,pipe",
        "-show_streams",
        "-of",
        "json",
    ])
    .arg(&temp_path)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut result = HlsStreamProbe::default();
    if let Ok(mut child) = cmd.spawn() {
        let mut stdout_buf = Vec::new();
        if let Some(mut so) = child.stdout.take() {
            let _ = so.read_to_end(&mut stdout_buf);
        }
        let status = child.wait().ok();
        if status.is_some_and(|st| st.success()) {
            if let Ok(root) = serde_json::from_slice::<Value>(&stdout_buf) {
                if let Some(streams) = root.get("streams").and_then(|v| v.as_array()) {
                    for s in streams {
                        let ctype = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
                        let cname = s
                            .get("codec_name")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        match ctype {
                            "video" if result.video_codec.is_none() => {
                                result.video_codec = cname;
                                result.width =
                                    s.get("width").and_then(|v| v.as_u64()).map(|n| n as u32);
                                result.height =
                                    s.get("height").and_then(|v| v.as_u64()).map(|n| n as u32);
                            }
                            "audio" if result.audio_codec.is_none() => {
                                result.audio_codec = cname;
                            }
                            "subtitle" => {
                                result.has_subtitle = true;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    let _ = std::fs::remove_file(&temp_path);
    result
}

fn format_gap_summary(gaps: &[HlsMissingGap]) -> String {
    let shown: Vec<String> = gaps
        .iter()
        .take(5)
        .map(|g| {
            if g.start_index == g.end_index {
                format!("#{}", g.start_index + 1)
            } else {
                format!("#{}–#{}", g.start_index + 1, g.end_index + 1)
            }
        })
        .collect();
    if gaps.len() > 5 {
        format!("{} (+{} more gap(s))", shown.join(", "), gaps.len() - 5)
    } else {
        shown.join(", ")
    }
}

/// Inspect a local `.m3u8` file or folder containing HLS playlists and segments.
pub fn inspect_hls_input(
    ffprobe_path: &Path,
    input_path: &str,
    selected_playlist_override: Option<&str>,
) -> Result<HlsInspection, String> {
    let input = Path::new(input_path);
    let is_directory = input.is_dir();
    let source_label = input
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| input_path.to_string());

    let discovered = discover_m3u8_files(input)?;
    if discovered.is_empty() {
        return Err(format!(
            "No .m3u8 or .m3u playlists found in {}.",
            input.display()
        ));
    }

    let mut candidates = Vec::with_capacity(discovered.len());
    let mut parsed_map: Vec<(PathBuf, ParsedMediaPlaylist)> = Vec::with_capacity(discovered.len());

    for pl_path in &discovered {
        let parsed = parse_media_playlist_file(pl_path)?;
        let missing_count = parsed
            .segments
            .iter()
            .filter(|s| s.resolved_path.is_none())
            .count();
        candidates.push(HlsPlaylistCandidate {
            path: pl_path.to_string_lossy().to_string(),
            file_name: pl_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| pl_path.to_string_lossy().to_string()),
            is_master: parsed.is_master,
            segment_count: parsed.segments.len(),
            missing_count,
            duration_secs: parsed.total_duration_secs,
        });
        parsed_map.push((pl_path.clone(), parsed));
    }

    // Choose active playlist: explicit override > non-master playlist with most present segments > first playlist
    let selected_idx = selected_playlist_override
        .and_then(|ov| {
            parsed_map
                .iter()
                .position(|(p, _)| p.to_string_lossy() == ov)
        })
        .or_else(|| {
            parsed_map
                .iter()
                .enumerate()
                .filter(|(_, (_, pm))| !pm.is_master && !pm.segments.is_empty())
                .max_by_key(|(_, (_, pm))| {
                    pm.segments
                        .iter()
                        .filter(|s| s.resolved_path.is_some())
                        .count()
                })
                .map(|(i, _)| i)
        })
        .unwrap_or(0);

    let (selected_path, parsed) = &parsed_map[selected_idx];
    let total_segments = parsed.segments.len();
    let present_segments = parsed
        .segments
        .iter()
        .filter(|s| s.resolved_path.is_some())
        .count();
    let missing_segments = total_segments.saturating_sub(present_segments);

    let mut warnings = Vec::new();
    let mut blocking_errors = Vec::new();

    if parsed.is_master && total_segments == 0 {
        blocking_errors.push(
            "This file is a master/variant index (#EXT-X-STREAM-INF) with no direct media segments. Pick a media playlist instead."
                .to_string(),
        );
    } else if total_segments == 0 {
        blocking_errors.push("Playlist contains no media segments (#EXTINF).".to_string());
    } else if present_segments == 0 {
        blocking_errors.push(format!(
            "None of the {total_segments} segment(s) referenced by this playlist exist locally."
        ));
    }

    if let Some(ref unsup) = parsed.unsupported_encryption {
        blocking_errors.push(unsup.clone());
    }
    if !parsed.missing_key_uris.is_empty() {
        blocking_errors.push(format!(
            "Missing local AES-128 decryption key file(s): {}. Place the key beside the playlist to decrypt offline.",
            parsed.missing_key_uris.join(", ")
        ));
    }

    if missing_segments > 0 && present_segments > 0 {
        warnings.push(format!(
            "Missing {missing_segments} of {total_segments} segment(s) (~{:.1}s skipped across gaps: {}). Merging will skip missing parts and insert #EXT-X-DISCONTINUITY.",
            parsed.missing_duration_secs,
            format_gap_summary(&parsed.missing_gaps)
        ));
    }
    if !parsed.disguised_extensions.is_empty() {
        warnings.push(format!(
            "Non-standard segment extension(s) detected (.{}): FFmpeg will read them locally with HLS extension checks relaxed.",
            parsed.disguised_extensions.join(", .")
        ));
    }

    let probed = probe_hls_sample_segment(ffprobe_path, parsed);
    let audio_mp4_ok = probed.audio_codec.as_deref().is_none_or(|a| {
        matches!(
            a.to_ascii_lowercase().as_str(),
            "aac" | "ac3" | "eac3" | "mp3" | "mp2" | "alac" | "flac" | "opus"
        )
    });
    let recommended_container = if audio_mp4_ok && !probed.has_subtitle {
        ContainerFormat::Mp4
    } else {
        ContainerFormat::Mkv
    };
    let suggested_output_path = default_hls_output_path(input_path, recommended_container);
    let can_merge = blocking_errors.is_empty() && present_segments > 0;

    Ok(HlsInspection {
        input_path: input_path.to_string(),
        is_directory,
        source_label,
        playlists: candidates,
        selected_playlist: selected_path.to_string_lossy().to_string(),
        total_segments,
        present_segments,
        missing_segments,
        missing_gaps: parsed.missing_gaps.clone(),
        total_duration_secs: parsed.total_duration_secs,
        present_duration_secs: parsed.present_duration_secs,
        missing_duration_secs: parsed.missing_duration_secs,
        present_bytes: parsed.present_bytes,
        encryption_method: parsed.encryption_method.clone(),
        key_resolved: parsed.key_resolved,
        key_path: parsed.key_path.clone(),
        video_codec: probed.video_codec,
        width: probed.width,
        height: probed.height,
        audio_codec: probed.audio_codec,
        recommended_container,
        suggested_output_path,
        warnings,
        blocking_errors,
        can_merge,
    })
}

pub fn build_hls_ffmpeg_argv(
    sanitized_playlist_path: &Path,
    output_partial_path: &Path,
    container: ContainerFormat,
    needs_aac_adtstoasc: bool,
) -> Vec<String> {
    build_hls_ffmpeg_argv_with_caps(
        sanitized_playlist_path,
        output_partial_path,
        container,
        needs_aac_adtstoasc,
        HlsDemuxerCaps {
            allowed_segment_extensions: true,
            extension_picky: true,
        },
    )
}

pub fn build_hls_ffmpeg_argv_with_caps(
    sanitized_playlist_path: &Path,
    output_partial_path: &Path,
    container: ContainerFormat,
    needs_aac_adtstoasc: bool,
    caps: HlsDemuxerCaps,
) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-y".to_string(),
        "-nostats".to_string(),
        "-progress".to_string(),
        "pipe:1".to_string(),
        "-allowed_extensions".to_string(),
        "ALL".to_string(),
    ];
    if caps.allowed_segment_extensions {
        args.extend([
            "-allowed_segment_extensions".to_string(),
            "ALL".to_string(),
        ]);
    }
    if caps.extension_picky {
        args.extend(["-extension_picky".to_string(), "0".to_string()]);
    }
    args.extend([
        "-protocol_whitelist".to_string(),
        "file,crypto,data,pipe".to_string(),
        "-fflags".to_string(),
        "+genpts+discardcorrupt".to_string(),
        "-i".to_string(),
        sanitized_playlist_path.to_string_lossy().to_string(),
        "-map".to_string(),
        "0:v?".to_string(),
        "-map".to_string(),
        "0:a?".to_string(),
    ]);

    if container == ContainerFormat::Mkv {
        args.extend(["-map".to_string(), "0:s?".to_string()]);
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

    args
}

/// Merge/remux a local HLS playlist (tolerating missing segments) into MP4 or MKV.
pub fn run_hls_merge_operation(
    ffmpeg_path: &Path,
    ffprobe_path: &Path,
    op_id: &str,
    req: &HlsMergeRequest,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: &(dyn Fn(VideoOpProgress) + Send + Sync),
) -> Result<VideoOpResult, String> {
    let inspection = inspect_hls_input(ffprobe_path, &req.input_path, req.playlist_path.as_deref())?;
    if !inspection.can_merge {
        return Err(if inspection.blocking_errors.is_empty() {
            "This HLS playlist cannot be merged.".to_string()
        } else {
            inspection.blocking_errors.join(" | ")
        });
    }

    let playlist_path = PathBuf::from(&inspection.selected_playlist);
    let parsed = parse_media_playlist_file(&playlist_path)?;

    let final_output_str = req
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_hls_output_path(&req.input_path, req.container));
    let final_path = PathBuf::from(&final_output_str);
    validate_video_op_output_path(&[playlist_path.as_path()], &final_path)?;

    let partial_path = final_path.with_extension(format!(
        "{}.ms-part-{}",
        req.container.ext(),
        &op_id[..op_id.len().min(8)]
    ));

    let sanitized_body = build_sanitized_m3u8(&parsed, None);
    let sanitized_path = std::env::temp_dir().join(format!("ms-hls-{op_id}.m3u8"));
    std::fs::write(&sanitized_path, sanitized_body)
        .map_err(|e| format!("Failed writing temporary sanitized playlist: {e}"))?;

    let needs_aac_adtstoasc = req.container == ContainerFormat::Mp4
        && inspection
            .audio_codec
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("aac"));

    let caps = detect_hls_demuxer_caps(ffmpeg_path);
    let argv = build_hls_ffmpeg_argv_with_caps(
        &sanitized_path,
        &partial_path,
        req.container,
        needs_aac_adtstoasc,
        caps,
    );

    let stage = if inspection.missing_segments > 0 {
        format!(
            "Merging {}/{} HLS segments (skipping {} missing)",
            inspection.present_segments, inspection.total_segments, inspection.missing_segments
        )
    } else {
        format!("Merging {} HLS segments", inspection.present_segments)
    };

    let exec_res = execute_ffmpeg_video_op(
        ffmpeg_path,
        &argv,
        op_id,
        &req.queue_id,
        "hls_merge",
        &stage,
        if inspection.present_duration_secs > 0.0 {
            Some(inspection.present_duration_secs)
        } else {
            None
        },
        &partial_path,
        &final_path,
        cancel_flag,
        on_progress,
    );

    let _ = std::fs::remove_file(&sanitized_path);

    let (output_bytes, elapsed_secs) = exec_res?;
    Ok(VideoOpResult {
        op_id: op_id.to_string(),
        kind: "hls_merge".to_string(),
        output_path: final_output_str,
        output_bytes,
        duration_secs: if inspection.present_duration_secs > 0.0 {
            Some(inspection.present_duration_secs)
        } else {
            None
        },
        elapsed_secs,
        warnings: inspection.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitized_playlist_inserts_discontinuity_and_preserves_rfc8216_aes_iv() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("my_stream");
        std::fs::create_dir(&folder).unwrap();

        // Key is stored as `.key.txt` while playlist references `enc.key`
        std::fs::write(folder.join("enc.key.txt"), b"0123456789abcdef").unwrap();
        // Segment 0 is missing, segment 1 is present, segment 2 is missing, segment 3 is present (disguised .js)
        std::fs::write(folder.join("seg1.js"), b"fake ts 1").unwrap();
        std::fs::write(folder.join("seg3.js"), b"fake ts 3").unwrap();

        let m3u8 = folder.join("index.m3u8");
        std::fs::write(
            &m3u8,
            "#EXTM3U\n\
             #EXT-X-VERSION:3\n\
             #EXT-X-TARGETDURATION:6\n\
             #EXT-X-MEDIA-SEQUENCE:10\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"/remote/keys/enc.key?tok=1\"\n\
             #EXTINF:5.0,\n\
             /remote/v/seg0.js\n\
             #EXTINF:5.0,\n\
             /remote/v/seg1.js\n\
             #EXTINF:4.5,\n\
             /remote/v/seg2.js\n\
             #EXTINF:6.0,\n\
             /remote/v/seg3.js\n\
             #EXT-X-ENDLIST\n",
        )
        .unwrap();

        let parsed = parse_media_playlist_file(&m3u8).expect("parse");
        assert!(!parsed.is_master);
        assert!(parsed.key_resolved);
        assert_eq!(parsed.encryption_method.as_deref(), Some("AES-128"));
        assert_eq!(parsed.segments.len(), 4);
        assert_eq!(parsed.missing_gaps.len(), 2);
        assert_eq!(parsed.missing_gaps[0].start_index, 0);
        assert_eq!(parsed.missing_gaps[1].start_index, 2);
        assert!(parsed.disguised_extensions.contains(&"js".to_string()));

        let sanitized = build_sanitized_m3u8(&parsed, None);
        // Segment 1 has media_seq = 10 + 1 = 11 -> 0x...0b
        assert!(
            sanitized.contains("IV=0x0000000000000000000000000000000b"),
            "expected explicit RFC 8216 IV for seg1: {sanitized}"
        );
        // Segment 3 has media_seq = 10 + 3 = 13 -> 0x...0d
        assert!(
            sanitized.contains("IV=0x0000000000000000000000000000000d"),
            "expected explicit RFC 8216 IV for seg3: {sanitized}"
        );
        assert!(
            sanitized.contains("#EXT-X-DISCONTINUITY"),
            "expected discontinuity across missing seg2: {sanitized}"
        );
        assert!(!sanitized.contains("seg0.js"));
        assert!(!sanitized.contains("seg2.js"));
        assert!(sanitized.contains("seg1.js"));
        assert!(sanitized.contains("seg3.js"));
    }

    #[test]
    fn default_output_path_for_folder_is_placed_beside_folder() {
        let dir = tempfile::tempdir().unwrap();
        let merge_dir = dir.path().join("merge");
        std::fs::create_dir(&merge_dir).unwrap();

        let out = default_hls_output_path(&merge_dir.to_string_lossy(), ContainerFormat::Mp4);
        assert_eq!(PathBuf::from(out), dir.path().join("merge.mp4"));
    }

    #[test]
    fn hls_ffmpeg_argv_uses_offline_whitelist_and_allowed_extensions() {
        let argv = build_hls_ffmpeg_argv(
            Path::new("/tmp/ms-hls-test.m3u8"),
            Path::new("/out/video.mp4.ms-part-1"),
            ContainerFormat::Mp4,
            true,
        );
        let ae = argv.iter().position(|a| a == "-allowed_extensions").unwrap();
        assert_eq!(argv[ae + 1], "ALL");
        let ase = argv
            .iter()
            .position(|a| a == "-allowed_segment_extensions")
            .unwrap();
        assert_eq!(argv[ase + 1], "ALL");
        let ep = argv.iter().position(|a| a == "-extension_picky").unwrap();
        assert_eq!(argv[ep + 1], "0");
        let wl = argv.iter().position(|a| a == "-protocol_whitelist").unwrap();
        assert_eq!(argv[wl + 1], "file,crypto,data,pipe");
        assert!(!argv[wl + 1].contains("http"));
        assert!(argv.contains(&"aac_adtstoasc".to_string()));
        assert!(argv.contains(&"+faststart".to_string()));

        let legacy = build_hls_ffmpeg_argv_with_caps(
            Path::new("/tmp/ms-hls-test.m3u8"),
            Path::new("/out/video.mp4.ms-part-1"),
            ContainerFormat::Mp4,
            false,
            HlsDemuxerCaps::default(),
        );
        assert!(!legacy.contains(&"-allowed_segment_extensions".to_string()));
        assert!(!legacy.contains(&"-extension_picky".to_string()));
    }

    #[test]
    fn missing_key_blocks_merge_while_missing_segments_only_warn() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("enc_folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("part0.ts"), b"ts0").unwrap();
        std::fs::write(
            folder.join("stream.m3u8"),
            "#EXTM3U\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"missing.key\"\n\
             #EXTINF:4.0,\n\
             part0.ts\n\
             #EXTINF:4.0,\n\
             part1.ts\n\
             #EXT-X-ENDLIST\n",
        )
        .unwrap();

        let insp =
            inspect_hls_input(Path::new("nonexistent-ffprobe"), &folder.to_string_lossy(), None)
                .expect("inspect");
        assert!(!insp.key_resolved);
        assert!(!insp.can_merge);
        assert!(insp
            .blocking_errors
            .iter()
            .any(|e| e.contains("Missing local AES-128 decryption key")));
        assert_eq!(insp.present_segments, 1);
        assert_eq!(insp.missing_segments, 1);
        assert!(insp.warnings.iter().any(|w| w.contains("Missing 1 of 2")));
    }
}
