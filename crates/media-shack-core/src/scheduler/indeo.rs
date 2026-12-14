//! One bounded fallback for a specific failure mode: a continuous Indeo5
//! decoder stops producing frames, but a fresh decoder at an indexed frame
//! demonstrably works. Neither remuxing nor relaxing -max_error_rate fixes it.
use super::{source_fingerprint_matches, Scheduler};
use crate::models::*;
use crate::planner::build_track_plan;
use crate::platform::{capture_file_identity, capture_file_identity_with_blake3};
use crate::runner::{run_ffmpeg_attempt_with_pid, EncodeRunOutcome, RunEncodeParams};
use crate::verify::coverage::{seconds, verified_restart, Interruption};
use crate::verify::{verify_with_cancel, VerificationReport};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// This is deliberately not a general argv transformer. Require the trusted
/// planner's unmodified single-video AVI graph and one optional copied PCM
/// stream. Never replace a user filter, alter stream choices, or synthesize
/// new audio/timestamps. The normal encode path stays unchanged.
fn split_decoder_plan(job: &JobRecord, seek: i64) -> Result<TrackPlan, String> {
    let source = Path::new(&job.source_path);
    let probe = job.probe.as_ref().ok_or("Missing source metadata")?;
    let mut plan = build_track_plan(source, probe, &job.recipe, &job.compat_overrides);
    if !plan.is_ready
        || job.recipe.family != PresetFamily::Archive
        || job.recipe.container != ContainerFormat::Mkv
        || !job.recipe.parsed_custom_flags().is_empty()
        || !probe.format.format_name.eq_ignore_ascii_case("avi")
        || !matches!(plan.tracks.len(), 1 | 2)
        || plan.tracks[0].stream_index != 0
        || plan.tracks[0].action != TrackAction::EncodeVideo
        || plan.tracks[0].codec_name != "indeo5"
        || plan.tracks.get(1).is_some_and(|a| {
            a.stream_index != 1
                || a.action != TrackAction::Copy
                || !a.codec_name.starts_with("pcm_")
        })
        || job
            .plan
            .as_ref()
            .is_none_or(|stored| stored.argv != plan.argv)
    {
        return Err("Automatic decoder restart requires the standard Indeo5 AVI to MKV plan with copied PCM or no audio".into());
    }
    let time_base = probe
        .streams
        .first()
        .and_then(|s| s.time_base.as_ref())
        .filter(|tb| crate::planner::parse_rational(tb).is_some_and(|v| v.is_finite() && v > 0.0))
        .ok_or("No trustworthy AVI video time base")?;
    let args = &mut plan.argv;
    let input = args.iter().position(|a| a == "-i").ok_or("Missing input")?;
    let video_map = args
        .windows(2)
        .position(|w| w == ["-map", "0:0"])
        .ok_or("Missing video mapping")?;
    let mut graph = "[1:0][2:0]interleave=nb_inputs=2:duration=longest".to_string();
    if let Some(filter) = args.iter().position(|a| a == "-filter:v:0") {
        let chain = args.get(filter + 1).ok_or("Missing planned video filter")?;
        graph.push(',');
        graph.push_str(chain);
        args.drain(filter..filter + 2);
    }
    graph.push_str("[recovered_video]");
    let stamp = format!("{:.6}", seconds(seek));
    // Input 0 retains the complete, untouched audio, metadata and chapters.
    // The other inputs have distinct decoder contexts. Interleave timestamps
    // instead of concatenating durations or compressing time across a hole.
    let mut extra = Vec::<String>::new();
    for flag in ["-t", "-ss"] {
        extra.extend(
            [
                "-protocol_whitelist",
                "file,pipe",
                "-fflags",
                "+genpts",
                "-err_detect",
                "ignore_err",
                "-an",
            ]
            .map(String::from),
        );
        if plan.preserve_rotation {
            extra.push("-noautorotate".into());
        }
        extra.extend([
            flag.into(),
            stamp.clone(),
            "-i".into(),
            job.source_path.clone(),
        ]);
    }
    extra.extend([
        "-filter_complex".into(),
        graph,
        "-enc_time_base:v:0".into(),
        time_base.clone(),
    ]);
    args[video_map + 1] = "[recovered_video]".into();
    args.splice(video_map..video_map, extra);
    args.insert(input, "-copyts".into());
    Ok(plan)
}

fn unchanged(job: &JobRecord) -> Result<(), String> {
    let source = Path::new(&job.source_path);
    let expected = job
        .source_fingerprint
        .as_ref()
        .ok_or("Missing original identity")?;
    let current = if expected.full_blake3.is_some() {
        capture_file_identity_with_blake3(source)?
    } else {
        capture_file_identity(source)?
    };
    if expected.file_id != current.file_id
        || expected.volume_id != current.volume_id
        || !source_fingerprint_matches(expected, &current)
    {
        return Err("Original changed during video recovery; refusing publication".into());
    }
    Ok(())
}

impl Scheduler {
    /// An optional review reason is NOT permission to publish. It routes the
    /// candidate to a non-pending, copy-only staging state.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_video_interruption(
        &self,
        queue: &QueueTab,
        job: &mut JobRecord,
        ffmpeg: &Path,
        ffprobe: &Path,
        staging: &Path,
        partial: &Path,
        attempt: &str,
        reserve: u64,
        cancel: &Arc<AtomicBool>,
        suspend: &Arc<AtomicBool>,
        gap: Interruption,
        report: &mut VerificationReport,
        diagnostics: &mut String,
    ) -> Result<Option<String>, String> {
        unchanged(job)?;
        let source = std::path::PathBuf::from(&job.source_path);
        let mut review = None;
        if gap.review_only {
            review = Some(gap.message);
        } else {
            let split = verified_restart(ffprobe, &source, &gap, cancel)?;
            let mut retry = job.clone();
            retry.plan = Some(split_decoder_plan(job, split)?);
            let note = format!("Indeo5 decoder restart at {:.3}s", seconds(split));
            if cancel.load(Ordering::Relaxed) {
                return Err("Canceled".into());
            }
            unchanged(job)?;
            // Only the rejected, unpublished file inside this attempt's own
            // staging directory is discarded. The fresh FFmpeg still uses -n.
            if partial.parent() != Some(staging)
                || !std::fs::symlink_metadata(partial).is_ok_and(|m| m.file_type().is_file())
            {
                return Err("Invalid retry staging path".into());
            }
            std::fs::remove_file(partial)
                .map_err(|e| format!("Cannot discard incomplete stage: {e}"))?;
            job.status = JobStatus::Encoding;
            job.status_reason = Some(format!("{note} · one recovery pass"));
            self.db.upsert_job(job)?;
            self.emit_snapshot_changed();
            let sink = self.event_sink.clone();
            let progresses = self.active_progresses.clone();
            let progress = self.active_progress.clone();
            let started = std::time::Instant::now();
            let outcome = run_ffmpeg_attempt_with_pid(
                RunEncodeParams {
                    ffmpeg_path: ffmpeg,
                    job: &retry,
                    attempt_id: attempt,
                    staging_dir: staging,
                    partial_path: partial,
                    priority: queue.priority,
                    reserve_bytes: reserve,
                    early_abort: None,
                    cancel_flag: cancel,
                    suspend_flag: Some(suspend),
                    preview_pipe_dir: None,
                    preview_buffer: None,
                    on_progress: Box::new(move |ev| {
                        if let Ok(mut map) = progresses.lock() {
                            map.insert(ev.job_id.clone(), ev.clone());
                        }
                        if let Ok(mut active) = progress.lock() {
                            *active = Some(ev.clone());
                        }
                        if let Ok(sink) = sink.lock() {
                            if let Some(ref emit) = *sink {
                                emit(
                                    "job_progress",
                                    serde_json::to_value(&ev).unwrap_or_default(),
                                );
                            }
                        }
                    }),
                },
                Some(&self.active_encode_pids),
            );
            job.encode_elapsed_secs =
                Some(job.encode_elapsed_secs.unwrap_or_default() + started.elapsed().as_secs_f64());
            self.clear_job_progress(&job.id);
            match outcome {
                EncodeRunOutcome::Finished {
                    diagnostics: retry_log,
                    ..
                } => {
                    diagnostics.push_str(&format!("\n{}\n{note}\n{retry_log}", gap.message));
                }
                EncodeRunOutcome::Failed { error_message, .. } => {
                    return Err(format!("{note} failed: {error_message}"))
                }
                EncodeRunOutcome::Canceled { .. } => return Err("Canceled".into()),
                EncodeRunOutcome::DiskReserveCrossed { .. } => {
                    return Err("Recovery stopped at disk reserve".into())
                }
                EncodeRunOutcome::EarlyAbortedBelowSavings { .. } => {
                    return Err("Recovery stopped before completion".into())
                }
            }
            job.status = JobStatus::Verifying;
            job.status_reason =
                Some("Checking recovered video timestamps and full A/V decode…".into());
            self.db.upsert_job(job)?;
            self.emit_snapshot_changed();
            let mut remaining = None;
            let verified = verify_with_cancel(
                ffprobe,
                ffmpeg,
                &source,
                job.probe.as_ref().ok_or("Missing source probe")?,
                partial,
                &job.recipe,
                job.plan.as_ref().ok_or("Missing track plan")?,
                true,
                Some(cancel),
                &mut remaining,
            );
            if verified.passed {
                let summary = format!("{note} · video timestamps and full A/V decode verified");
                if job.output_mode == OutputMode::ReplaceOriginal
                    || job.cleanup_policy == CleanupPolicy::TrashAfterEachFile
                {
                    review = Some(summary.clone());
                }
                *report = verified;
                report.summary = summary;
            } else if let Some(residual) = remaining.filter(|r| r.review_only) {
                review = Some(format!("{note}. {}", residual.message));
                *report = verified;
            } else {
                return Err(format!(
                    "{note} did not restore coverage: {}",
                    verified.details
                ));
            }
        }
        if review.is_some() && !report.full_decode_verified {
            crate::integrity::run_full_decode_check_cancellable(ffmpeg, partial, cancel, true)?;
        }
        unchanged(job)?;
        Ok(review)
    }
}
