//! Tolerant decoding can exit successfully even when *only audio* survives.
//! Compare actual video sample starts, never container duration, frame duration
//! (which can stretch a single held frame), or a muxer's average frame rate.
use crate::analysis::apply_no_window;
use crate::catalog::to_long_fs_path;
use crate::models::{ProbeResult, StreamInfo, TrackAction, TrackPlan};
use crate::planner::parse_rational;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::Command;
use std::process::{ChildStdout, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const SECOND: i64 = 1_000_000;
const MAX_VIDEO_SAMPLES: usize = 4_000_000;
const MAX_GAP_US: i64 = 2 * SECOND;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Interruption {
    pub message: String,
    // An observed interior gap is not a clean result. Only a separate copy
    // after explicit review is eligible; never a replacement or cleanup.
    pub review_only: bool,
    pub seek_candidates: Vec<i64>,
    pub start: i64,
    pub last: i64,
}

fn us(value: &str) -> Option<i64> {
    let secs: f64 = value.parse().ok()?;
    // Bound all subsequent differences and reject NaN/infinite/unknown.
    (secs.is_finite() && secs.abs() < 1e10).then(|| (secs * SECOND as f64).round() as i64)
}

pub(crate) fn seconds(t: i64) -> f64 {
    t as f64 / SECOND as f64
}

#[derive(Default)]
struct Timeline {
    video: Vec<i64>,
    keys: Vec<i64>,
    audio_first: Option<i64>,
    audio_end: Option<i64>,
    audio_broken: bool,
    audio_bytes: u64,
}

#[derive(Clone, Copy)]
struct Tracks {
    video: usize,
    audio: Option<usize>,
    pcm_bytes_per_sec: Option<u64>,
    skip_indeo5_null_frames: bool,
}

fn pcm_bytes_per_sec(stream: &StreamInfo) -> Option<u64> {
    let bytes_per_sample: u64 = match stream.codec_name.to_ascii_lowercase().as_str() {
        "pcm_s8" | "pcm_u8" | "pcm_alaw" | "pcm_mulaw" => 1,
        "pcm_s16le" | "pcm_s16be" | "pcm_u16le" | "pcm_u16be" => 2,
        "pcm_s24le" | "pcm_s24be" | "pcm_u24le" | "pcm_u24be" => 3,
        "pcm_s32le" | "pcm_s32be" | "pcm_u32le" | "pcm_u32be" | "pcm_f32le" | "pcm_f32be" => 4,
        "pcm_f64le" | "pcm_f64be" => 8,
        _ => 0,
    };
    if bytes_per_sample > 0 {
        if let (Some(rate), Some(ch)) = (stream.sample_rate, stream.channels) {
            let bps = u64::from(rate) * u64::from(ch) * bytes_per_sample;
            if bps > 0 {
                return Some(bps);
            }
        }
    }
    stream
        .bit_rate
        .filter(|&b| b >= 8 && b % 8 == 0)
        .map(|b| b / 8)
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split('|').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == name).then_some(v)
    })
}

impl Timeline {
    fn packet(&mut self, line: &str, tracks: Tracks, collect_keys: bool) -> Result<(), String> {
        if line.trim().is_empty() {
            return Ok(());
        }
        let index: usize = field(line, "stream_index")
            .and_then(|v| v.parse().ok())
            .ok_or("ffprobe omitted a packet stream index")?;
        if index != tracks.video && Some(index) != tracks.audio {
            return Ok(());
        }
        let pts = field(line, "pts_time")
            .and_then(us)
            .or_else(|| field(line, "dts_time").and_then(us))
            .ok_or("No usable packet timestamps; cannot verify video coverage")?;
        if index == tracks.video {
            let is_key = field(line, "flags").is_some_and(|f| f.contains('K'));
            let pkt_size = field(line, "size").and_then(|v| v.parse::<u64>().ok());
            // Indeo5 uses 2-byte null/repeat packets (IV50_NULL_FRAME) that emit
            // no decoded picture under VFR (`got_frame = 0`).
            if tracks.skip_indeo5_null_frames && !is_key && pkt_size.is_some_and(|s| s <= 2) {
                return Ok(());
            }
            if self.video.len() >= MAX_VIDEO_SAMPLES {
                return Err("Video timeline exceeds the bounded verification limit".into());
            }
            self.video.push(pts);
            if collect_keys && is_key {
                self.keys.push(pts);
            }
        } else {
            let len: u64 = field(line, "size")
                .and_then(|v| v.parse().ok())
                .unwrap_or_default();
            // Matroska's 1 ms timestamp scale quantizes sub-millisecond copied PCM
            // packets (e.g. 16-byte / 83 us tail chunks) to `duration_time=N/A`.
            // For uncompressed PCM, packet duration is exact from payload size.
            let dur = field(line, "duration_time")
                .and_then(us)
                .filter(|&d| d > 0)
                .or_else(|| {
                    let bps = tracks.pcm_bytes_per_sec.filter(|&b| b > 0)?;
                    (len > 0).then(|| {
                        ((len as f64 / bps as f64) * SECOND as f64)
                            .round()
                            .max(1.0) as i64
                    })
                })
                .unwrap_or_default();
            self.audio_first.get_or_insert(pts);
            self.audio_broken |=
                dur <= 0 || len == 0 || self.audio_end.is_some_and(|end| (end - pts).abs() > 3_000);
            self.audio_end = Some(pts + dur);
            self.audio_bytes = self.audio_bytes.saturating_add(len);
        }
        Ok(())
    }

    fn finish(&mut self, tracks: Tracks) -> Result<(), String> {
        if self.video.is_empty() {
            return Err("No moving-video packets; audio alone is not a valid encode".into());
        }
        if tracks.audio.is_some() && self.audio_first.is_none() {
            return Err("No packets for the mapped audio stream".into());
        }
        self.video.sort_unstable(); // B-frames arrive in decoding order.
        self.keys.sort_unstable();
        Ok(())
    }
}

// Drain the child's pipe while supervising it. The process can be canceled
// even when a damaged or offline input produces no lines. No JSON dump of
// all packets is retained; ffprobe also does not decode the whole video.
fn scan<T: Send + 'static>(
    ffprobe: &Path,
    path: &Path,
    extra: &[&str],
    cancel: Option<&AtomicBool>,
    read: impl FnOnce(ChildStdout) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if let Some(reason) = crate::planner::is_blocked_input_path(path) {
        return Err(reason);
    }
    let fs_path = to_long_fs_path(path);
    let meta =
        std::fs::symlink_metadata(&fs_path).map_err(|e| format!("Cannot inspect timeline: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("Timeline verification requires a regular local file".into());
    }
    let canceled = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    if canceled() {
        return Err("Video verification canceled".into());
    }
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-fflags",
        "+genpts",
    ])
    .args(extra)
    .args(["-of", "compact=p=0:nk=0"])
    .arg(fs_path)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .stdout(Stdio::piped());
    apply_no_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Cannot start ffprobe timeline check: {e}"))?;
    let pipe = child.stdout.take().expect("ffprobe stdout is piped");
    let reader = std::thread::spawn(move || read(pipe));
    let timeout = Duration::from_secs((60 + meta.len() / (2 * 1024 * 1024)).min(1800));
    let started = Instant::now();
    let status = loop {
        if canceled() || started.elapsed() >= timeout {
            break Err(if canceled() {
                "Video verification canceled"
            } else {
                "Video timeline check timed out"
            }
            .to_string());
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => break Err(format!("Error waiting for ffprobe: {e}")),
        }
    };
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let data = reader.join().map_err(|_| "Video timeline reader failed")?;
    let status = status?;
    let result = data?;
    if !status.success() {
        return Err(format!("ffprobe timeline check exited with {status}"));
    }
    Ok(result)
}

fn read_lines(
    pipe: ChildStdout,
    mut on_line: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut reader = BufReader::new(pipe);
    let mut line = String::new();
    loop {
        line.clear();
        match reader
            .by_ref()
            .take(4096)
            .read_line(&mut line)
            .map_err(|e| format!("Timeline read failed: {e}"))?
        {
            0 => return Ok(()),
            4096 => return Err("Invalid oversized timeline record".into()),
            _ => on_line(line.trim())?,
        }
    }
}

fn timeline(
    ffprobe: &Path,
    path: &Path,
    tracks: Tracks,
    collect_keys: bool,
    cancel: Option<&AtomicBool>,
) -> Result<Timeline, String> {
    scan(
        ffprobe,
        path,
        &[
            "-show_entries",
            "packet=stream_index,pts_time,dts_time,duration_time,flags,size:packet_side_data=",
        ],
        cancel,
        move |pipe| {
            let mut t = Timeline::default();
            read_lines(pipe, |line| t.packet(line, tracks, collect_keys))?;
            t.finish(tracks)?;
            Ok(t)
        },
    )
}

fn compare(
    src: &Timeline,
    out: &Timeline,
    exact_avi: bool,
) -> Result<Option<Interruption>, String> {
    let s0 = src.audio_first.unwrap_or(src.video[0]);
    let o0 = out.audio_first.unwrap_or(out.video[0]);
    let last = *src.video.last().unwrap();
    let out_last = *out.video.last().unwrap() - o0 + s0;
    let counts = format!(
        "{} of {} video packets; output reaches {:.3}s, source {:.3}s",
        out.video.len(),
        src.video.len(),
        seconds(out_last - s0),
        seconds(last - s0)
    );
    if let (Some(a), Some(b)) = (src.audio_end, out.audio_end) {
        let tolerance = if exact_avi { 3_000 } else { 250_000 };
        if ((a - s0) - (b - o0)).abs() > tolerance {
            return Err(format!("Audio timeline mismatch ({counts})"));
        }
        if exact_avi && (src.audio_bytes != out.audio_bytes || src.audio_broken || out.audio_broken)
        {
            return Err(format!(
                "Cannot verify continuous copied PCM audio ({counts})"
            ));
        }
    }
    if !exact_avi {
        // Ordinary tolerant VFR sources can have irregular cadence or isolated
        // broken packets. Never infer missing frames in naturally sparse areas.
        let uncovered = |a: &[i64], b: &[i64], shift: i64| {
            let mut pos = 0;
            a.iter().any(|&pts| {
                let target = pts + shift;
                while pos < b.len() && b[pos] < target - 125_000 {
                    pos += 1;
                }
                pos == b.len() || b[pos] > target + 125_000
            })
        };
        let src_span = last - s0;
        let span_diff = (last - out_last).abs();
        let missing_pkts = src.video.len().saturating_sub(out.video.len());
        let strict_ok = !uncovered(&src.video, &out.video, o0 - s0)
            && !uncovered(&out.video, &src.video, s0 - o0)
            && span_diff <= 250_000
            && missing_pkts <= (src.video.len() / 200).max(1);
        if strict_ok {
            return Ok(None);
        }
        // Tolerant decode commonly skips a few seconds of corrupt leading NALs
        // before the first clean keyframe (shifting output timestamps by the
        // skipped pre-roll under `-avoid_negative_ts make_zero`) or a truncated
        // final GOP. Allow small boundary losses (<= 5s and <= 1% of duration,
        // with <= 2% packet loss) when all output frames still map cleanly onto
        // the source timeline.
        let small_boundary_loss = src_span > 30_000_000
            && span_diff <= 5_000_000
            && (span_diff as f64 / src_span as f64) <= 0.01
            && missing_pkts <= (src.video.len() / 50).max(150);
        if small_boundary_loss {
            let tail_shift = (last - *out.video.last().unwrap()) - (s0 - o0);
            let out_aligned = !uncovered(&out.video, &src.video, s0 - o0)
                || !uncovered(&out.video, &src.video, s0 - o0 + tail_shift);
            if out_aligned {
                return Ok(None);
            }
        }
        return Err(format!("Incomplete moving-video coverage ({counts}); audio/container duration alone is not sufficient"));
    }

    // Indeo5 AVI has one picture per non-null packet (2-byte null/repeat
    // packets are already excluded on the source timeline). Match actual PTS
    // one-to-one (allow MKV millisecond timebase rounding), not just counts:
    // a held last frame or CFR duplicates must not hide a discontinuity.
    const ISOLATED_DROP_MAX_US: i64 = 250_000;
    let mut pos = 0;
    let mut gaps: Vec<(i64, Option<i64>, usize)> = Vec::new();
    let mut cur_start: Option<i64> = None;
    let mut cur_count: usize = 0;
    for &pts in &src.video {
        let expected = pts - s0 + o0;
        if out
            .video
            .get(pos)
            .is_some_and(|&p| (p - expected).abs() <= 2_000)
        {
            if let Some(gs) = cur_start.take() {
                gaps.push((gs, Some(pts), cur_count));
                cur_count = 0;
            }
            pos += 1;
        } else {
            if out.video.get(pos).is_some_and(|&p| p < expected - 2_000) {
                return Err(format!(
                    "Multiple video gaps or shifted timestamps ({counts})"
                ));
            }
            cur_start.get_or_insert(pts);
            cur_count += 1;
        }
    }
    if let Some(gs) = cur_start {
        gaps.push((gs, None, cur_count));
    }
    if pos != out.video.len() {
        return Err(format!("Unexpected extra video timestamps ({counts})"));
    }
    if gaps.is_empty() {
        return Ok(None);
    }
    // Allow sparse isolated corrupt tile drops (<= 0.25s each, < 0.5% total)
    // alongside at most one significant gap or terminal stall, so real-world
    // damaged Indeo5 streams can trigger decoder restart and pass review.
    let isolated_budget = src.video.len() / 200;
    let mut significant: Vec<(i64, Option<i64>)> = Vec::new();
    let mut isolated_missing: usize = 0;
    for (gs, ge, cnt) in gaps {
        let is_isolated = ge.is_some_and(|e| e - gs <= ISOLATED_DROP_MAX_US);
        if is_isolated {
            isolated_missing += cnt;
        } else {
            significant.push((gs, ge));
        }
    }
    if significant.len() > 1 || isolated_missing > isolated_budget {
        return Err(format!(
            "Multiple video gaps or shifted timestamps ({counts})"
        ));
    }
    let Some((start, resumed)) = significant.into_iter().next() else {
        return Ok(None);
    };
    let review_only = resumed.is_some_and(|end| end - start <= MAX_GAP_US)
        && start > src.video[0]
        && out_last >= last - 2_000;
    let message = if let Some(end) = resumed {
        format!("Missing video {:.3}–{:.3}s ({:.3}s; {counts}). The picture may hold while audio continues.",
            seconds(start - s0), seconds(end - s0), seconds(end - start))
    } else {
        format!("Video stops before {:.3}s ({counts}). Audio/container duration is not evidence of complete video.", seconds(start - s0))
    };
    let mut seeks = Vec::new();
    if !review_only && s0 == 0 && src.video[0] == 0 && start > 0 && last - start >= SECOND / 2 {
        // One fresh decoder attempt. Probe at most three indexed starts:
        // a nearby clean pre-roll or the first two independent frames after
        // the fault. An AVI index flag alone does not prove decodability.
        if let Some(&t) = src
            .keys
            .iter()
            .rev()
            .find(|&&t| t > 0 && t < start && start - t <= 4 * SECOND)
        {
            seeks.push(t);
        }
        let mut after = src
            .keys
            .iter()
            .copied()
            .filter(|&t| t >= start && t - start <= MAX_GAP_US);
        if let Some(first) = after.next() {
            seeks.push(first);
            if let Some(last) = after.next_back().filter(|&last| last > first) {
                seeks.push(last);
            }
        }
    }
    Ok(Some(Interruption {
        message,
        review_only,
        seek_candidates: seeks,
        start,
        last,
    }))
}

pub(crate) fn inspect(
    ffprobe: &Path,
    source: &Path,
    probe: &ProbeResult,
    staged: &Path,
    output: &ProbeResult,
    plan: &TrackPlan,
    cancel: Option<&AtomicBool>,
) -> Result<Option<Interruption>, String> {
    let mapped: Vec<_> = plan
        .tracks
        .iter()
        .filter(|t| t.action != TrackAction::Omit)
        .collect();
    let mut encoded = mapped
        .iter()
        .enumerate()
        .filter(|(_, t)| t.action == TrackAction::EncodeVideo && !t.is_attached_pic);
    let Some((ord, video)) = encoded.next() else {
        return Err("No encoded moving-video track to verify".into());
    };
    if mapped.len() != output.streams.len()
        || encoded.next().is_some()
        || output.streams[ord].codec_type != "video"
    {
        return Err("Cannot establish an unambiguous video stream mapping".into());
    }
    let audio = mapped
        .iter()
        .enumerate()
        .find(|(_, t)| t.codec_type == "audio");
    let exact_avi = probe.format.format_name.eq_ignore_ascii_case("avi")
        && video.codec_name.eq_ignore_ascii_case("indeo5")
        && audio
            .is_none_or(|(_, t)| t.action == TrackAction::Copy && t.codec_name.starts_with("pcm_"));
    let audio_pcm_bps = if exact_avi {
        audio.and_then(|(_, t)| {
            probe
                .streams
                .iter()
                .find(|s| s.index == t.stream_index)
                .and_then(pcm_bytes_per_sec)
        })
    } else {
        None
    };
    let source_tracks = Tracks {
        video: video.stream_index,
        audio: audio.map(|(_, t)| t.stream_index),
        pcm_bytes_per_sec: audio_pcm_bps,
        skip_indeo5_null_frames: exact_avi,
    };
    let out_tracks = Tracks {
        video: output.streams[ord].index,
        audio: audio.map(|(i, _)| output.streams[i].index),
        pcm_bytes_per_sec: audio_pcm_bps,
        skip_indeo5_null_frames: false,
    };
    let src = timeline(ffprobe, source, source_tracks, exact_avi, cancel)
        .map_err(|e| format!("Source timeline: {e}"))?;
    if exact_avi {
        let stream = probe
            .streams
            .iter()
            .find(|v| v.index == video.stream_index)
            .ok_or("Missing source video stream")?;
        if let (Some(n), Some(tb)) = (
            stream.nb_frames,
            stream.time_base.as_deref().and_then(parse_rational),
        ) {
            // A prematurely terminated AVI demux must not define a false
            // reference ending. Do not apply audio-inherited stream.duration.
            let span = seconds(src.video.last().unwrap() - src.video[0]);
            if n > 1 && tb > 0.0 && (n - 1) as f64 * tb > span + 0.25 {
                return Err("Source AVI index extends past readable video packets; completion cannot be verified".into());
            }
        }
    }
    let out = timeline(ffprobe, staged, out_tracks, false, cancel)
        .map_err(|e| format!("Output timeline: {e}"))?;
    compare(&src, &out, exact_avi)
}

/// Verify a fresh decoder can actually emit several frames beyond the
/// break. An AVI index flag or a successful seek/exit alone is insufficient.
pub(crate) fn verified_restart(
    ffprobe: &Path,
    source: &Path,
    gap: &Interruption,
    cancel: &AtomicBool,
) -> Result<i64, String> {
    let mut error = None;
    for &seek in &gap.seek_candidates {
        if cancel.load(Ordering::Relaxed) {
            return Err("Video verification canceled".into());
        }
        let end = gap.start.max(seek) + SECOND;
        let interval = format!("{:.6}%+{:.6}", seconds(seek), seconds(end - seek));
        let required = (end - SECOND / 2).min(gap.last - 2_000);
        if required <= seek {
            continue;
        }
        let ok = scan(
            ffprobe,
            source,
            &[
                "-select_streams",
                "0",
                "-read_intervals",
                &interval,
                "-show_entries",
                "frame=best_effort_timestamp_time:frame_side_data=",
            ],
            Some(cancel),
            move |pipe| {
                let mut first = None;
                let mut last = None;
                let mut count = 0;
                read_lines(pipe, |line| {
                    if line.is_empty() {
                        return Ok(());
                    }
                    let ts = field(line, "best_effort_timestamp_time")
                        .and_then(us)
                        .ok_or("Missing fresh-decoder frame timestamp")?;
                    if last.is_some_and(|t| ts <= t) || ts > end + 10_000 {
                        return Err("Invalid fresh-decoder frame timestamps".into());
                    }
                    first.get_or_insert(ts);
                    last = Some(ts);
                    count += 1;
                    Ok(())
                })?;
                Ok(first.is_some_and(|t| (t - seek).abs() <= 2_000)
                    && last.is_some_and(|t| t >= required)
                    && count >= 3)
            },
        );
        if cancel.load(Ordering::Relaxed) {
            return Err("Video verification canceled".into());
        }
        match ok {
            Ok(true) => return Ok(seek),
            Ok(false) => {}
            // A damaged pre-roll is exactly why the next candidate, on the
            // far side of the break, needs its own fresh decoder.
            Err(reason) => error = Some(format!(" at {:.3}s: {reason}", seconds(seek))),
        }
    }
    Err(format!("No indexed seek near the interruption produced independently verified video{}; original kept",
        error.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeline_of(samples: impl IntoIterator<Item = i64>) -> Timeline {
        Timeline {
            video: samples.into_iter().collect(),
            ..Default::default()
        }
    }

    #[test]
    fn full_audio_and_stretched_last_frame_cannot_hide_truncated_video() {
        let mut src = timeline_of((0..108_523).map(|i| i * 33_367));
        let mut out = timeline_of(src.video.iter().take(5_022).map(|&v| v + 67_000));
        src.audio_first = Some(0);
        out.audio_first = Some(67_000);
        src.audio_end = Some(3_629_560_000);
        out.audio_end = Some(3_629_627_000);
        src.keys = vec![0, 167_000_000, 168_000_000, 169_000_000, 172_000_000];
        let gap = compare(&src, &out, true).unwrap().unwrap();
        assert!(gap.message.contains("5022 of 108523"));
        assert!(!gap.review_only);
        assert_eq!(
            gap.seek_candidates,
            vec![167_000_000, 168_000_000, 169_000_000]
        );
        assert!(compare(&src, &out, false).is_err());
    }

    #[test]
    fn tolerant_decode_small_leading_loss_passes_coverage() {
        // 29-minute 24fps video (~41,986 frames) where tolerant decode skips 3s (72 frames) of corrupt leading NALs
        // and `-avoid_negative_ts make_zero` shifts the output start back to 0.
        let frame_us = 41_667i64;
        let total = 41_986usize;
        let skipped = 72usize;
        let src = timeline_of((0..total).map(|i| i as i64 * frame_us));
        let out = timeline_of((0..(total - skipped)).map(|i| i as i64 * frame_us));
        assert_eq!(compare(&src, &out, false), Ok(None));
    }

    #[test]
    fn true_vfr_sparse_frames_survive_mux_shift_and_b_frame_reordering() {
        let mut src = timeline_of([0, 31_900, 35_329_400, 35_360_500]);
        let mut out = timeline_of([67_000, 35_396_000, 99_000, 35_428_000]);
        let tracks = Tracks {
            video: 0,
            audio: None,
            pcm_bytes_per_sec: None,
            skip_indeo5_null_frames: false,
        };
        src.finish(tracks).unwrap();
        out.finish(tracks).unwrap();
        for exact in [false, true] {
            assert!(compare(&src, &out, exact).unwrap().is_none());
        }
        out.video[2] -= 500_000;
        assert!(compare(&src, &out, true).is_err());
        assert!(compare(&src, &out, false).is_err());
    }

    #[test]
    fn single_gap_must_be_reviewed_and_cannot_be_traded_for_a_shift_or_missing_audio() {
        let mut src = timeline_of((0..100).map(|i| i * 40_000));
        let mut out = timeline_of(
            src.video
                .iter()
                .copied()
                .filter(|&t| !(400_000..1_800_000).contains(&t)),
        );
        let gap = compare(&src, &out, true).unwrap().unwrap();
        assert!(
            gap.review_only && gap.message.contains("1.400s") && gap.seek_candidates.is_empty()
        );
        out.video.remove(20);
        assert!(compare(&src, &out, true).is_err());
        let mut out = timeline_of(
            src.video
                .iter()
                .copied()
                .filter(|&t| !(400_000..2_480_000).contains(&t)),
        );
        assert!(!compare(&src, &out, true).unwrap().unwrap().review_only);
        src.audio_first = Some(0);
        src.audio_end = Some(4_000_000);
        out.audio_first = Some(0);
        out.audio_end = Some(2_000_000);
        assert!(compare(&src, &out, true).is_err());
        out.audio_end = src.audio_end;
        out.audio_broken = true;
        assert!(compare(&src, &out, true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn corrupt_pre_roll_does_not_suppress_a_later_clean_seek() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ms-video-seek-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("fake-probe");
        std::fs::write(
            &path,
            r#"#!/bin/sh
case "$*" in
  *1.000000%*) exit 1 ;;
  *2.000000%*) echo 'best_effort_timestamp_time=N/A' ;;
  *3.000000%*) printf 'best_effort_timestamp_time=%s
' 3.0 3.3 3.6 ;;
  *) exit 2 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let gap = Interruption {
            message: String::new(),
            review_only: false,
            seek_candidates: vec![SECOND, 2 * SECOND, 3 * SECOND],
            start: 2 * SECOND,
            last: 8 * SECOND,
        };
        let cancel = AtomicBool::new(false);
        assert_eq!(
            verified_restart(&path, &path, &gap, &cancel).unwrap(),
            3 * SECOND
        );
        cancel.store(true, Ordering::Relaxed);
        assert!(verified_restart(&path, &path, &gap, &cancel)
            .unwrap_err()
            .contains("canceled"));
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cancel_a_stalled_probe_even_when_the_child_emits_no_packets() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("ms-video-cancel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("fake-probe");
        std::fs::write(&path, "#!/bin/sh\nexec /bin/sleep 10\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let signal = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            flag.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let result = timeline(
            &path,
            &path,
            Tracks {
                video: 0,
                audio: None,
                pcm_bytes_per_sec: None,
                skip_indeo5_null_frames: false,
            },
            false,
            Some(&cancel),
        );
        signal.join().unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert!(matches!(result, Err(e) if e.contains("canceled")));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn malformed_or_missing_video_evidence_fails_closed() {
        let mut t = Timeline::default();
        let tracks = Tracks {
            video: 2,
            audio: Some(3),
            pcm_bytes_per_sec: None,
            skip_indeo5_null_frames: false,
        };
        assert!(t.finish(tracks).is_err());
        for pts in ["N/A", "inf", "NaN", "1e20"] {
            assert!(t
                .packet(
                    &format!("pts_time={pts}|stream_index=2|dts_time=N/A"),
                    tracks,
                    true
                )
                .is_err());
        }
        t.packet("stream_index=0|pts_time=0.0|flags=K__", tracks, true)
            .unwrap();
        assert!(t.video.is_empty()); // cover art
        t.packet(
            "stream_index=2|pts_time=N/A|dts_time=0.01|flags=K__",
            tracks,
            true,
        )
        .unwrap();
        assert_eq!(t.keys, vec![10_000]);
        assert!(t.finish(tracks).is_err());
    }

    #[test]
    fn mkv_submillisecond_pcm_tail_packets_do_not_block_interruption_detection() {
        let tracks = Tracks {
            video: 0,
            audio: Some(1),
            pcm_bytes_per_sec: Some(48_000 * 2 * 2),
            skip_indeo5_null_frames: true,
        };
        let mut src = Timeline::default();
        let mut out = Timeline::default();
        for i in 0..100 {
            let vline = format!(
                "stream_index=0|pts_time={:.6}|flags={}|size=1200",
                i as f64 * 0.033367,
                if i % 10 == 0 { "K__" } else { "___" }
            );
            src.packet(&vline, tracks, true).unwrap();
            if i < 40 {
                out.packet(&vline, tracks, false).unwrap();
            }
        }
        // Normal PCM chunk followed by 16-byte (83 us) tail packets whose duration
        // rounds to N/A in Matroska's 1 ms timebase.
        src.packet(
            "stream_index=1|pts_time=0.000000|duration_time=0.015229|size=2924",
            tracks,
            false,
        )
        .unwrap();
        out.packet(
            "stream_index=1|pts_time=0.000000|duration_time=0.015000|size=2924",
            tracks,
            false,
        )
        .unwrap();
        for i in 0..12 {
            let src_pts = 0.015229 + i as f64 * 0.000083333;
            src.packet(
                &format!(
                    "stream_index=1|pts_time={src_pts:.6}|duration_time=0.000083|size=16"
                ),
                tracks,
                false,
            )
            .unwrap();
            let out_pts = if i < 8 { 0.015 } else { 0.016 };
            out.packet(
                &format!(
                    "stream_index=1|pts_time={out_pts:.6}|duration_time=N/A|size=16"
                ),
                tracks,
                false,
            )
            .unwrap();
        }
        src.finish(tracks).unwrap();
        out.finish(tracks).unwrap();
        assert!(!src.audio_broken);
        assert!(!out.audio_broken);
        assert_eq!(src.audio_bytes, out.audio_bytes);
        let gap = compare(&src, &out, true)
            .expect("sub-ms MKV PCM tail must not trigger audio_broken")
            .expect("should detect video interruption for Indeo5 restart");
        assert!(!gap.review_only);
        assert!(!gap.seek_candidates.is_empty());
    }

    #[test]
    fn indeo5_null_repeat_packets_do_not_block_terminal_stall_restart() {
        let src_tracks = Tracks {
            video: 0,
            audio: None,
            pcm_bytes_per_sec: None,
            skip_indeo5_null_frames: true,
        };
        let out_tracks = Tracks {
            skip_indeo5_null_frames: false,
            ..src_tracks
        };
        let mut src = Timeline::default();
        let mut out = Timeline::default();
        for i in 0..200 {
            let is_null = i < 40 && i % 2 == 1;
            let sz = if is_null { 2 } else { 1500 };
            let flags = if i % 10 == 0 { "K__" } else { "___" };
            let line = format!(
                "stream_index=0|pts_time={:.6}|flags={flags}|size={sz}",
                i as f64 * 0.033367
            );
            src.packet(&line, src_tracks, true).unwrap();
            if i < 60 && !is_null {
                out.packet(&line, out_tracks, false).unwrap();
            }
        }
        src.finish(src_tracks).unwrap();
        out.finish(out_tracks).unwrap();
        let gap = compare(&src, &out, true)
            .expect("2-byte Indeo5 null frames must not look like multiple gaps")
            .expect("terminal stall must trigger Indeo5 restart");
        assert!(!gap.review_only);
        assert!(!gap.seek_candidates.is_empty());
    }

    #[test]
    fn indeo5_restart_output_tolerates_sparse_isolated_corrupt_frames() {
        let src = timeline_of((0..5_000).map(|i| i * 33_367));
        // One 1.1s interior gap from the Indeo5 restart plus 3 isolated 1-frame
        // corrupt tile drops (< 0.5% of 5000 frames).
        let out = timeline_of(src.video.iter().copied().enumerate().filter_map(|(i, t)| {
            let in_restart_gap = (1_000..1_033).contains(&i);
            let isolated_drop = matches!(i, 2_000 | 3_000 | 4_000);
            (!in_restart_gap && !isolated_drop).then_some(t)
        }));
        let gap = compare(&src, &out, true)
            .expect("sparse isolated corrupt frames must not fail verification")
            .expect("1.1s restart gap must still require review");
        assert!(gap.review_only);
        assert!(gap.seek_candidates.is_empty());
    }
}
