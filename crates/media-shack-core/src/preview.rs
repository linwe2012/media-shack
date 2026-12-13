use crate::models::*;
use crate::runner::PreviewPacketBuffer;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type LiveJpegSlot = Arc<Mutex<Option<(u64, f64, Vec<u8>)>>>;

/// Owned snapshot of the two compressed frames, without an IPC encoding.
/// Consumers do their decoding and delta math after releasing the slot locks.
pub struct LiveFrameBytes {
    pub info: Option<LivePreviewInfo>,
    pub matched_ts_secs: Option<f64>,
    pub original: Option<Vec<u8>>,
    pub encoded: Option<Vec<u8>>,
}

/// Manages both the 15-second pre-encode sample comparison and the on-demand live mid-encode preview worker.
#[derive(Clone)]
pub struct PreviewManager {
    pub preview_dir: PathBuf,
    pub sample_state: Arc<Mutex<Option<SamplePreviewState>>>,
    pub live_info: Arc<Mutex<Option<LivePreviewInfo>>>,
    pub latest_live_jpeg: LiveJpegSlot,
    pub latest_live_orig_jpeg: LiveJpegSlot,
    pub live_stop_flag: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    pub live_session_id: Arc<AtomicU64>,
    pub live_request_seq: Arc<AtomicU64>,
    pub live_state_lock: Arc<Mutex<()>>,
    pub live_media_time: Arc<Mutex<f64>>,
    pub live_media_times: Arc<Mutex<HashMap<String, f64>>>,
    pub live_seek_target: Arc<Mutex<Option<f64>>>,
    pub live_last_read: Arc<Mutex<Instant>>,
    pub active_packet_buffer: Arc<Mutex<HashMap<String, PreviewPacketBuffer>>>,
    pub active_partial_path: Arc<Mutex<HashMap<String, (PathBuf, ContainerFormat)>>>,
    pub active_source_path: Arc<Mutex<HashMap<String, PathBuf>>>,
}

impl PreviewManager {
    pub fn new(app_data_dir: &Path) -> Self {
        let preview_dir = app_data_dir.join("previews");
        let _ = std::fs::create_dir_all(&preview_dir);
        Self {
            preview_dir,
            sample_state: Arc::new(Mutex::new(None)),
            live_info: Arc::new(Mutex::new(None)),
            latest_live_jpeg: Arc::new(Mutex::new(None)),
            latest_live_orig_jpeg: Arc::new(Mutex::new(None)),
            live_stop_flag: Arc::new(Mutex::new(None)),
            live_session_id: Arc::new(AtomicU64::new(0)),
            live_request_seq: Arc::new(AtomicU64::new(0)),
            live_state_lock: Arc::new(Mutex::new(())),
            live_media_time: Arc::new(Mutex::new(0.0)),
            live_media_times: Arc::new(Mutex::new(HashMap::new())),
            live_seek_target: Arc::new(Mutex::new(None)),
            live_last_read: Arc::new(Mutex::new(Instant::now())),
            active_packet_buffer: Arc::new(Mutex::new(HashMap::new())),
            active_partial_path: Arc::new(Mutex::new(HashMap::new())),
            active_source_path: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn mark_sample_stale_if_matching(&self, job_id: &str) {
        if let Ok(mut st) = self.sample_state.lock() {
            if let Some(ref mut s) = *st {
                if s.job_id == job_id {
                    s.stale = true;
                }
            }
        }
    }

    pub fn set_active_encode_source(
        &self,
        job_id: &str,
        partial_path: &Path,
        container: ContainerFormat,
        packet_buffer: Option<PreviewPacketBuffer>,
    ) {
        if let Ok(mut mts) = self.live_media_times.lock() {
            mts.insert(job_id.to_string(), 0.0);
        }
        if let Ok(mut ap) = self.active_partial_path.lock() {
            ap.insert(job_id.to_string(), (partial_path.to_path_buf(), container));
        }
        if let Ok(mut pb) = self.active_packet_buffer.lock() {
            if let Some(buf) = packet_buffer {
                pb.insert(job_id.to_string(), buf);
            } else {
                pb.remove(job_id);
            }
        }
        let viewing_this_job = self
            .live_info
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|i| i.job_id == job_id))
            .unwrap_or(false);
        if viewing_this_job {
            if let Ok(mut mt) = self.live_media_time.lock() {
                *mt = 0.0;
            }
            if let Ok(mut st) = self.live_seek_target.lock() {
                *st = None;
            }
            if let Ok(mut lj) = self.latest_live_jpeg.lock() {
                *lj = None;
            }
            if let Ok(mut loj) = self.latest_live_orig_jpeg.lock() {
                *loj = None;
            }
        }
    }

    pub fn set_active_encode_source_path(&self, job_id: &str, source_path: &Path) {
        if let Ok(mut sp) = self.active_source_path.lock() {
            sp.insert(job_id.to_string(), source_path.to_path_buf());
        }
    }

    pub fn clear_active_encode_source_for_job(&self, job_id: &str) {
        let viewing_this_job = self
            .live_info
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|i| i.job_id == job_id))
            .unwrap_or(false);
        if viewing_this_job {
            self.stop_live_preview();
            if let Ok(mut mt) = self.live_media_time.lock() {
                *mt = 0.0;
            }
        }
        if let Ok(mut mts) = self.live_media_times.lock() {
            mts.remove(job_id);
        }
        if let Ok(mut ap) = self.active_partial_path.lock() {
            ap.remove(job_id);
        }
        if let Ok(mut sp) = self.active_source_path.lock() {
            sp.remove(job_id);
        }
        if let Ok(mut pb) = self.active_packet_buffer.lock() {
            pb.remove(job_id);
        }
    }

    pub fn clear_active_encode_source(&self) {
        self.stop_live_preview();
        if let Ok(mut mt) = self.live_media_time.lock() {
            *mt = 0.0;
        }
        if let Ok(mut mts) = self.live_media_times.lock() {
            mts.clear();
        }
        if let Ok(mut ap) = self.active_partial_path.lock() {
            ap.clear();
        }
        if let Ok(mut sp) = self.active_source_path.lock() {
            sp.clear();
        }
        if let Ok(mut pb) = self.active_packet_buffer.lock() {
            pb.clear();
        }
    }

    pub fn active_encode_preview_sources(
        &self,
        job_id: &str,
    ) -> (Option<(PathBuf, ContainerFormat)>, Option<PathBuf>, f64) {
        let partial = self
            .active_partial_path
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).cloned());
        let source = self
            .active_source_path
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).cloned());
        let enc_time = self
            .live_media_times
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).copied())
            .unwrap_or(0.0);
        (partial, source, enc_time)
    }

    pub fn touch_live_read(&self) {
        if let Ok(mut lr) = self.live_last_read.lock() {
            *lr = Instant::now();
        }
    }

    /// Encode a 15-second sample (clamped to available duration) using exact selected recipe settings.
    /// Runs inside the scheduler's single-encoder lock when called from the scheduler!
    pub fn run_sample_encode(
        &self,
        ffmpeg_path: &Path,
        job: &JobRecord,
        requested_start_secs: Option<f64>,
    ) -> SamplePreviewState {
        let total_dur = job
            .probe
            .as_ref()
            .and_then(|p| p.format.duration_secs)
            .filter(|d| *d > 0.0);

        let (start_secs, sample_dur) = match total_dur {
            Some(d) => {
                let dur = d.min(15.0);
                let default_start = if d > 15.0 {
                    (d * 0.25).min((d - 15.0).max(0.0))
                } else {
                    0.0
                };
                let st = requested_start_secs
                    .unwrap_or(default_start)
                    .clamp(0.0, (d - dur).max(0.0));
                (st, dur)
            }
            None => (requested_start_secs.unwrap_or(0.0).max(0.0), 15.0),
        };

        let sample_folder = self.preview_dir.join(&job.id);
        let _ = std::fs::create_dir_all(&sample_folder);
        let ext = job.recipe.container.ext();
        let orig_clip = sample_folder.join("original_sample.mp4");
        let enc_clip = sample_folder.join(format!("encoded_sample.{ext}"));
        let _ = std::fs::remove_file(&orig_clip);
        let _ = std::fs::remove_file(&enc_clip);

        let eff_compat = job
            .recipe
            .compat_overrides
            .merge_with(&job.compat_overrides);
        let video_map_spec = if let Some(idx) = eff_compat.selected_video_stream {
            format!("0:{idx}")
        } else if let Some(vs) = job.probe.as_ref().and_then(|p| {
            p.streams
                .iter()
                .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
        }) {
            format!("0:{}", vs.index)
        } else {
            "0:v:0".to_string()
        };

        // Extract browser-playable original reference segment (or timestamp-matched frames fallback)
        let mut ref_cmd = Command::new(ffmpeg_path);
        ref_cmd
            .args([
                "-hide_banner",
                "-y",
                "-protocol_whitelist",
                "file,pipe",
                "-ss",
                &format!("{start_secs:.3}"),
                "-i",
                &job.source_path,
                "-t",
                &format!("{sample_dur:.3}"),
                "-map",
                &video_map_spec,
                "-map",
                "0:a?",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "16",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
            ])
            .arg(&orig_clip);
        crate::analysis::apply_no_window(&mut ref_cmd);
        let _ = run_command_with_timeout(&mut ref_cmd, Duration::from_secs(45));

        // Build actual sample encode command mirroring the real recipe
        let mut args = vec![
            "-hide_banner".to_string(),
            "-y".to_string(),
            "-protocol_whitelist".to_string(),
            "file,pipe".to_string(),
            "-ss".to_string(),
            format!("{start_secs:.3}"),
        ];
        let preserve_rot = !job.recipe.video_transform.is_active()
            && job
                .plan
                .as_ref()
                .map(|p| p.preserve_rotation)
                .unwrap_or(false);
        if preserve_rot && job.recipe.family == PresetFamily::Archive {
            args.push("-noautorotate".to_string());
        }
        args.extend([
            "-i".to_string(),
            job.source_path.clone(),
            "-t".to_string(),
            format!("{sample_dur:.3}"),
            "-map".to_string(),
            video_map_spec,
            "-map".to_string(),
            "0:a?".to_string(),
            "-c".to_string(),
            "copy".to_string(),
        ]);

        if job.recipe.family == PresetFamily::Archive {
            args.push("-c:v:0".to_string());
            args.push(job.recipe.codec.encoder_name().to_string());
            args.push("-preset:v:0".to_string());
            args.push(job.recipe.effort.clone());
            args.push("-crf:v:0".to_string());
            args.push(job.recipe.crf.to_string());
            if job.recipe.codec == VideoCodec::Hevc {
                if let Some(ref tune) = job.recipe.tune {
                    let t = tune.trim();
                    if !t.is_empty() {
                        args.push("-tune:v:0".to_string());
                        args.push(t.to_string());
                    }
                }
                let mut x265_params: Vec<String> = Vec::new();
                if let Some(aq) = job.recipe.aq_mode {
                    x265_params.push(format!("aq-mode={aq}"));
                }
                if let Some(nr) = job.recipe.hevc_denoise.filter(|&n| n > 0) {
                    let nr = nr.min(2000);
                    x265_params.push(format!("nr-inter={nr}"));
                    x265_params.push(format!("nr-intra={nr}"));
                }
                if !x265_params.is_empty() {
                    args.push("-x265-params".to_string());
                    args.push(x265_params.join(":"));
                }
                if job.recipe.container == ContainerFormat::Mp4 {
                    args.push("-tag:v:0".to_string());
                    args.push("hvc1".to_string());
                }
            } else if job.recipe.codec == VideoCodec::Av1 {
                if let Some(fg) = job.recipe.film_grain.filter(|&n| n > 0) {
                    let fg = fg.min(50);
                    let denoise = if job.recipe.film_grain_denoise
                        && !job.recipe.denoise_filter.is_active()
                    {
                        1
                    } else {
                        0
                    };
                    args.push("-svtav1-params".to_string());
                    args.push(format!("film-grain={fg}:film-grain-denoise={denoise}"));
                }
            }
            let selected_video_stream = job.probe.as_ref().and_then(|p| {
                if let Some(idx) = eff_compat.selected_video_stream {
                    p.streams.iter().find(|s| s.index == idx)
                } else {
                    p.streams
                        .iter()
                        .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
                }
            });
            let is_hdr = selected_video_stream.is_some_and(crate::planner::stream_is_hdr);
            let apply_deinterlace = (eff_compat.allow_deinterlace || eff_compat.force_override_gates)
                && selected_video_stream.is_some_and(crate::planner::stream_is_interlaced);
            let apply_hdr_to_sdr = eff_compat.tonemap_hdr_to_sdr && is_hdr;

            let effective_pix = if job.recipe.ten_bit {
                Some("yuv420p10le".to_string())
            } else {
                job.plan.as_ref().and_then(|p| p.target_pix_fmt.clone())
            };
            let target_dims = job.recipe.max_height.filter(|&v| v > 0).and_then(|mh| {
                let s = selected_video_stream?;
                let (mut w, mut h) = (s.width?, s.height?);
                if !preserve_rot
                    && matches!(s.rotation.map(|r| r.rem_euclid(360)), Some(90 | 270))
                {
                    std::mem::swap(&mut w, &mut h);
                }
                crate::models::compute_downsample_dimensions(w, h, mh)
            });
            if let Some(vf_chain) = crate::planner::build_video_filter_chain(
                &job.recipe,
                apply_deinterlace,
                target_dims,
                apply_hdr_to_sdr,
            ) {
                args.push("-filter:v:0".to_string());
                args.push(vf_chain);
            }
            if let Some(ref pf) = effective_pix {
                args.push("-pix_fmt:v:0".to_string());
                args.push(pf.clone());
            }
            args.push("-fps_mode:v:0".to_string());
            args.push("passthrough".to_string());
            if apply_hdr_to_sdr {
                args.extend([
                    "-color_primaries:v:0".to_string(),
                    "bt709".to_string(),
                    "-color_trc:v:0".to_string(),
                    "bt709".to_string(),
                    "-colorspace:v:0".to_string(),
                    "bt709".to_string(),
                    "-color_range:v:0".to_string(),
                    "tv".to_string(),
                ]);
            }
        }

        let extra_flags = job.recipe.parsed_custom_flags();
        if !extra_flags.is_empty() {
            args.extend(extra_flags);
        }

        if job.recipe.container == ContainerFormat::Mp4 {
            // Ensure compatible audio if original audio isn't MP4 friendly for sample preview
            if let Some(ref plan) = job.plan {
                for t in &plan.tracks {
                    if t.codec_type == "audio" && matches!(t.action, TrackAction::TranscodeAudioAac)
                    {
                        args.extend(["-c:a".to_string(), "aac".to_string()]);
                        break;
                    }
                }
            }
            args.extend(["-movflags".to_string(), "+faststart".to_string()]);
        }

        args.extend([
            "-f".to_string(),
            job.recipe.container.muxer().to_string(),
            enc_clip.to_string_lossy().to_string(),
        ]);

        let t0 = Instant::now();
        let mut cmd = Command::new(ffmpeg_path);
        cmd.args(&args);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let res = run_command_with_timeout(&mut cmd, Duration::from_secs(90));
        let elapsed_secs = t0.elapsed().as_secs_f64();

        let state = match res {
            Ok(out) if out.status.success() => {
                let measured_bytes = std::fs::metadata(&enc_clip).map(|m| m.len()).ok();
                let (projected_bytes, projected_secs) = match (total_dur, measured_bytes) {
                    (Some(td), Some(mb)) if td >= 20.0 && sample_dur >= 5.0 => {
                        let scale = td / sample_dur;
                        (
                            Some(((mb as f64) * scale) as u64),
                            Some(elapsed_secs * scale),
                        )
                    }
                    _ => (None, None),
                };
                SamplePreviewState {
                    job_id: job.id.clone(),
                    start_secs,
                    duration_secs: sample_dur,
                    status: "ready".to_string(),
                    progress_pct: 100.0,
                    measured_bytes,
                    elapsed_secs: Some(elapsed_secs),
                    projected_bytes,
                    projected_secs,
                    stale: false,
                    original_sample_path: if orig_clip.exists() {
                        Some(orig_clip.to_string_lossy().to_string())
                    } else {
                        None
                    },
                    encoded_sample_path: if enc_clip.exists() {
                        Some(enc_clip.to_string_lossy().to_string())
                    } else {
                        None
                    },
                    recipe_snapshot: job.recipe.clone(),
                    error: None,
                    waiting_reason: None,
                }
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .rev()
                    .take(3)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join(" | ");
                SamplePreviewState {
                    job_id: job.id.clone(),
                    start_secs,
                    duration_secs: sample_dur,
                    status: "failed".to_string(),
                    progress_pct: 0.0,
                    measured_bytes: None,
                    elapsed_secs: Some(elapsed_secs),
                    projected_bytes: None,
                    projected_secs: None,
                    stale: false,
                    original_sample_path: None,
                    encoded_sample_path: None,
                    recipe_snapshot: job.recipe.clone(),
                    error: Some(err),
                    waiting_reason: None,
                }
            }
            Err(e) => SamplePreviewState {
                job_id: job.id.clone(),
                start_secs,
                duration_secs: sample_dur,
                status: "failed".to_string(),
                progress_pct: 0.0,
                measured_bytes: None,
                elapsed_secs: Some(elapsed_secs),
                projected_bytes: None,
                projected_secs: None,
                stale: false,
                original_sample_path: None,
                encoded_sample_path: None,
                recipe_snapshot: job.recipe.clone(),
                error: Some(e.to_string()),
                waiting_reason: None,
            },
        };

        if let Ok(mut st) = self.sample_state.lock() {
            *st = Some(state.clone());
        }
        state
    }

    /// Timestamp-matched JPEG frame pair for embedded comparison fallback & 100% inspection.
    pub fn decode_comparison_frame(
        &self,
        ffmpeg_path: &Path,
        media_path: &Path,
        timestamp_secs: f64,
        full_resolution: bool,
    ) -> Result<Vec<u8>, String> {
        let mut args = vec![
            "-hide_banner".to_string(),
            "-v".to_string(),
            "error".to_string(),
            "-protocol_whitelist".to_string(),
            "file,pipe".to_string(),
            "-copyts".to_string(),
            "-ss".to_string(),
            format!("{timestamp_secs:.3}"),
            "-i".to_string(),
            media_path.to_string_lossy().to_string(),
            "-frames:v".to_string(),
            "1".to_string(),
        ];
        if !full_resolution {
            args.extend([
                "-vf".to_string(),
                "scale='min(960,iw)':-2,format=yuvj420p".to_string(),
            ]);
        } else {
            args.extend(["-vf".to_string(), "format=yuvj420p".to_string()]);
        }
        args.extend([
            "-f".to_string(),
            "image2pipe".to_string(),
            "-vcodec".to_string(),
            "mjpeg".to_string(),
            "-q:v".to_string(),
            "3".to_string(),
            "pipe:1".to_string(),
        ]);

        let mut cmd = Command::new(ffmpeg_path);
        cmd.args(&args);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let out = run_command_with_timeout(&mut cmd, Duration::from_secs(15))?;
        if !out.status.success() || out.stdout.is_empty() {
            return Err(format!(
                "Failed to decode frame: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(out.stdout)
    }

    pub fn current_live_session_id(&self) -> u64 {
        self.live_session_id.load(Ordering::SeqCst)
    }

    fn stop_live_preview_locked(&self) {
        self.live_session_id.fetch_add(1, Ordering::SeqCst);
        self.live_request_seq.store(0, Ordering::SeqCst);
        if let Ok(mut sf) = self.live_stop_flag.lock() {
            if let Some(flag) = sf.take() {
                flag.store(true, Ordering::Relaxed);
            }
        }
        if let Ok(mut st) = self.live_seek_target.lock() {
            *st = None;
        }
        if let Ok(mut lj) = self.latest_live_jpeg.lock() {
            *lj = None;
        }
        if let Ok(mut loj) = self.latest_live_orig_jpeg.lock() {
            *loj = None;
        }
        if let Ok(mut li) = self.live_info.lock() {
            *li = None;
        }
    }

    pub fn start_live_preview(
        &self,
        ffmpeg_path: PathBuf,
        job_id: String,
        current_media_time: f64,
    ) {
        let (session_id, stop) = {
            let _guard = self
                .live_state_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.stop_live_preview_locked();
            let session_id = self.live_session_id.fetch_add(1, Ordering::SeqCst) + 1;
            self.live_request_seq.store(0, Ordering::SeqCst);

            let stop = Arc::new(AtomicBool::new(false));
            if let Ok(mut sf) = self.live_stop_flag.lock() {
                *sf = Some(stop.clone());
            }

            let partial_opt = self
                .active_partial_path
                .lock()
                .ok()
                .and_then(|g| g.get(&job_id).cloned());

            let pkt_buf_opt = self
                .active_packet_buffer
                .lock()
                .ok()
                .and_then(|g| g.get(&job_id).cloned());

            let mode = match (&partial_opt, &pkt_buf_opt) {
                (_, Some(_)) => "packet_branch".to_string(),
                (Some((_, ContainerFormat::Mkv)), _) => "direct_mkv".to_string(),
                _ => "direct_read".to_string(),
            };

            if let Ok(mut st) = self.live_seek_target.lock() {
                *st = None;
            }
            self.touch_live_read();
            if let Ok(mut li) = self.live_info.lock() {
                *li = Some(LivePreviewInfo {
                    job_id: job_id.clone(),
                    active: true,
                    mode: mode.clone(),
                    media_time_secs: current_media_time,
                    encoded_secs: current_media_time,
                    seek_target_secs: None,
                    waiting_first_frame: true,
                    frame_seq: 0,
                    worker_pid: None,
                    limitation: None,
                });
            }
            (session_id, stop)
        };

        let pm = self.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed)
                && pm.live_session_id.load(Ordering::SeqCst) == session_id
            {
                let tick_start = Instant::now();
                let timed_out_idle = pm
                    .live_last_read
                    .lock()
                    .map(|lr| lr.elapsed() > Duration::from_secs(4))
                    .unwrap_or(false);
                if timed_out_idle {
                    pm.stop_live_preview_if_session(session_id);
                    break;
                }
                let pinned_seek = {
                    let _guard = pm.live_state_lock.lock().unwrap_or_else(|e| e.into_inner());
                    if pm.live_session_id.load(Ordering::SeqCst) != session_id {
                        break;
                    }
                    let current_enc_ts = pm
                        .live_media_times
                        .lock()
                        .ok()
                        .and_then(|g| g.get(&job_id).copied())
                        .unwrap_or(0.0);
                    let pinned = pm.live_seek_target.lock().ok().and_then(|g| *g);
                    if let Ok(mut li) = pm.live_info.lock() {
                        if let Some(ref mut info) = *li {
                            info.encoded_secs = info.encoded_secs.max(current_enc_ts);
                            info.seek_target_secs = pinned;
                        }
                    }
                    pinned
                };
                if pinned_seek.is_none() {
                    match pm.capture_live_frame_once_for_session(
                        &ffmpeg_path,
                        &job_id,
                        None,
                        session_id,
                        None,
                    ) {
                        Ok(true) => {}
                        _ => break,
                    }
                }

                // Cap wall-clock refresh rate (~2 Hz)
                let elapsed = tick_start.elapsed();
                if elapsed < Duration::from_millis(500) {
                    std::thread::sleep(Duration::from_millis(500) - elapsed);
                }
            }
        });
    }

    fn capture_live_frame_once_for_session(
        &self,
        ffmpeg_path: &Path,
        job_id: &str,
        target_seek: Option<f64>,
        expected_session_id: u64,
        expected_request_id: Option<u64>,
    ) -> Result<bool, String> {
        let current_enc_ts = self
            .live_media_times
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).copied())
            .unwrap_or(0.0);
        let seq = self
            .live_info
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|i| i.frame_seq))
            .unwrap_or(0);
        let orig_src_opt = self
            .active_source_path
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).cloned());
        let pkt_buf = self
            .active_packet_buffer
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).cloned());

        let decoded: Option<(Vec<u8>, f64, Option<u32>)> = if let Some(buf) = pkt_buf {
            let stream_bytes = if target_seek.is_some() {
                buf.snapshot_stream_bytes()
            } else {
                buf.snapshot_tail_stream_bytes()
            };
            if stream_bytes.len() > 1024 {
                decode_frame_from_stream_bytes(ffmpeg_path, &stream_bytes, target_seek)
                    .ok()
                    .map(|(jpeg, decoded_ts, wpid)| {
                        let ts = if decoded_ts > 0.0 {
                            decoded_ts
                        } else {
                            target_seek.unwrap_or(current_enc_ts)
                        };
                        (jpeg, ts, wpid)
                    })
            } else {
                None
            }
        } else if let Some((partial, container)) = self
            .active_partial_path
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).cloned())
        {
            if container == ContainerFormat::Mkv && partial.exists() {
                let seek_ts = target_seek
                    .map(|t| t.clamp(0.0, current_enc_ts.max(0.0)))
                    .unwrap_or_else(|| (current_enc_ts - 1.0).max(0.0));
                decode_latest_frame_direct_mkv(ffmpeg_path, &partial, seek_ts)
                    .or_else(|_| {
                        if target_seek.is_none() && seq == 0 && seek_ts > 0.5 {
                            decode_latest_frame_direct_mkv(ffmpeg_path, &partial, 0.0)
                        } else {
                            Err("Waiting for first decodable frame".to_string())
                        }
                    })
                    .ok()
                    .map(|(jpeg, decoded_ts, wpid)| (jpeg, decoded_ts.max(0.0), wpid))
            } else {
                if container == ContainerFormat::Mp4 {
                    if let Ok(mut li) = self.live_info.lock() {
                        if let Some(ref mut info) = *li {
                            info.limitation = Some(
                                "Standard MP4 live preview requires packet-copy branch (available on macOS/Unix); finalized MP4 becomes readable at completion.".to_string(),
                            );
                        }
                    }
                }
                None
            }
        } else {
            return Ok(false);
        };

        if let Some((jpeg, matched_ts, wpid)) = decoded {
            let (orig_jpeg, orig_err) = match orig_src_opt
                .as_ref()
                .map(|sp| decode_live_reference_frame(ffmpeg_path, sp, matched_ts))
            {
                Some(Ok(bytes)) => (Some(bytes), None),
                Some(Err(err)) => (None, Some(err)),
                None => (None, None),
            };
            let _guard = self
                .live_state_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if self.live_session_id.load(Ordering::SeqCst) != expected_session_id {
                return Ok(false);
            }
            if let Some(req_id) = expected_request_id {
                if self.live_request_seq.load(Ordering::SeqCst) > req_id {
                    return Ok(true);
                }
            } else if target_seek.is_none()
                && self.live_seek_target.lock().ok().and_then(|g| *g).is_some()
            {
                return Ok(true);
            }
            let cur_seq = self
                .live_info
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|i| i.frame_seq))
                .unwrap_or(seq);
            let next_seq = cur_seq + 1;
            if let Ok(mut lj) = self.latest_live_jpeg.lock() {
                *lj = Some((next_seq, matched_ts, jpeg));
            }
            if let Ok(mut loj) = self.latest_live_orig_jpeg.lock() {
                *loj = orig_jpeg.as_ref().map(|b| (next_seq, matched_ts, b.clone()));
            }
            if let Ok(mut li) = self.live_info.lock() {
                if let Some(ref mut info) = *li {
                    info.waiting_first_frame = false;
                    info.frame_seq = next_seq;
                    info.media_time_secs = if target_seek.is_some() {
                        matched_ts
                    } else {
                        matched_ts.max(info.media_time_secs)
                    };
                    info.encoded_secs = info.encoded_secs.max(current_enc_ts).max(matched_ts);
                    info.seek_target_secs = self.live_seek_target.lock().ok().and_then(|g| *g);
                    info.worker_pid = wpid;
                    if let Some(ref err) = orig_err {
                        info.limitation = Some(format!(
                            "Source reference frame unavailable at {matched_ts:.1}s: {err}"
                        ));
                    } else if orig_jpeg.is_some()
                        && info
                            .limitation
                            .as_deref()
                            .is_some_and(|l| l.starts_with("Source reference frame unavailable"))
                    {
                        info.limitation = None;
                    }
                }
            }
        }
        Ok(true)
    }

    #[cfg(test)]
    fn commit_live_frame_for_session_test(
        &self,
        expected_session_id: u64,
        expected_request_id: Option<u64>,
        matched_ts: f64,
        jpeg: Vec<u8>,
    ) -> bool {
        let _guard = self
            .live_state_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.live_session_id.load(Ordering::SeqCst) != expected_session_id {
            return false;
        }
        if let Some(req_id) = expected_request_id {
            if self.live_request_seq.load(Ordering::SeqCst) > req_id {
                return false;
            }
        }
        let next_seq = self
            .live_info
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|i| i.frame_seq + 1))
            .unwrap_or(1);
        if let Ok(mut lj) = self.latest_live_jpeg.lock() {
            *lj = Some((next_seq, matched_ts, jpeg));
        }
        if let Ok(mut li) = self.live_info.lock() {
            if let Some(ref mut info) = *li {
                info.waiting_first_frame = false;
                info.frame_seq = next_seq;
                info.media_time_secs = matched_ts;
                info.seek_target_secs = self.live_seek_target.lock().ok().and_then(|g| *g);
            }
        }
        true
    }

    pub fn seek_live_preview(
        &self,
        ffmpeg_path: PathBuf,
        job_id: String,
        target_secs: Option<f64>,
        include_delta: bool,
        delta_gain: f64,
    ) -> Result<LiveComparisonBundle, String> {
        self.seek_live_preview_for_session(
            ffmpeg_path,
            job_id,
            None,
            None,
            target_secs,
            include_delta,
            delta_gain,
        )
    }

    /// Session- and request-ordered live preview seek / Resume Live (`target_secs = None`).
    /// Rejects stale requests whose `session_id` no longer owns the active session or whose
    /// `request_id` is older than a request already committed for this session.
    #[allow(clippy::too_many_arguments)]
    pub fn seek_live_preview_for_session(
        &self,
        ffmpeg_path: PathBuf,
        job_id: String,
        session_id: Option<u64>,
        request_id: Option<u64>,
        target_secs: Option<f64>,
        include_delta: bool,
        delta_gain: f64,
    ) -> Result<LiveComparisonBundle, String> {
        let clamped = target_secs.map(|t| t.max(0.0));
        self.touch_live_read();
        let (active_session_id, effective_request_id) = {
            let _guard = self
                .live_state_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let cur_session = self.live_session_id.load(Ordering::SeqCst);
            if let Some(expected_sid) = session_id {
                if expected_sid == 0 || cur_session != expected_sid {
                    return Ok(self.get_live_comparison_bundle(include_delta, delta_gain));
                }
            }
            let effective_req = match request_id {
                Some(req_id) => {
                    let cur_req = self.live_request_seq.load(Ordering::SeqCst);
                    if req_id < cur_req {
                        return Ok(self.get_live_comparison_bundle(include_delta, delta_gain));
                    }
                    self.live_request_seq.store(req_id, Ordering::SeqCst);
                    req_id
                }
                None => self.live_request_seq.fetch_add(1, Ordering::SeqCst) + 1,
            };
            if let Ok(mut st) = self.live_seek_target.lock() {
                *st = clamped;
            }
            if let Ok(mut li) = self.live_info.lock() {
                if let Some(ref mut info) = *li {
                    info.seek_target_secs = clamped;
                }
            }
            (cur_session, effective_req)
        };
        let _ = self.capture_live_frame_once_for_session(
            &ffmpeg_path,
            &job_id,
            clamped,
            active_session_id,
            Some(effective_request_id),
        );
        Ok(self.get_live_comparison_bundle(include_delta, delta_gain))
    }

    /// Stop the active live preview only if `session_id` still owns the current session.
    /// The session check and state clear run atomically under `live_state_lock`.
    pub fn stop_live_preview_if_session(&self, session_id: u64) -> bool {
        if session_id == 0 {
            return false;
        }
        let _guard = self
            .live_state_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.live_session_id.load(Ordering::SeqCst) != session_id {
            return false;
        }
        self.stop_live_preview_locked();
        true
    }

    pub fn stop_live_preview(&self) {
        let _guard = self
            .live_state_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.stop_live_preview_locked();
    }

    pub fn live_frame_bytes(&self) -> LiveFrameBytes {
        self.touch_live_read();
        let info = self.live_info.lock().ok().and_then(|g| g.clone());
        let enc_opt = self.latest_live_jpeg.lock().ok().and_then(|g| g.clone());
        let orig_opt = self
            .latest_live_orig_jpeg
            .lock()
            .ok()
            .and_then(|g| g.clone());

        let (matched_ts_secs, encoded) = match enc_opt {
            Some((_, ts, bytes)) if !bytes.is_empty() => (Some(ts), Some(bytes)),
            _ => (info.as_ref().map(|i| i.media_time_secs), None),
        };
        let original = orig_opt.and_then(|(_, _, bytes)| (!bytes.is_empty()).then_some(bytes));
        LiveFrameBytes { info, matched_ts_secs, original, encoded }
    }

    pub fn get_live_comparison_bundle(
        &self,
        include_delta: bool,
        delta_gain: f64,
    ) -> LiveComparisonBundle {
        let LiveFrameBytes { info, matched_ts_secs, original, encoded } = self.live_frame_bytes();
        let orig_data_url = original.as_deref().map(jpeg_data_url);
        let enc_data_url = encoded.as_deref().map(jpeg_data_url);
        let (delta_data_url, mae_pct, psnr_db) =
            match (include_delta, original, encoded) {
                (true, Some(ob), Some(eb)) => {
                    match compute_frame_delta_jpeg(&ob, &eb, delta_gain) {
                        Ok((dj, mae, psnr)) => (Some(jpeg_data_url(&dj)), Some(mae), Some(psnr)),
                        Err(_) => (None, None, None),
                    }
                }
                _ => (None, None, None),
            };

        LiveComparisonBundle {
            info,
            matched_ts_secs,
            enc_data_url,
            orig_data_url,
            delta_data_url,
            mae_pct,
            psnr_db,
        }
    }

    pub fn update_live_media_time_for_job(&self, job_id: &str, media_time: f64) {
        if let Ok(mut mts) = self.live_media_times.lock() {
            let entry = mts.entry(job_id.to_string()).or_insert(0.0);
            if media_time > *entry {
                *entry = media_time;
            }
        }
        let is_pinned = self.live_seek_target.lock().ok().and_then(|g| *g).is_some();
        if let Ok(mut li) = self.live_info.lock() {
            if let Some(ref mut info) = *li {
                if info.job_id == job_id {
                    if let Ok(mut mt) = self.live_media_time.lock() {
                        if media_time > *mt {
                            *mt = media_time;
                        }
                    }
                    if media_time > info.encoded_secs {
                        info.encoded_secs = media_time;
                    }
                    if !is_pinned && media_time > info.media_time_secs {
                        info.media_time_secs = media_time;
                    }
                }
            }
        }
    }

    pub fn update_live_media_time(&self, media_time: f64) {
        if let Ok(mut mt) = self.live_media_time.lock() {
            if media_time > *mt {
                *mt = media_time;
            }
        }
        let is_pinned = self.live_seek_target.lock().ok().and_then(|g| *g).is_some();
        if let Ok(mut li) = self.live_info.lock() {
            if let Some(ref mut info) = *li {
                if media_time > info.encoded_secs {
                    info.encoded_secs = media_time;
                }
                if !is_pinned && media_time > info.media_time_secs {
                    info.media_time_secs = media_time;
                }
            }
        }
    }
}

fn extract_valid_jpeg_tail(raw: &[u8]) -> Option<Vec<u8>> {
    let start = raw.windows(2).rposition(|w| w == [0xff, 0xd8])?;
    let slice = &raw[start..];
    if slice.len() > 100 {
        Some(slice.to_vec())
    } else {
        None
    }
}

fn parse_showinfo_pts(stderr: &[u8]) -> Option<f64> {
    let text = String::from_utf8_lossy(stderr);
    let mut last_pts: Option<f64> = None;
    for line in text.lines() {
        if let Some(idx) = line.find("pts_time:") {
            let rest = &line[idx + "pts_time:".len()..];
            let num_str = rest.split_whitespace().next().unwrap_or("");
            if let Ok(v) = num_str.parse::<f64>() {
                if v.is_finite() && v >= 0.0 {
                    last_pts = Some(v);
                }
            }
        }
    }
    last_pts
}

fn decode_live_reference_frame(
    ffmpeg_path: &Path,
    source_path: &Path,
    timestamp_secs: f64,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args([
        "-hide_banner",
        "-v",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-copyts",
        "-ss",
        &format!("{timestamp_secs:.3}"),
        "-i",
    ])
    .arg(source_path)
    .args([
        "-vf",
        "scale=640:-2,format=yuvj420p",
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-vcodec",
        "mjpeg",
        "-q:v",
        "4",
        "pipe:1",
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Failed decoding reference frame".to_string());
    }
    extract_valid_jpeg_tail(&out.stdout).ok_or_else(|| "Empty reference frame".to_string())
}

fn decode_latest_frame_direct_mkv(
    ffmpeg_path: &Path,
    partial_mkv: &Path,
    seek_secs: f64,
) -> Result<(Vec<u8>, f64, Option<u32>), String> {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "info",
        "-protocol_whitelist",
        "file,pipe",
        "-copyts",
        "-ss",
        &format!("{seek_secs:.2}"),
        "-i",
    ])
    .arg(partial_mkv)
    .args([
        "-vf",
        "scale=640:-2,format=yuvj420p,showinfo",
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-vcodec",
        "mjpeg",
        "-q:v",
        "4",
        "pipe:1",
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let child = cmd.spawn().map_err(|e| e.to_string())?;
    let pid = child.id();
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let jpeg = extract_valid_jpeg_tail(&out.stdout)
        .filter(|_| out.status.success())
        .ok_or_else(|| "Waiting for first decodable frame".to_string())?;
    let pts = parse_showinfo_pts(&out.stderr).unwrap_or(seek_secs);
    Ok((jpeg, pts, Some(pid)))
}

fn decode_frame_from_stream_bytes(
    ffmpeg_path: &Path,
    stream_bytes: &[u8],
    seek_ts: Option<f64>,
) -> Result<(Vec<u8>, f64, Option<u32>), String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "info".to_string(),
    ];
    if seek_ts.is_some() {
        args.push("-copyts".to_string());
    }
    args.extend([
        "-f".to_string(),
        "matroska".to_string(),
        "-i".to_string(),
        "pipe:0".to_string(),
    ]);
    if let Some(ts) = seek_ts {
        args.extend(["-ss".to_string(), format!("{ts:.3}")]);
    }
    args.extend([
        "-vf".to_string(),
        "scale=640:-2,format=yuvj420p,showinfo".to_string(),
    ]);
    if seek_ts.is_some() {
        args.extend(["-frames:v".to_string(), "1".to_string()]);
    } else {
        args.extend(["-update".to_string(), "1".to_string()]);
    }
    args.extend([
        "-f".to_string(),
        "image2pipe".to_string(),
        "-vcodec".to_string(),
        "mjpeg".to_string(),
        "-q:v".to_string(),
        "4".to_string(),
        "pipe:1".to_string(),
    ]);

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let pid = child.id();
    if let Some(mut stdin) = child.stdin.take() {
        let bytes = stream_bytes.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();
    if let Some(mut so) = child.stdout.take() {
        let _ = so.read_to_end(&mut stdout_buf);
    }
    if let Some(mut se) = child.stderr.take() {
        let _ = se.read_to_end(&mut stderr_buf);
    }
    let _ = child.wait();

    if let Some(jpeg) = extract_valid_jpeg_tail(&stdout_buf) {
        let pts = parse_showinfo_pts(&stderr_buf).unwrap_or(0.0);
        return Ok((jpeg, pts, Some(pid)));
    }
    Err("Waiting for decodable keyframe in preview branch".to_string())
}

pub fn jpeg_data_url(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out =
        String::with_capacity("data:image/jpeg;base64,".len() + bytes.len().div_ceil(3) * 4);
    out.push_str("data:image/jpeg;base64,");
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TBL[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TBL[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn compute_frame_delta_jpeg(
    orig_jpeg: &[u8],
    enc_jpeg: &[u8],
    gain: f64,
) -> Result<(Vec<u8>, f64, f64), String> {
    use image::{imageops::FilterType, Rgb, RgbImage};
    let enc_img = image::load_from_memory(enc_jpeg)
        .map_err(|e| format!("Decode encoded frame: {e}"))?
        .to_rgb8();
    let mut orig_img = image::load_from_memory(orig_jpeg)
        .map_err(|e| format!("Decode reference frame: {e}"))?
        .to_rgb8();
    let (w, h) = enc_img.dimensions();
    if orig_img.dimensions() != (w, h) {
        orig_img = image::imageops::resize(&orig_img, w, h, FilterType::Triangle);
    }

    let gain_clamped = gain.clamp(1.0, 32.0);
    let mut delta_img = RgbImage::new(w, h);
    let mut abs_sum: u64 = 0;
    let mut sq_sum: u64 = 0;
    let total_channels = (w as u64) * (h as u64) * 3;

    for (x, y, ep) in enc_img.enumerate_pixels() {
        let op = orig_img.get_pixel(x, y);
        let dr = (op[0] as i32 - ep[0] as i32).unsigned_abs();
        let dg = (op[1] as i32 - ep[1] as i32).unsigned_abs();
        let db = (op[2] as i32 - ep[2] as i32).unsigned_abs();
        abs_sum += (dr + dg + db) as u64;
        sq_sum += (dr * dr + dg * dg + db * db) as u64;

        let sr = ((dr as f64) * gain_clamped).min(255.0) as u8;
        let sg = ((dg as f64) * gain_clamped).min(255.0) as u8;
        let sb = ((db as f64) * gain_clamped).min(255.0) as u8;
        delta_img.put_pixel(x, y, Rgb([sr, sg, sb]));
    }

    let mut out_buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out_buf, 88);
    enc.encode_image(&delta_img)
        .map_err(|e| format!("Encode delta JPEG: {e}"))?;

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

    Ok((out_buf, mae_pct, psnr_db))
}

// ============================================================================
// Consolidated Smart Video Poster & Thumbnail Selection (Tauri + GPUI + Catalog)
// ============================================================================

pub const POSTER_CACHE_VERSION: &str = "poster_480w_v2";
pub const POSTER_PREEMPTED_ERR: &str = "__POSTER_PREEMPTED__";

#[derive(Debug, Clone, Copy)]
pub struct FrameQualityScore {
    pub mean_luma: f64,
    pub std_luma: f64,
    pub edge_energy: f64,
    pub is_usable: bool,
    pub composite: f64,
}

#[derive(Debug, Clone)]
pub struct CachedPosterInfo {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub cache_key: String,
    pub size_bytes: u64,
    pub cached: bool,
}

pub fn is_image_source_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif" | "tif" | "tiff" | "heic" | "heif")
    )
}

/// Scores a candidate thumbnail frame on brightness, contrast (std-dev), and edge energy
/// using a compact 64x36 grayscale downscale (<0.2 ms per frame).
pub fn score_thumbnail_image(img: &image::DynamicImage) -> FrameQualityScore {
    use image::imageops::FilterType;
    const W: u32 = 64;
    const H: u32 = 36;
    let gray = img.resize_exact(W, H, FilterType::Triangle).to_luma8();
    let raw = gray.as_raw();
    let n = raw.len().max(1) as f64;

    let mean_luma: f64 = raw.iter().map(|&b| b as f64).sum::<f64>() / n;
    let var_luma: f64 = raw
        .iter()
        .map(|&b| {
            let d = b as f64 - mean_luma;
            d * d
        })
        .sum::<f64>()
        / n;
    let std_luma = var_luma.sqrt();

    let mut edge_sum = 0.0f64;
    let mut edge_cnt = 0usize;
    let w = W as usize;
    let h = H as usize;
    for y in 0..(h - 1) {
        let row = y * w;
        let next_row = (y + 1) * w;
        for x in 0..(w - 1) {
            let p = raw[row + x] as f64;
            let dx = (raw[row + x + 1] as f64 - p).abs();
            let dy = (raw[next_row + x] as f64 - p).abs();
            edge_sum += dx + dy;
            edge_cnt += 1;
        }
    }
    let edge_energy = if edge_cnt > 0 {
        edge_sum / (edge_cnt as f64)
    } else {
        0.0
    };

    let is_usable = (26.0..=238.0).contains(&mean_luma) && std_luma >= 16.0;
    let exposure_weight = if (40.0..=215.0).contains(&mean_luma) {
        1.0
    } else if mean_luma < 40.0 {
        (mean_luma / 40.0).clamp(0.05, 1.0)
    } else {
        ((255.0 - mean_luma) / 40.0).clamp(0.05, 1.0)
    };
    let raw_score = (std_luma * 1.4 + edge_energy * 2.2) * exposure_weight;
    let composite = if is_usable {
        1000.0 + raw_score
    } else {
        raw_score
    };

    FrameQualityScore {
        mean_luma,
        std_luma,
        edge_energy,
        is_usable,
        composite,
    }
}

pub fn score_image_file(path: &Path) -> Option<FrameQualityScore> {
    let img = image::open(path).ok()?;
    Some(score_thumbnail_image(&img))
}

/// Returns up to 5 seek timestamps (seconds) spread across the video to avoid black intros,
/// fade-ins, and end credits.
pub fn poster_candidate_timestamps(duration_secs: Option<f64>) -> Vec<f64> {
    match duration_secs {
        Some(d) if d.is_finite() && d > 2.0 => {
            let max_ts = (d - 0.15).max(0.0);
            let mut out = Vec::with_capacity(5);
            for frac in [0.15, 0.30, 0.50, 0.70, 0.08] {
                let ts = (d * frac).clamp(0.0, max_ts);
                if !out.iter().any(|&prev: &f64| (prev - ts).abs() < 0.25) {
                    out.push(ts);
                }
            }
            if out.is_empty() {
                out.push(0.0);
            }
            out
        }
        Some(d) if d.is_finite() && d > 0.2 => {
            let max_ts = (d - 0.05).max(0.0);
            vec![
                (d * 0.50).clamp(0.0, max_ts),
                (d * 0.25).clamp(0.0, max_ts),
                (d * 0.75).clamp(0.0, max_ts),
                0.0,
            ]
        }
        _ => vec![3.0, 8.0, 15.0, 1.0, 0.0],
    }
}

pub fn poster_namespace(encrypted: bool) -> &'static str {
    if encrypted {
        "posters_enc"
    } else {
        "posters"
    }
}

fn app_data_dir_from_preview_dir(preview_dir: &Path) -> &Path {
    preview_dir.parent().unwrap_or(preview_dir)
}

pub fn poster_cache_target_from_meta_for_mode(
    preview_dir: &Path,
    source_path: &Path,
    file_size: u64,
    mtime_secs: u64,
    encrypted: bool,
) -> (PathBuf, PathBuf, String, String) {
    let src_str = source_path.to_string_lossy();
    let len_str = file_size.to_string();
    let mtime_str = mtime_secs.to_string();
    let hash = crate::cache::cache_key_hex(&[&src_str, &len_str, &mtime_str, POSTER_CACHE_VERSION]);
    let cache_dir = preview_dir.join("posters");
    let ext = if encrypted {
        crate::cache_crypto::ENCRYPTED_EXT
    } else {
        "jpg"
    };
    let fname = format!("poster_{hash}.{ext}");
    let final_path = cache_dir.join(&fname);
    let rel_path = format!("posters/{fname}");
    (cache_dir, final_path, rel_path, hash)
}

pub fn poster_cache_target_from_meta(
    preview_dir: &Path,
    source_path: &Path,
    file_size: u64,
    mtime_secs: u64,
) -> (PathBuf, PathBuf, String, String) {
    poster_cache_target_from_meta_for_mode(preview_dir, source_path, file_size, mtime_secs, false)
}

pub fn poster_cache_target_for_mode(
    preview_dir: &Path,
    source_path: &Path,
    encrypted: bool,
) -> Result<(PathBuf, PathBuf, String, String), String> {
    let meta =
        std::fs::metadata(source_path).map_err(|e| format!("Cannot read source metadata: {e}"))?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let head_sig = std::fs::File::open(source_path)
        .ok()
        .and_then(|mut f| {
            let mut buf = [0u8; 4096];
            f.read(&mut buf).ok().map(|n| {
                blake3::hash(&buf[..n]).to_hex()[..16].to_string()
            })
        })
        .unwrap_or_default();
    let src_str = source_path.to_string_lossy();
    let len_str = meta.len().to_string();
    let mtime_str = mtime_nanos.to_string();
    let hash = crate::cache::cache_key_hex(&[
        &src_str,
        &len_str,
        &mtime_str,
        &head_sig,
        POSTER_CACHE_VERSION,
    ]);
    let cache_dir = preview_dir.join("posters");
    let ext = if encrypted {
        crate::cache_crypto::ENCRYPTED_EXT
    } else {
        "jpg"
    };
    let fname = format!("poster_{hash}.{ext}");
    let final_path = cache_dir.join(&fname);
    let rel_path = format!("posters/{fname}");
    Ok((cache_dir, final_path, rel_path, hash))
}

pub fn poster_cache_target(
    preview_dir: &Path,
    source_path: &Path,
) -> Result<(PathBuf, PathBuf, String, String), String> {
    poster_cache_target_for_mode(preview_dir, source_path, false)
}

pub fn try_get_cached_poster_for_path(
    preview_dir: &Path,
    source_path: &Path,
) -> Option<CachedPosterInfo> {
    if !source_path.is_file() || is_image_source_path(source_path) {
        return None;
    }
    let app_data_dir = app_data_dir_from_preview_dir(preview_dir);
    for encrypted in [true, false] {
        let (_, final_path, rel_path, cache_key) =
            poster_cache_target_for_mode(preview_dir, source_path, encrypted).ok()?;
        let Ok(existing) = std::fs::metadata(&final_path) else {
            continue;
        };
        if existing.is_file() && existing.len() >= 256 {
            if crate::cache_crypto::load_cached_image(app_data_dir, &final_path).is_ok() {
                return Some(CachedPosterInfo {
                    abs_path: final_path,
                    rel_path,
                    cache_key,
                    size_bytes: existing.len(),
                    cached: true,
                });
            }
            let _ = std::fs::remove_file(&final_path);
        }
    }
    None
}

fn maybe_migrate_poster_on_read(
    db: &crate::db::Database,
    preview_dir: &Path,
    info: CachedPosterInfo,
    encrypt: bool,
) -> CachedPosterInfo {
    if !encrypt || crate::cache_crypto::is_encrypted_path(&info.abs_path) {
        return info;
    }
    let Ok(raw) = std::fs::read(&info.abs_path) else {
        return info;
    };
    if crate::cache_crypto::is_encrypted_bytes(&raw) {
        return info;
    }
    let enc_path = info
        .abs_path
        .with_extension(crate::cache_crypto::ENCRYPTED_EXT);
    let Ok(size_bytes) =
        crate::cache_crypto::write_cache_file_atomic(&db.app_data_dir, &enc_path, &raw, true)
    else {
        return info;
    };
    let _ = std::fs::remove_file(&info.abs_path);
    let rel_path = enc_path
        .strip_prefix(preview_dir)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| {
            let fname = enc_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            format!("posters/{fname}")
        });
    CachedPosterInfo {
        abs_path: enc_path,
        rel_path,
        cache_key: info.cache_key,
        size_bytes,
        cached: true,
    }
}

/// Resolve a cached poster from local disk even when the original media drive is dismounted.
/// Supports both plaintext `.jpg` and encrypted `.msenc` posters, and opportunistically
/// encrypts plaintext posters on read when `encrypt_image_caches` is enabled.
pub fn try_get_cached_poster_offline(
    db: &crate::db::Database,
    preview_dir: &Path,
    job_id: Option<&str>,
    source_path: &Path,
    input_bytes: Option<u64>,
    mtime_secs: Option<u64>,
) -> Option<CachedPosterInfo> {
    let src_str = source_path.to_string_lossy();
    if src_str.is_empty() || src_str.starts_with("mock://") || is_image_source_path(source_path) {
        return None;
    }
    let encrypt = crate::cache::get_cache_preferences(db).encrypt_image_caches;

    // 1. Live metadata hit (when drive is mounted): guarantees freshness and backfills SQLite owners.
    if source_path.is_file() {
        if let Some(info) = try_get_cached_poster_for_path(preview_dir, source_path) {
            let info = maybe_migrate_poster_on_read(db, preview_dir, info, encrypt);
            let ns = poster_namespace(crate::cache_crypto::is_encrypted_path(&info.abs_path));
            crate::cache::register_cache_entry(
                db,
                &info.cache_key,
                ns,
                &info.abs_path,
                Some("source"),
                Some(&src_str),
                info.size_bytes,
            );
            if let Some(jid) = job_id {
                crate::cache::register_cache_entry(
                    db,
                    &info.cache_key,
                    ns,
                    &info.abs_path,
                    Some("job"),
                    Some(jid),
                    info.size_bytes,
                );
            }
            return Some(info);
        }
    }

    // 2. Direct SQLite owner -> cache_key -> local cached file lookup (works when drive is unmounted).
    let namespaces = if encrypt {
        ["posters_enc", "posters"]
    } else {
        ["posters", "posters_enc"]
    };
    let mut db_hit = None;
    for ns in namespaces {
        db_hit = crate::cache::lookup_cached_entry_for_owner(db, ns, "source", &src_str).or_else(
            || {
                job_id.and_then(|jid| {
                    crate::cache::lookup_cached_entry_for_owner(db, ns, "job", jid)
                })
            },
        );
        if db_hit.is_some() {
            break;
        }
    }
    if let Some((cache_key, abs_path, size_bytes)) = db_hit {
        let rel_path = abs_path
            .strip_prefix(preview_dir)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| {
                let fname = abs_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                format!("posters/{fname}")
            });
        let info = CachedPosterInfo {
            abs_path,
            rel_path,
            cache_key,
            size_bytes,
            cached: true,
        };
        let info = maybe_migrate_poster_on_read(db, preview_dir, info, encrypt);
        if encrypt && crate::cache_crypto::is_encrypted_path(&info.abs_path) {
            crate::cache::register_cache_entry(
                db,
                &info.cache_key,
                "posters_enc",
                &info.abs_path,
                Some("source"),
                Some(&src_str),
                info.size_bytes,
            );
            if let Some(jid) = job_id {
                crate::cache::register_cache_entry(
                    db,
                    &info.cache_key,
                    "posters_enc",
                    &info.abs_path,
                    Some("job"),
                    Some(jid),
                    info.size_bytes,
                );
            }
        }
        return Some(info);
    }

    // 3. Fallback for pre-indexed posters: reconstruct content-addressed path from stored job metadata.
    if let (Some(bytes), Some(mt)) = (input_bytes, mtime_secs) {
        for enc_mode in [true, false] {
            let (_, final_path, rel_path, cache_key) = poster_cache_target_from_meta_for_mode(
                preview_dir,
                source_path,
                bytes,
                mt,
                enc_mode,
            );
            if let Ok(existing) = std::fs::metadata(&final_path) {
                if existing.is_file() && existing.len() >= 256 {
                    let info = CachedPosterInfo {
                        abs_path: final_path,
                        rel_path,
                        cache_key,
                        size_bytes: existing.len(),
                        cached: true,
                    };
                    let info = maybe_migrate_poster_on_read(db, preview_dir, info, encrypt);
                    let ns =
                        poster_namespace(crate::cache_crypto::is_encrypted_path(&info.abs_path));
                    crate::cache::register_cache_entry(
                        db,
                        &info.cache_key,
                        ns,
                        &info.abs_path,
                        Some("source"),
                        Some(&src_str),
                        info.size_bytes,
                    );
                    if let Some(jid) = job_id {
                        crate::cache::register_cache_entry(
                            db,
                            &info.cache_key,
                            ns,
                            &info.abs_path,
                            Some("job"),
                            Some(jid),
                            info.size_bytes,
                        );
                    }
                    return Some(info);
                }
            }
        }
    }

    None
}

pub fn prune_poster_cache(cache_dir: &Path, keep_file: &Path, max_total_bytes: u64) {
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        if name.ends_with(".tmp.jpg") || name.contains(".tmp.") {
            if now
                .duration_since(modified)
                .map(|d| d.as_secs() > 300)
                .unwrap_or(false)
            {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        if !name.ends_with(".jpg") && !name.ends_with(".msenc") {
            continue;
        }
        let len = meta.len();
        total = total.saturating_add(len);
        files.push((path, len, modified));
    }

    if total <= max_total_bytes {
        return;
    }
    files.sort_by_key(|(_, _, m)| *m);
    for (path, len, _) in files {
        if total <= max_total_bytes {
            break;
        }
        if path == keep_file {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

const POSTER_EXTRACT_TIMEOUT: Duration = Duration::from_secs(12);
const POSTER_STDERR_CAP_BYTES: usize = 8192;
const POSTER_TIMEOUT_ERR: &str = "FFmpeg poster extraction timed out.";

fn run_command_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("Failed spawning command: {e}"))?;
    let stdout_handle = child.stdout.take().map(|mut so| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = so.read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut se| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = se.read_to_end(&mut buf);
            buf
        })
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = stdout_handle.and_then(|h| h.join().ok()).unwrap_or_default();
                let stderr = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();
                return Ok(std::process::Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stdout_handle {
                        let _ = h.join();
                    }
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err(format!(
                        "Preview FFmpeg subprocess timed out after {}s.",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Failed waiting on preview subprocess: {e}"));
            }
        }
    }
}

fn wait_child_with_cancel_and_timeout(
    mut child: std::process::Child,
    timeout: Duration,
    should_cancel: &dyn Fn() -> bool,
) -> Result<(std::process::ExitStatus, String), String> {
    // Drain stderr concurrently so noisy/corrupt files emitting >64 KiB of decoder
    // errors cannot fill the OS pipe buffer and deadlock FFmpeg in write(2).
    let stderr_handle = child.stderr.take().map(|mut se| {
        std::thread::spawn(move || {
            let mut tail = Vec::with_capacity(POSTER_STDERR_CAP_BYTES);
            let mut chunk = [0u8; 4096];
            loop {
                match se.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if n >= POSTER_STDERR_CAP_BYTES {
                            tail.clear();
                            tail.extend_from_slice(&chunk[n - POSTER_STDERR_CAP_BYTES..n]);
                        } else {
                            let overflow = (tail.len() + n).saturating_sub(POSTER_STDERR_CAP_BYTES);
                            if overflow > 0 {
                                tail.drain(..overflow);
                            }
                            tail.extend_from_slice(&chunk[..n]);
                        }
                    }
                }
            }
            String::from_utf8_lossy(&tail).into_owned()
        })
    });

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if should_cancel() {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err(POSTER_PREEMPTED_ERR.to_string());
                }
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err(POSTER_TIMEOUT_ERR.to_string());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(format!("Failed waiting for FFmpeg poster: {e}"));
            }
        }
    };

    let stderr_buf = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    Ok((status, stderr_buf))
}

fn extract_poster_jpeg_ffmpeg(
    ffmpeg_path: &Path,
    source_path: &Path,
    out_path: &Path,
    seek_secs: f64,
    should_cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if should_cancel() {
        return Err(POSTER_PREEMPTED_ERR.to_string());
    }
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-v".into(),
        "error".into(),
        "-y".into(),
    ];
    if seek_secs > 0.05 {
        args.push("-ss".into());
        args.push(format!("{seek_secs:.2}"));
    }
    args.extend([
        "-i".into(),
        source_path.to_string_lossy().to_string(),
        "-an".into(),
        "-sn".into(),
        "-dn".into(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        "scale='min(480,iw)':-2,format=yuvj420p".into(),
        "-q:v".into(),
        "5".into(),
        out_path.to_string_lossy().to_string(),
    ]);

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed launching FFmpeg for poster: {e}"))?;

    let (status, stderr_buf) =
        wait_child_with_cancel_and_timeout(child, POSTER_EXTRACT_TIMEOUT, should_cancel)?;

    if !status.success() {
        let tail = stderr_buf
            .lines()
            .rev()
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(if tail.is_empty() {
            "FFmpeg poster extraction failed.".to_string()
        } else {
            tail
        });
    }
    let len = std::fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);
    if len < 256 {
        return Err("Extracted poster image was empty.".to_string());
    }
    Ok(())
}

/// Extract a single poster JPEG frame directly to memory (`image2pipe` / `mjpeg`) so
/// encrypted cache mode never writes plaintext poster bytes to disk.
fn extract_poster_jpeg_bytes_ffmpeg(
    ffmpeg_path: &Path,
    source_path: &Path,
    seek_secs: f64,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Vec<u8>, String> {
    if should_cancel() {
        return Err(POSTER_PREEMPTED_ERR.to_string());
    }
    let mut args: Vec<String> = vec!["-hide_banner".into(), "-v".into(), "error".into()];
    if seek_secs > 0.05 {
        args.push("-ss".into());
        args.push(format!("{seek_secs:.2}"));
    }
    args.extend([
        "-i".into(),
        source_path.to_string_lossy().to_string(),
        "-an".into(),
        "-sn".into(),
        "-dn".into(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        "scale='min(480,iw)':-2,format=yuvj420p".into(),
        "-f".into(),
        "image2pipe".into(),
        "-vcodec".into(),
        "mjpeg".into(),
        "-q:v".into(),
        "5".into(),
        "pipe:1".into(),
    ]);

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed launching FFmpeg for poster: {e}"))?;

    let stdout_handle = child.stdout.take().map(|mut so| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = so.read_to_end(&mut buf);
            buf
        })
    });

    let (status, stderr_buf) =
        wait_child_with_cancel_and_timeout(child, POSTER_EXTRACT_TIMEOUT, should_cancel)?;
    let stdout_buf = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !status.success() {
        let tail = stderr_buf
            .lines()
            .rev()
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(if tail.is_empty() {
            "FFmpeg poster extraction failed.".to_string()
        } else {
            tail
        });
    }
    if stdout_buf.len() < 256 {
        return Err("Extracted poster image was empty.".to_string());
    }
    Ok(stdout_buf)
}

/// Consolidated multi-point poster extractor shared by Tauri UI, GPUI, and Catalog.
/// Seeks up to 5 keyframe timestamps, scores brightness/contrast/edge sharpness,
/// rejects black/flat frames, and caches the winning `<=480px` JPEG under `preview_dir/posters`
/// (plaintext `.jpg` or encrypted `.msenc` when `encrypt` is true, with zero plaintext disk writes).
pub fn ensure_smart_poster_cached_with_crypto(
    ffmpeg_path: &Path,
    preview_dir: &Path,
    source_path: &Path,
    duration_secs: Option<f64>,
    prune_cache: bool,
    encrypt: bool,
    should_cancel: &dyn Fn() -> bool,
) -> Result<CachedPosterInfo, String> {
    if !source_path.is_file() {
        return Err("Source media file does not exist on disk.".to_string());
    }
    if is_image_source_path(source_path) {
        return Err("Source file is already an image.".to_string());
    }

    let (cache_dir, final_path, rel_path, hash) =
        poster_cache_target_for_mode(preview_dir, source_path, encrypt)?;
    std::fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("Cannot create poster cache dir: {e}"))?;

    if let Ok(existing) = std::fs::metadata(&final_path) {
        if existing.is_file() && existing.len() >= 256 {
            return Ok(CachedPosterInfo {
                abs_path: final_path,
                rel_path,
                cache_key: hash,
                size_bytes: existing.len(),
                cached: true,
            });
        }
    }

    if should_cancel() {
        return Err(POSTER_PREEMPTED_ERR.to_string());
    }

    let candidates = poster_candidate_timestamps(duration_secs);

    if encrypt {
        let app_data_dir = app_data_dir_from_preview_dir(preview_dir);
        let mut best: Option<(Vec<u8>, FrameQualityScore)> = None;
        let mut last_err: Option<String> = None;

        for ts in candidates.iter().copied() {
            if should_cancel() {
                return Err(POSTER_PREEMPTED_ERR.to_string());
            }
            match extract_poster_jpeg_bytes_ffmpeg(ffmpeg_path, source_path, ts, should_cancel) {
                Ok(bytes) => {
                    let score = image::load_from_memory(&bytes)
                        .ok()
                        .map(|img| score_thumbnail_image(&img))
                        .unwrap_or(FrameQualityScore {
                            mean_luma: 0.0,
                            std_luma: 0.0,
                            edge_energy: 0.0,
                            is_usable: false,
                            composite: 0.0,
                        });
                    let is_better = best
                        .as_ref()
                        .map(|(_, prev)| score.composite > prev.composite)
                        .unwrap_or(true);
                    if is_better {
                        best = Some((bytes, score));
                    }
                    if score.is_usable
                        && (38.0..=220.0).contains(&score.mean_luma)
                        && score.std_luma >= 28.0
                        && score.edge_energy >= 9.0
                    {
                        break;
                    }
                }
                Err(err) if err == POSTER_PREEMPTED_ERR => return Err(err),
                Err(err) => {
                    let timed_out = err == POSTER_TIMEOUT_ERR;
                    last_err = Some(err);
                    if timed_out {
                        break;
                    }
                }
            }
        }

        if best.is_none() {
            match extract_poster_jpeg_bytes_ffmpeg(ffmpeg_path, source_path, 0.0, should_cancel) {
                Ok(bytes) => {
                    let score = image::load_from_memory(&bytes)
                        .ok()
                        .map(|img| score_thumbnail_image(&img))
                        .unwrap_or(FrameQualityScore {
                            mean_luma: 0.0,
                            std_luma: 0.0,
                            edge_energy: 0.0,
                            is_usable: false,
                            composite: 0.0,
                        });
                    best = Some((bytes, score));
                }
                Err(err) => return Err(last_err.unwrap_or(err)),
            }
        }

        let (best_bytes, _) = best.ok_or_else(|| {
            last_err.unwrap_or_else(|| "Failed to extract a video poster frame.".to_string())
        })?;
        if image::load_from_memory(&best_bytes).is_err() {
            return Err("Extracted poster image failed validation.".to_string());
        }
        let size_bytes = crate::cache_crypto::write_cache_file_atomic(
            app_data_dir,
            &final_path,
            &best_bytes,
            true,
        )?;
        if prune_cache {
            prune_poster_cache(&cache_dir, &final_path, 150 * 1024 * 1024);
        }
        return Ok(CachedPosterInfo {
            abs_path: final_path,
            rel_path,
            cache_key: hash,
            size_bytes,
            cached: false,
        });
    }

    let run_id = uuid::Uuid::new_v4();
    let mut best: Option<(PathBuf, FrameQualityScore)> = None;
    let mut last_err: Option<String> = None;

    for (idx, ts) in candidates.iter().copied().enumerate() {
        if should_cancel() {
            if let Some((ref bp, _)) = best {
                let _ = std::fs::remove_file(bp);
            }
            return Err(POSTER_PREEMPTED_ERR.to_string());
        }
        let cand_path = cache_dir.join(format!("poster_{hash}_{run_id}_c{idx}.tmp.jpg"));
        match extract_poster_jpeg_ffmpeg(ffmpeg_path, source_path, &cand_path, ts, should_cancel) {
            Ok(()) => {
                let score = score_image_file(&cand_path).unwrap_or(FrameQualityScore {
                    mean_luma: 0.0,
                    std_luma: 0.0,
                    edge_energy: 0.0,
                    is_usable: false,
                    composite: 0.0,
                });
                let is_better = best
                    .as_ref()
                    .map(|(_, prev)| score.composite > prev.composite)
                    .unwrap_or(true);
                if is_better {
                    if let Some((old_p, _)) = best.replace((cand_path, score)) {
                        let _ = std::fs::remove_file(old_p);
                    }
                } else {
                    let _ = std::fs::remove_file(&cand_path);
                }
                // Fast-path exit when the first frame is clearly bright, high-contrast, and sharp.
                if score.is_usable
                    && (38.0..=220.0).contains(&score.mean_luma)
                    && score.std_luma >= 28.0
                    && score.edge_energy >= 9.0
                {
                    break;
                }
            }
            Err(err) if err == POSTER_PREEMPTED_ERR => {
                let _ = std::fs::remove_file(&cand_path);
                if let Some((ref bp, _)) = best {
                    let _ = std::fs::remove_file(bp);
                }
                return Err(err);
            }
            Err(err) => {
                let _ = std::fs::remove_file(&cand_path);
                let timed_out = err == POSTER_TIMEOUT_ERR;
                last_err = Some(err);
                if timed_out {
                    break;
                }
            }
        }
    }

    // Final fallback at 0.0s if all seeked timestamps failed (e.g., broken index / ultra-short clip)
    if best.is_none() {
        let fallback_path = cache_dir.join(format!("poster_{hash}_{run_id}_fb.tmp.jpg"));
        match extract_poster_jpeg_ffmpeg(
            ffmpeg_path,
            source_path,
            &fallback_path,
            0.0,
            should_cancel,
        ) {
            Ok(()) => {
                let score = score_image_file(&fallback_path).unwrap_or(FrameQualityScore {
                    mean_luma: 0.0,
                    std_luma: 0.0,
                    edge_energy: 0.0,
                    is_usable: false,
                    composite: 0.0,
                });
                best = Some((fallback_path, score));
            }
            Err(err) => {
                let _ = std::fs::remove_file(&fallback_path);
                return Err(last_err.unwrap_or(err));
            }
        }
    }

    let (best_path, _) = best.ok_or_else(|| {
        last_err.unwrap_or_else(|| "Failed to extract a video poster frame.".to_string())
    })?;
    let size_bytes = publish_poster_from_temp_file(&best_path, &final_path, prune_cache)?;

    Ok(CachedPosterInfo {
        abs_path: final_path,
        rel_path,
        cache_key: hash,
        size_bytes,
        cached: false,
    })
}

pub fn ensure_smart_poster_cached(
    ffmpeg_path: &Path,
    preview_dir: &Path,
    source_path: &Path,
    duration_secs: Option<f64>,
    prune_cache: bool,
    should_cancel: &dyn Fn() -> bool,
) -> Result<CachedPosterInfo, String> {
    ensure_smart_poster_cached_with_crypto(
        ffmpeg_path,
        preview_dir,
        source_path,
        duration_secs,
        prune_cache,
        false,
        should_cancel,
    )
}

/// Validate a completed poster temp file (size >= 256 bytes and decodable image), atomically
/// rename it into `final_path`, and optionally prune the poster cache directory.
/// Shared publication path for both `preview::ensure_smart_poster_cached` and `analysis::extract_sampled_frames`.
pub fn publish_poster_from_temp_file(
    temp_path: &Path,
    final_path: &Path,
    prune_cache: bool,
) -> Result<u64, String> {
    let size_bytes = std::fs::metadata(temp_path).map(|m| m.len()).unwrap_or(0);
    if size_bytes < 256 {
        let _ = std::fs::remove_file(temp_path);
        return Err(format!("Poster temp file too small ({size_bytes} bytes)"));
    }
    if let Err(e) = image::open(temp_path) {
        let _ = std::fs::remove_file(temp_path);
        return Err(format!("Poster temp file failed image validation: {e}"));
    }
    if let Some(parent) = final_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let final_size = match std::fs::rename(temp_path, final_path) {
        Ok(()) => size_bytes,
        Err(e) => {
            // On Windows, renaming onto an existing file returns AlreadyExists/PermissionDenied;
            // if a concurrent writer already published a valid poster at the same content-addressed key,
            // keep the published file and remove our temp file.
            let existing_size = std::fs::metadata(final_path).map(|m| m.len()).unwrap_or(0);
            let _ = std::fs::remove_file(temp_path);
            if existing_size >= 256 && image::open(final_path).is_ok() {
                existing_size
            } else {
                return Err(format!("Failed finalizing poster image: {e}"));
            }
        }
    };
    if prune_cache {
        if let Some(cache_dir) = final_path.parent() {
            prune_poster_cache(cache_dir, final_path, 150 * 1024 * 1024);
        }
    }
    Ok(final_size)
}

/// Encode a `DynamicImage` and atomically publish it to the canonical poster cache path
/// (plaintext `.jpg` or encrypted `.msenc` when `encrypt` is true).
pub fn publish_poster_image_with_crypto(
    preview_dir: &Path,
    source_path: &Path,
    img: &image::DynamicImage,
    prune_cache: bool,
    encrypt: bool,
) -> Result<CachedPosterInfo, String> {
    let (cache_dir, final_path, rel_path, hash) =
        poster_cache_target_for_mode(preview_dir, source_path, encrypt)?;
    if final_path.is_file() {
        if let Ok(meta) = std::fs::metadata(&final_path) {
            if meta.len() >= 256 {
                return Ok(CachedPosterInfo {
                    abs_path: final_path,
                    rel_path,
                    cache_key: hash,
                    size_bytes: meta.len(),
                    cached: true,
                });
            }
        }
    }
    std::fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("Failed creating poster cache dir: {e}"))?;
    let poster_img = img.thumbnail(480, 480);
    if encrypt {
        let mut jpeg_buf = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_buf, 85);
        enc.encode_image(&poster_img.to_rgb8())
            .map_err(|e| format!("Failed encoding poster JPEG: {e}"))?;
        let app_data_dir = app_data_dir_from_preview_dir(preview_dir);
        let size_bytes = crate::cache_crypto::write_cache_file_atomic(
            app_data_dir,
            &final_path,
            &jpeg_buf,
            true,
        )?;
        if prune_cache {
            prune_poster_cache(&cache_dir, &final_path, 150 * 1024 * 1024);
        }
        return Ok(CachedPosterInfo {
            abs_path: final_path,
            rel_path,
            cache_key: hash,
            size_bytes,
            cached: false,
        });
    }
    let run_id = uuid::Uuid::new_v4().simple().to_string();
    let temp_path = cache_dir.join(format!("poster_{hash}_{run_id}.tmp.jpg"));
    if let Err(e) = poster_img.save(&temp_path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!("Failed writing poster temp file: {e}"));
    }
    let size_bytes = publish_poster_from_temp_file(&temp_path, &final_path, prune_cache)?;
    Ok(CachedPosterInfo {
        abs_path: final_path,
        rel_path,
        cache_key: hash,
        size_bytes,
        cached: false,
    })
}

/// Encode a `DynamicImage` into a unique temp file inside the poster cache directory, validate it,
/// and atomically publish it to the canonical poster cache path for `source_path`.
pub fn publish_poster_image(
    preview_dir: &Path,
    source_path: &Path,
    img: &image::DynamicImage,
    prune_cache: bool,
) -> Result<CachedPosterInfo, String> {
    publish_poster_image_with_crypto(preview_dir, source_path, img, prune_cache, false)
}

#[cfg(test)]
mod poster_tests {
    use super::*;
    use image::{DynamicImage, Rgb, RgbImage};

    #[test]
    fn scorer_rejects_black_and_flat_frames_and_prefers_detailed_frame() {
        let black = DynamicImage::ImageRgb8(RgbImage::from_pixel(64, 36, Rgb([2, 2, 2])));
        let flat_gray = DynamicImage::ImageRgb8(RgbImage::from_pixel(64, 36, Rgb([128, 128, 128])));
        let mut detailed_buf = RgbImage::new(64, 36);
        for (x, y, px) in detailed_buf.enumerate_pixels_mut() {
            let v = if (x / 4 + y / 4) % 2 == 0 { 210 } else { 45 };
            *px = Rgb([v, v, v]);
        }
        let detailed = DynamicImage::ImageRgb8(detailed_buf);

        let s_black = score_thumbnail_image(&black);
        let s_flat = score_thumbnail_image(&flat_gray);
        let s_detail = score_thumbnail_image(&detailed);

        assert!(!s_black.is_usable);
        assert!(!s_flat.is_usable);
        assert!(s_detail.is_usable);
        assert!(s_detail.composite > s_flat.composite);
        assert!(s_detail.composite > s_black.composite);
    }

    #[test]
    fn candidate_timestamps_avoid_zero_for_normal_and_unknown_durations() {
        let normal = poster_candidate_timestamps(Some(100.0));
        assert_eq!(normal.len(), 5);
        assert!((normal[0] - 15.0).abs() < 0.01);
        assert!(normal.iter().all(|&t| (5.0..=75.0).contains(&t)));

        let unknown = poster_candidate_timestamps(None);
        assert_eq!(unknown, vec![3.0, 8.0, 15.0, 1.0, 0.0]);
    }

    #[test]
    fn publish_poster_image_writes_atomically_and_produces_decodable_jpeg() {
        let dir = tempfile::tempdir().expect("tempdir");
        let src = dir.path().join("clip.mp4");
        std::fs::write(&src, b"dummy video content").expect("write source");

        let mut buf = RgbImage::new(128, 72);
        for (x, y, px) in buf.enumerate_pixels_mut() {
            *px = Rgb([(x * 2) as u8, (y * 3) as u8, ((x + y) % 255) as u8]);
        }
        let img = DynamicImage::ImageRgb8(buf);

        let info = publish_poster_image(dir.path(), &src, &img, false).expect("publish poster");
        assert!(!info.cached);
        assert!(info.abs_path.is_file());
        assert!(info.size_bytes >= 256);
        assert!(image::open(&info.abs_path).is_ok());

        // Ensure no stray temp files remain in the posters directory.
        let posters_dir = info.abs_path.parent().expect("posters dir");
        let tmp_count = std::fs::read_dir(posters_dir)
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .count();
        assert_eq!(tmp_count, 0);

        // Second call returns cached: true without rewriting.
        let cached = publish_poster_image(dir.path(), &src, &img, false).expect("cached poster");
        assert!(cached.cached);
        assert_eq!(cached.abs_path, info.abs_path);
    }

    #[test]
    fn publish_poster_from_temp_file_rejects_corrupt_or_tiny_file_without_publishing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let final_path = dir.path().join("posters").join("poster_test.jpg");

        // Too small (< 256 bytes)
        let tiny_tmp = dir.path().join("tiny.tmp.jpg");
        std::fs::write(&tiny_tmp, b"short").expect("write tiny");
        assert!(publish_poster_from_temp_file(&tiny_tmp, &final_path, false).is_err());
        assert!(!tiny_tmp.exists());
        assert!(!final_path.exists());

        // >= 256 bytes but corrupt / undecodable JPEG
        let corrupt_tmp = dir.path().join("corrupt.tmp.jpg");
        std::fs::write(&corrupt_tmp, vec![0xABu8; 512]).expect("write corrupt");
        assert!(publish_poster_from_temp_file(&corrupt_tmp, &final_path, false).is_err());
        assert!(!corrupt_tmp.exists());
        assert!(!final_path.exists());
    }

    #[test]
    fn live_preview_session_ownership_prevents_stale_stop_from_killing_active_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pm = PreviewManager::new(dir.path());
        pm.start_live_preview(PathBuf::from("ffmpeg"), "job-1".to_string(), 1.0);
        let first_session = pm.current_live_session_id();
        assert!(first_session > 0);

        // Start a second session (simulating reopen or replacement).
        pm.start_live_preview(PathBuf::from("ffmpeg"), "job-1".to_string(), 2.0);
        let second_session = pm.current_live_session_id();
        assert!(second_session > first_session);

        // Stale caller trying to stop first_session must NOT stop second_session.
        assert!(!pm.stop_live_preview_if_session(first_session));
        assert!(pm.live_info.lock().unwrap().is_some());

        // Active owner stopping second_session succeeds.
        assert!(pm.stop_live_preview_if_session(second_session));
        assert!(pm.live_info.lock().unwrap().is_none());
    }

    #[test]
    fn live_preview_out_of_order_seek_after_resume_does_not_overwrite_seek_target() {
        use std::sync::Barrier;
        let dir = tempfile::tempdir().expect("tempdir");
        let pm = PreviewManager::new(dir.path());
        pm.start_live_preview(PathBuf::from("ffmpeg"), "job-a".to_string(), 10.0);
        let sid = pm.current_live_session_id();

        // Barrier forces older seek (req_id=1, target=Some(4.0)) to reach core AFTER Resume (req_id=2, target=None).
        let barrier = Arc::new(Barrier::new(2));
        let pm_old = pm.clone();
        let b_old = barrier.clone();
        let old_seek_thread = std::thread::spawn(move || {
            b_old.wait();
            pm_old
                .seek_live_preview_for_session(
                    PathBuf::from("ffmpeg"),
                    "job-a".to_string(),
                    Some(sid),
                    Some(1),
                    Some(4.0),
                    false,
                    4.0,
                )
                .expect("old seek call");
        });

        // Newer Resume Live (req_id=2, target=None) executes first.
        pm.seek_live_preview_for_session(
            PathBuf::from("ffmpeg"),
            "job-a".to_string(),
            Some(sid),
            Some(2),
            None,
            false,
            4.0,
        )
        .expect("resume call");
        // Release the delayed older seek.
        barrier.wait();
        old_seek_thread.join().expect("join old seek");

        // Seek target must remain cleared (None), job remains job-a, and frame_seq advances.
        assert_eq!(*pm.live_seek_target.lock().unwrap(), None);
        assert!(pm.commit_live_frame_for_session_test(sid, Some(2), 11.5, vec![1, 2, 3]));
        assert!(!pm.commit_live_frame_for_session_test(sid, Some(1), 4.0, vec![9, 9, 9]));
        let info = pm
            .live_info
            .lock()
            .unwrap()
            .clone()
            .expect("live_info active");
        assert_eq!(info.job_id, "job-a");
        assert_eq!(info.seek_target_secs, None);
        assert_eq!(info.frame_seq, 1);
        assert!(pm.commit_live_frame_for_session_test(sid, None, 12.0, vec![4, 5, 6]));
        let info2 = pm
            .live_info
            .lock()
            .unwrap()
            .clone()
            .expect("live_info active 2");
        assert_eq!(info2.frame_seq, 2);
        pm.stop_live_preview_if_session(sid);
    }

    #[test]
    fn live_preview_stale_stop_interleaved_with_new_job_preserves_new_session() {
        use std::sync::Barrier;
        let dir = tempfile::tempdir().expect("tempdir");
        let pm = PreviewManager::new(dir.path());
        pm.start_live_preview(PathBuf::from("ffmpeg"), "job-old".to_string(), 1.0);
        let old_sid = pm.current_live_session_id();

        let barrier = Arc::new(Barrier::new(2));
        let pm_stop = pm.clone();
        let b_stop = barrier.clone();
        let stale_stop_thread = std::thread::spawn(move || {
            b_stop.wait();
            pm_stop.stop_live_preview_if_session(old_sid)
        });

        // Start new job session, then release stale stop concurrently.
        pm.start_live_preview(PathBuf::from("ffmpeg"), "job-new".to_string(), 5.0);
        let new_sid = pm.current_live_session_id();
        assert!(new_sid > old_sid);
        barrier.wait();
        let stopped = stale_stop_thread.join().expect("join stale stop");
        assert!(
            !stopped,
            "stale stop must return false after new job started"
        );

        // New job must remain active and advance its frame sequence.
        assert!(pm.commit_live_frame_for_session_test(new_sid, None, 5.5, vec![7, 8, 9]));
        let info = pm
            .live_info
            .lock()
            .unwrap()
            .clone()
            .expect("new job active");
        assert_eq!(info.job_id, "job-new");
        assert_eq!(info.frame_seq, 1);
        assert_eq!(info.seek_target_secs, None);
        assert!(pm.stop_live_preview_if_session(new_sid));
    }

    #[test]
    fn try_get_cached_poster_evicts_corrupt_cached_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let src = dir.path().join("sample.mp4");
        std::fs::write(&src, b"dummy-video-data").expect("write src");
        let (posters_dir, final_path, _, _) =
            poster_cache_target(dir.path(), &src).expect("target");
        std::fs::create_dir_all(&posters_dir).expect("mkdir");
        std::fs::write(&final_path, vec![0xDEu8; 512]).expect("write corrupt cache");
        assert!(final_path.exists());

        let hit = try_get_cached_poster_for_path(dir.path(), &src);
        assert!(
            hit.is_none(),
            "corrupt cached poster must not be returned as a cache hit"
        );
        assert!(
            !final_path.exists(),
            "corrupt cached poster must be evicted on decode failure"
        );
    }

    #[cfg(unix)]
    #[test]
    fn wait_child_drains_large_stderr_without_deadlocking() {
        let child = Command::new("sh")
            .args([
                "-c",
                "i=0; while [ $i -lt 2500 ]; do echo '[h264] Invalid NAL unit size (0 > 53874) missing picture in access unit' >&2; i=$((i+1)); done; echo 'FINAL_ERR_LINE' >&2; exit 1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn sh");
        let (status, stderr) =
            wait_child_with_cancel_and_timeout(child, Duration::from_secs(5), &|| false)
                .expect("must drain >64 KiB stderr without deadlocking");
        assert!(!status.success());
        assert!(stderr.len() <= POSTER_STDERR_CAP_BYTES);
        assert!(stderr.contains("FINAL_ERR_LINE"));
    }

    #[cfg(unix)]
    #[test]
    fn wait_child_enforces_timeout_and_kills_hung_process() {
        let child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn sleep");
        let err = wait_child_with_cancel_and_timeout(child, Duration::from_millis(200), &|| false)
            .expect_err("hung process must time out");
        assert_eq!(err, POSTER_TIMEOUT_ERR);
    }
}
