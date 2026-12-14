use crate::models::*;
use crate::planner::{parse_rational, probe_file, probe_file_with_cancel};
use std::sync::atomic::AtomicBool;
pub(crate) mod coverage;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct VerificationReport {
    pub passed: bool,
    pub output_bytes: u64,
    pub full_decode_verified: bool,
    pub summary: String,
    pub details: String,
}

#[allow(clippy::too_many_arguments)]
pub fn verify_staged_output(
    ffprobe_path: &Path,
    ffmpeg_path: &Path,
    source_path: &Path,
    source_probe: &ProbeResult,
    staged_path: &Path,
    recipe: &EncodeRecipe,
    plan: &TrackPlan,
    require_full_decode: bool,
) -> VerificationReport {
    verify_with_cancel(
        ffprobe_path,
        ffmpeg_path,
        source_path,
        source_probe,
        staged_path,
        recipe,
        plan,
        require_full_decode,
        None,
        &mut None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_with_cancel(
    ffprobe_path: &Path,
    ffmpeg_path: &Path,
    source_path: &Path,
    source_probe: &ProbeResult,
    staged_path: &Path,
    recipe: &EncodeRecipe,
    plan: &TrackPlan,
    require_full_decode: bool,
    cancel: Option<&AtomicBool>,
    interruption: &mut Option<coverage::Interruption>,
) -> VerificationReport {
    *interruption = None;
    let meta = match std::fs::metadata(staged_path) {
        Ok(m) => m,
        Err(e) => {
            return VerificationReport {
                passed: false,
                output_bytes: 0,
                full_decode_verified: false,
                summary: "Staged output missing".to_string(),
                details: format!("Cannot stat {}: {e}", staged_path.display()),
            };
        }
    };
    let output_bytes = meta.len();
    if output_bytes == 0 {
        return VerificationReport {
            passed: false,
            output_bytes: 0,
            full_decode_verified: false,
            summary: "Output file is empty".to_string(),
            details: "Staged output has 0 bytes.".to_string(),
        };
    }

    let out_probe = match probe_file_with_cancel(ffprobe_path, staged_path, cancel) {
        Ok(p) => p,
        Err(e) => {
            return VerificationReport {
                passed: false,
                output_bytes,
                full_decode_verified: false,
                summary: "Output probe failed".to_string(),
                details: format!("ffprobe failed on staged file: {e}"),
            };
        }
    };

    let tolerant_decode = recipe.tolerant_decode
        || crate::planner::requires_tolerant_decode(source_path, source_probe);

    let mut mismatches: Vec<String> = Vec::new();
    let expected_tracks: Vec<&TrackDecision> = plan
        .tracks
        .iter()
        .filter(|t| !matches!(t.action, TrackAction::Omit))
        .collect();

    if out_probe.streams.len() != expected_tracks.len() {
        mismatches.push(format!(
            "Stream count mismatch: expected {}, got {}",
            expected_tracks.len(),
            out_probe.streams.len()
        ));
    }

    for (ord, expected) in expected_tracks.iter().enumerate() {
        let Some(actual) = out_probe.streams.get(ord) else {
            continue;
        };
        let src_stream = source_probe
            .streams
            .iter()
            .find(|s| s.index == expected.stream_index);

        match expected.action {
            TrackAction::EncodeVideo => {
                let want_codec = match recipe.codec {
                    VideoCodec::Hevc => "hevc",
                    VideoCodec::Av1 => "av1",
                };
                if actual.codec_name != want_codec {
                    mismatches.push(format!(
                        "Video codec mismatch: expected {want_codec}, got {}",
                        actual.codec_name
                    ));
                }
                if let Some(src) = src_stream {
                    let (exp_w, exp_h) = match plan.target_dimensions {
                        Some((tw, th)) => (Some(tw), Some(th)),
                        None => (src.width, src.height),
                    };
                    if actual.width != exp_w || actual.height != exp_h {
                        mismatches.push(format!(
                            "Dimension mismatch: expected {:?}x{:?}, got {:?}x{:?}",
                            exp_w, exp_h, actual.width, actual.height
                        ));
                    }
                    if let Some(ref target_pf) = plan.target_pix_fmt {
                        if actual.pix_fmt.as_deref() != Some(target_pf.as_str()) {
                            mismatches.push(format!(
                                "Pixel format mismatch: expected {target_pf}, got {:?}",
                                actual.pix_fmt
                            ));
                        }
                    }
                    if plan.preserve_rotation && src.rotation != actual.rotation {
                        mismatches.push(format!(
                            "Rotation mismatch: expected {:?}, got {:?}",
                            src.rotation, actual.rotation
                        ));
                    }
                    if !tolerant_decode {
                        check_stream_duration(src, actual, &mut mismatches);
                    }
                }
            }
            TrackAction::Copy => {
                if let Some(src) = src_stream {
                    if actual.codec_name != src.codec_name {
                        mismatches.push(format!(
                            "Copied stream #{} codec mismatch: expected {}, got {}",
                            expected.stream_index, src.codec_name, actual.codec_name
                        ));
                    }
                    if actual.disposition.default != src.disposition.default
                        || actual.disposition.forced != src.disposition.forced
                    {
                        mismatches.push(format!(
                            "Disposition mismatch on stream #{}",
                            expected.stream_index
                        ));
                    }
                }
            }
            TrackAction::TranscodeAudioAac => {
                if actual.codec_name != "aac" {
                    mismatches.push(format!(
                        "Audio fallback codec mismatch: expected aac, got {}",
                        actual.codec_name
                    ));
                }
            }
            TrackAction::ConvertSubMovText => {
                if actual.codec_name != "mov_text" {
                    mismatches.push(format!(
                        "Subtitle fallback codec mismatch: expected mov_text, got {}",
                        actual.codec_name
                    ));
                }
            }
            TrackAction::Omit => {}
        }
    }

    if out_probe.chapters.len() != source_probe.chapters.len() {
        mismatches.push(format!(
            "Chapter count mismatch: expected {}, got {}",
            source_probe.chapters.len(),
            out_probe.chapters.len()
        ));
    }

    // Format duration / completeness check
    if tolerant_decode {
        if let Some(od) = out_probe.format.duration_secs {
            if od <= 0.0 {
                mismatches.push("Tolerant decode produced 0s output duration".to_string());
            }
        }
        if recipe.family == PresetFamily::Archive && crate::planner::overrides_video_timing(recipe) {
            mismatches.push(crate::planner::TIMING_OVERRIDE_MESSAGE.into());
        }
        if mismatches.is_empty() && recipe.family == PresetFamily::Archive {
            match coverage::inspect(
                ffprobe_path,
                source_path,
                source_probe,
                staged_path,
                &out_probe,
                plan,
                cancel,
            ) {
                Ok(None) => {}
                Ok(Some(gap)) => {
                    mismatches.push(gap.message.clone());
                    *interruption = Some(gap);
                }
                Err(e) => mismatches.push(format!("Video coverage check failed: {e}")),
            }
        }
    } else {
        match (
            source_probe.format.duration_secs,
            out_probe.format.duration_secs,
        ) {
            (Some(sd), Some(od)) if sd > 0.0 => {
                let tol = compute_duration_tolerance(source_probe, sd);
                if (sd - od).abs() > tol {
                    mismatches.push(format!(
                        "Duration mismatch: source {sd:.3}s vs output {od:.3}s (tol {tol:.3}s)"
                    ));
                }
            }
            _ => {
                // Missing duration requires a frame-count completeness check against source
                match (
                    count_video_frames(ffprobe_path, source_path),
                    count_video_frames(ffprobe_path, staged_path),
                ) {
                    (Ok(sf), Ok(of)) if sf > 0 => {
                        if sf != of {
                            mismatches.push(format!(
                                "Frame count completeness mismatch (unknown duration): source {sf} frames vs output {of} frames"
                            ));
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        mismatches.push(format!("Completeness frame count failed: {e}"));
                    }
                    _ => {
                        mismatches.push(
                            "Could not verify completeness: missing duration and 0 video frames"
                                .to_string(),
                        );
                    }
                }
            }
        }
    }

    if !mismatches.is_empty() {
        return VerificationReport {
            passed: false,
            output_bytes,
            full_decode_verified: false,
            summary: "Output verification failed".to_string(),
            details: mismatches.join("\n"),
        };
    }

    let mut full_decode_ok = false;
    if require_full_decode {
        let result = match cancel {
            Some(flag) => crate::integrity::run_full_decode_check_cancellable(
                ffmpeg_path,
                staged_path,
                flag,
                true,
            ),
            None => run_full_decode_check(ffmpeg_path, staged_path),
        };
        match result {
            Ok(()) => full_decode_ok = true,
            Err(e) => {
                return VerificationReport {
                    passed: false,
                    output_bytes,
                    full_decode_verified: false,
                    summary: "Full A/V decode check failed".to_string(),
                    details: e,
                };
            }
        }
    }

    VerificationReport {
        passed: true,
        output_bytes,
        full_decode_verified: full_decode_ok,
        summary: if full_decode_ok {
            if tolerant_decode {
                "Verified structure, timing and full A/V decode (tolerant decode)".to_string()
            } else {
                "Verified structure, timing, and full A/V decode".to_string()
            }
        } else if tolerant_decode {
            "Verified structure and streams (tolerant decode)".to_string()
        } else {
            "Verified structure, streams, and timing".to_string()
        },
        details: format!("{} bytes verified cleanly", output_bytes),
    }
}

fn compute_duration_tolerance(source_probe: &ProbeResult, duration_secs: f64) -> f64 {
    let mut tb_max = 0.002f64;
    let mut frame_dur = 0.04f64;
    if let Some(vs) = source_probe
        .streams
        .iter()
        .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
    {
        if let Some(tb) = vs.time_base.as_deref().and_then(parse_rational) {
            tb_max = tb_max.max(tb);
        }
        if let Some(fps) = vs
            .avg_frame_rate
            .as_deref()
            .or(vs.r_frame_rate.as_deref())
            .and_then(parse_rational)
        {
            if fps > 0.0 {
                frame_dur = 1.0 / fps;
            }
        }
    }
    // Permit codec delay (up to ~6 frames) + time base rounding + 0.5s floor, or 1% for multi-hour files
    let base_tol = 0.5f64.max(6.0 * frame_dur + 4.0 * tb_max);
    base_tol.max(duration_secs * 0.005)
}

fn check_stream_duration(src: &StreamInfo, actual: &StreamInfo, mismatches: &mut Vec<String>) {
    if let (Some(sd), Some(od)) = (src.duration_secs, actual.duration_secs) {
        if sd > 0.0 {
            let tol = 0.75f64.max(sd * 0.01);
            if (sd - od).abs() > tol {
                mismatches.push(format!(
                    "Video stream duration mismatch: source {sd:.3}s vs output {od:.3}s"
                ));
            }
        }
    }
}

fn count_video_frames(ffprobe_path: &Path, file_path: &Path) -> Result<u64, String> {
    let mut cmd = Command::new(ffprobe_path);
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-select_streams",
        "v:0",
        "-count_frames",
        "-show_entries",
        "stream=nb_read_frames",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(file_path);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("ffprobe frame count error: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    txt.trim()
        .lines()
        .next()
        .and_then(|l| l.trim().parse::<u64>().ok())
        .ok_or_else(|| format!("Unexpected frame count output: {}", txt.trim()))
}

pub fn run_full_decode_check(ffmpeg_path: &Path, media_path: &Path) -> Result<(), String> {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args([
        "-v",
        "error",
        "-xerror",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ])
    .arg(media_path)
    .args(["-map", "0", "-f", "null", "-"]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to spawn ffmpeg for full decode: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("Full decode failed with exit {:?}", out.status.code())
        } else {
            stderr
        });
    }
    Ok(())
}

/// A previous release could accept an audio-length container even after video
/// stopped. A successful decode of that shortened file is NOT proof of coverage.
pub(crate) fn needs_coverage(job: &JobRecord) -> bool {
    job.recipe.family == PresetFamily::Archive
        && (job.recipe.tolerant_decode
            || job.probe.as_ref().is_some_and(|p| {
                crate::planner::requires_tolerant_decode(Path::new(&job.source_path), p)
            })
            || job
                .plan
                .as_ref()
                .is_some_and(|p| p.argv.iter().any(|a| a == "-max_error_rate")))
}

pub(crate) fn require_existing_coverage(
    job: &JobRecord,
    ffprobe: Option<&Path>,
    output: &Path,
) -> Result<(), String> {
    if !needs_coverage(job) {
        return Ok(());
    }
    if crate::planner::overrides_video_timing(&job.recipe) {
        return Err(crate::planner::TIMING_OVERRIDE_MESSAGE.into());
    }
    let ffprobe =
        ffprobe.ok_or("ffprobe is required to verify legacy video coverage; original kept")?;
    let source = Path::new(&job.source_path);
    let source_probe = job
        .probe
        .as_ref()
        .ok_or("Missing source probe; cannot verify video coverage")?;
    let plan = job
        .plan
        .as_ref()
        .ok_or("Missing track plan; cannot verify video coverage")?;
    let output_probe = probe_file(ffprobe, output)?;
    match coverage::inspect(
        ffprobe,
        source,
        source_probe,
        output,
        &output_probe,
        plan,
        None,
    )? {
        None => Ok(()),
        Some(gap) => Err(format!(
            "{} Original kept. Re-encode from the original.",
            gap.message
        )),
    }
}
