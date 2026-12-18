use crate::models::*;
use crate::planner::materialize_argv;
use crate::platform::{disk_space_for_path, spawn_supervised_ffmpeg};
use std::collections::VecDeque;
#[cfg(unix)]
use std::io::Read;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum EncodeRunOutcome {
    Finished {
        staging_dir: PathBuf,
        partial_path: PathBuf,
        diagnostics: String,
    },
    Canceled {
        diagnostics: String,
        preserved_partial_path: Option<PathBuf>,
        preserved_partial_bytes: Option<u64>,
    },
    DiskReserveCrossed {
        free_bytes: u64,
        reserve_bytes: u64,
        diagnostics: String,
    },
    EarlyAbortedBelowSavings {
        progress_pct: f64,
        est_savings_pct: f64,
        required_savings_pct: u8,
        est_output_bytes: u64,
        diagnostics: String,
    },
    Failed {
        exit_code: Option<i32>,
        error_message: String,
        diagnostics: String,
    },
}

/// Bounded packet-copy buffer for optional mid-encode MP4 live preview branch.
/// Always drained continuously by a parent thread so FFmpeg never blocks even if preview is closed or stalls.
#[derive(Clone)]
pub struct PreviewPacketBuffer {
    pub inner: Arc<Mutex<PreviewBufferState>>,
}

pub struct PreviewBufferState {
    pub header: Vec<u8>,
    pub header_complete: bool,
    pub chunks: VecDeque<Vec<u8>>,
    pub total_buffered_bytes: usize,
    pub dropped_chunks: u64,
}

impl PreviewPacketBuffer {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(PreviewBufferState {
                header: Vec::new(),
                header_complete: false,
                chunks: VecDeque::new(),
                total_buffered_bytes: 0,
                dropped_chunks: 0,
            })),
        }
    }

    pub fn push_bytes(&self, data: &[u8]) {
        const MAX_HEADER: usize = 32 * 1024;
        const MAX_RING_BYTES: usize = 16 * 1024 * 1024;
        let Ok(mut st) = self.inner.lock() else {
            return;
        };
        if !st.header_complete {
            // Detect Matroska Cluster ID (0x1F 0x43 0xB6 0x75) so we capture clean EBML+Tracks header
            if let Some(pos) = data.windows(4).position(|w| w == [0x1f, 0x43, 0xb6, 0x75]) {
                st.header.extend_from_slice(&data[..pos]);
                st.header_complete = true;
                let rest = data[pos..].to_vec();
                if !rest.is_empty() {
                    st.total_buffered_bytes += rest.len();
                    st.chunks.push_back(rest);
                }
            } else if st.header.len() + data.len() <= MAX_HEADER {
                st.header.extend_from_slice(data);
                return;
            } else {
                st.header_complete = true;
            }
        } else {
            st.total_buffered_bytes += data.len();
            st.chunks.push_back(data.to_vec());
        }

        while st.total_buffered_bytes > MAX_RING_BYTES {
            if let Some(old) = st.chunks.pop_front() {
                st.total_buffered_bytes = st.total_buffered_bytes.saturating_sub(old.len());
                st.dropped_chunks += 1;
            } else {
                break;
            }
        }
    }

    pub fn snapshot_stream_bytes(&self) -> Vec<u8> {
        let Ok(st) = self.inner.lock() else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(st.header.len() + st.total_buffered_bytes);
        out.extend_from_slice(&st.header);
        for c in &st.chunks {
            out.extend_from_slice(c);
        }
        out
    }

    /// Return EBML+Tracks header plus only the most recent clusters (capped at ~1.5 MiB)
    /// starting cleanly at a Matroska Cluster boundary (`0x1F 0x43 0xB6 0x75`) for fast live decode.
    pub fn snapshot_tail_stream_bytes(&self) -> Vec<u8> {
        let Ok(st) = self.inner.lock() else {
            return Vec::new();
        };
        const MAX_TAIL: usize = 1536 * 1024;
        if st.total_buffered_bytes <= MAX_TAIL {
            let mut out = Vec::with_capacity(st.header.len() + st.total_buffered_bytes);
            out.extend_from_slice(&st.header);
            for c in &st.chunks {
                out.extend_from_slice(c);
            }
            return out;
        }
        let mut tail = Vec::new();
        for c in st.chunks.iter().rev() {
            tail.splice(0..0, c.iter().copied());
            if tail.len() >= MAX_TAIL {
                break;
            }
        }
        if let Some(pos) = tail.windows(4).position(|w| w == [0x1f, 0x43, 0xb6, 0x75]) {
            let mut out = Vec::with_capacity(st.header.len() + (tail.len() - pos));
            out.extend_from_slice(&st.header);
            out.extend_from_slice(&tail[pos..]);
            out
        } else {
            let mut out = Vec::with_capacity(st.header.len() + tail.len());
            out.extend_from_slice(&st.header);
            out.extend_from_slice(&tail);
            out
        }
    }
}

impl Default for PreviewPacketBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EarlyAbortPolicy {
    pub check_at_pct: u8,
    pub min_savings_pct: u8,
}

pub fn evaluate_early_abort(
    policy: EarlyAbortPolicy,
    out_time_secs: f64,
    duration_secs: Option<f64>,
    est_final_ratio: Option<f64>,
    input_bytes: u64,
) -> Option<(f64, f64, u64)> {
    let d = duration_secs.filter(|&v| v > 0.0)?;
    if out_time_secs < 2.0 || input_bytes == 0 {
        return None;
    }
    let progress_pct = ((out_time_secs / d) * 100.0).clamp(0.0, 100.0);
    let check_pct = f64::from(policy.check_at_pct.clamp(1, 90));
    if progress_pct < check_pct {
        return None;
    }
    let ratio = est_final_ratio.filter(|&r| r > 0.0 && r.is_finite())?;
    let est_savings_pct = (1.0 - (1.0 / ratio)) * 100.0;
    let min_savings = f64::from(policy.min_savings_pct.clamp(0, 95));
    if est_savings_pct < min_savings {
        let est_output_bytes = ((input_bytes as f64) / ratio).round().max(0.0) as u64;
        Some((progress_pct, est_savings_pct, est_output_bytes))
    } else {
        None
    }
}

pub struct RunEncodeParams<'a> {
    pub ffmpeg_path: &'a Path,
    pub job: &'a JobRecord,
    pub attempt_id: &'a str,
    pub staging_dir: &'a Path,
    pub partial_path: &'a Path,
    pub priority: ProcessPriority,
    pub reserve_bytes: u64,
    pub early_abort: Option<EarlyAbortPolicy>,
    pub cancel_flag: &'a Arc<AtomicBool>,
    pub suspend_flag: Option<&'a Arc<AtomicBool>>,
    pub preview_pipe_dir: Option<&'a Path>,
    pub preview_buffer: Option<PreviewPacketBuffer>,
    pub on_progress: Box<dyn Fn(JobProgressEvent) + Send + Sync>,
}

pub fn run_ffmpeg_attempt(params: RunEncodeParams<'_>) -> EncodeRunOutcome {
    run_ffmpeg_attempt_with_pid(params, None)
}

pub type ActiveEncodePidsMap = Arc<Mutex<std::collections::HashMap<String, (String, u32)>>>;

pub fn run_ffmpeg_attempt_with_pid(
    params: RunEncodeParams<'_>,
    active_encode_pids: Option<&ActiveEncodePidsMap>,
) -> EncodeRunOutcome {
    if let Err(e) = std::fs::create_dir_all(params.staging_dir) {
        return EncodeRunOutcome::Failed {
            exit_code: None,
            error_message: format!("Cannot create staging directory: {e}"),
            diagnostics: String::new(),
        };
    }

    let Some(plan) = params.job.plan.as_ref() else {
        return EncodeRunOutcome::Failed {
            exit_code: None,
            error_message: "Missing track plan for job".to_string(),
            diagnostics: String::new(),
        };
    };

    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut args = materialize_argv(&plan.argv, params.partial_path);

    // Optional bounded preview branch for ordinary MP4 when a preview side-pipe/FIFO is supplied.
    // Uses FFmpeg's `tee` muxer (`onfail=ignore`) + a non-blocking parent drain thread so the archive writer
    // never blocks or fails even if the preview worker is closed, stalled, or killed.
    #[allow(unused_mut)]
    let mut fifo_cleanup_path: Option<PathBuf> = None;
    let fifo_stop = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    let fifo_drain_handle: Option<std::thread::JoinHandle<()>> = {
        if params.job.recipe.container == ContainerFormat::Mp4
            && params.job.recipe.family == PresetFamily::Archive
            && args.len() >= 5
            && args[args.len() - 5..]
                == [
                    "-movflags",
                    "+faststart",
                    "-f",
                    "mp4",
                    &params.partial_path.to_string_lossy(),
                ]
        {
            if let (Some(pdir), Some(pbuf)) =
                (params.preview_pipe_dir, params.preview_buffer.clone())
            {
                if let Err(e) = std::fs::create_dir_all(pdir) {
                    eprintln!("[runner] failed to create preview pipe dir {}: {e}", pdir.display());
                }
                let fifo_path = pdir.join(format!("preview-{}.mkv.fifo", params.attempt_id));
                let _ = std::fs::remove_file(&fifo_path);
                if let Ok(c_fifo) = std::ffi::CString::new(fifo_path.as_os_str().as_encoded_bytes())
                {
                    if unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) } == 0 {
                        fifo_cleanup_path = Some(fifo_path.clone());
                        // Replace trailing `-movflags +faststart -f mp4 <partial>` with `-flags +global_header -f tee ...`
                        let new_len = args.len() - 5;
                        args.truncate(new_len);
                        let escape_tee = |s: &str| s.replace('\\', "\\\\").replace(':', "\\:");
                        let tee_target = format!(
                            "[f=mp4:movflags=+faststart]{}|[select=v:f=matroska:onfail=ignore]{}",
                            escape_tee(&params.partial_path.to_string_lossy()),
                            escape_tee(&fifo_path.to_string_lossy())
                        );
                        args.extend([
                            "-flags".to_string(),
                            "+global_header".to_string(),
                            "-f".to_string(),
                            "tee".to_string(),
                            tee_target,
                        ]);

                        let fp_clone = fifo_path.clone();
                        let stop_clone = fifo_stop.clone();
                        Some(std::thread::spawn(move || {
                            use std::os::unix::io::FromRawFd;
                            let Ok(c_path) =
                                std::ffi::CString::new(fp_clone.as_os_str().as_encoded_bytes())
                            else {
                                return;
                            };
                            let fd = unsafe {
                                libc::open(
                                    c_path.as_ptr(),
                                    libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
                                )
                            };
                            if fd < 0 {
                                return;
                            }
                            let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
                            let mut buf = [0u8; 32768];
                            let mut saw_writer = false;
                            let mut stop_deadline: Option<Instant> = None;
                            loop {
                                if stop_clone.load(Ordering::Relaxed) && stop_deadline.is_none() {
                                    stop_deadline =
                                        Some(Instant::now() + Duration::from_millis(200));
                                }
                                if let Some(dl) = stop_deadline {
                                    if Instant::now() >= dl {
                                        break;
                                    }
                                }
                                match file.read(&mut buf) {
                                    Ok(0) => {
                                        if saw_writer || stop_clone.load(Ordering::Relaxed) {
                                            break;
                                        }
                                        std::thread::sleep(Duration::from_millis(15));
                                    }
                                    Ok(n) => {
                                        saw_writer = true;
                                        pbuf.push_bytes(&buf[..n]);
                                    }
                                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                        std::thread::sleep(Duration::from_millis(15));
                                    }
                                    Err(_) => break,
                                }
                            }
                        }))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    };

    let mut supervised = match spawn_supervised_ffmpeg(params.ffmpeg_path, &args, params.priority) {
        Ok(s) => s,
        Err(e) => {
            fifo_stop.store(true, Ordering::Relaxed);
            #[cfg(unix)]
            if let Some(fh) = fifo_drain_handle {
                let _ = fh.join();
            }
            if let Some(fp) = fifo_cleanup_path {
                let _ = std::fs::remove_file(fp);
            }
            return EncodeRunOutcome::Failed {
                exit_code: None,
                error_message: e,
                diagnostics: String::new(),
            };
        }
    };
    if let Some(slot) = active_encode_pids {
        if let Ok(mut g) = slot.lock() {
            g.insert(
                params.job.id.clone(),
                (params.job.queue_id.clone(), supervised.pid()),
            );
        }
    }

    let mut stdin_opt = supervised.stdin.take();
    let stdout = supervised.stdout.take();
    let stderr = supervised.stderr.take();

    // Drain stderr concurrently into a bounded ring buffer (last 200 lines).
    // Use lossy byte-level line reading so non-UTF-8 metadata tags (e.g. GBK/Shift-JIS in .rmvb)
    // never terminate stderr draining early or trigger SIGPIPE in FFmpeg.
    let stderr_lines = Arc::new(Mutex::new(VecDeque::<String>::with_capacity(200)));
    let stderr_clone = stderr_lines.clone();
    let stderr_handle = std::thread::spawn(move || {
        if let Some(se) = stderr {
            drain_lossy_lines(se, |line| {
                if let Ok(mut q) = stderr_clone.lock() {
                    if q.len() >= 200 {
                        q.pop_front();
                    }
                    q.push_back(line);
                }
            });
        }
    });

    // Drain stdout (-progress pipe:1) concurrently.
    // Use the longest positive duration reported across container format and streams so
    // files with truncated or missing format.duration don't saturate at 99-100% early.
    let duration_secs = params.job.probe.as_ref().and_then(|p| {
        let fmt_dur = p
            .format
            .duration_secs
            .filter(|d| d.is_finite() && *d > 0.0);
        let stream_max = p
            .streams
            .iter()
            .filter_map(|s| s.duration_secs.filter(|d| d.is_finite() && *d > 0.0))
            .fold(None::<f64>, |acc, d| Some(acc.map_or(d, |a| a.max(d))));
        match (fmt_dur, stream_max) {
            (Some(f), Some(s)) => Some(f.max(s)),
            (Some(f), None) => Some(f),
            (None, Some(s)) => Some(s),
            (None, None) => None,
        }
    });
    let input_bytes = params.job.input_bytes;
    let job_id = params.job.id.clone();
    let queue_id = params.job.queue_id.clone();
    let partial_clone = params.partial_path.to_path_buf();
    let progress_cb = Arc::new(params.on_progress);
    let progress_cb_thread = progress_cb.clone();
    let early_abort_policy = params.early_abort;
    type EarlyAbortHit = (f64, f64, u8, u64);
    let early_abort_triggered: Arc<Mutex<Option<EarlyAbortHit>>> = Arc::new(Mutex::new(None));
    let early_abort_thread = early_abort_triggered.clone();
    let started = Instant::now();

    let stdout_handle = std::thread::spawn(move || {
        let mut out_time_secs = 0.0f64;
        let mut speed: Option<f64> = None;
        let mut fps: Option<f64> = None;
        let mut total_size: Option<u64> = None;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut saw_progress_end = false;
        let mut prev_out_time = 0.0f64;
        let mut prev_bytes = 0u64;
        let mut last_est_ratio: Option<f64> = None;

        if let Some(so) = stdout {
            drain_lossy_lines(so, |line| {
                let Some((k, v)) = line.split_once('=') else {
                    return;
                };
                let key = k.trim();
                let val = v.trim();
                match key {
                    "out_time_us" | "out_time_ms" => {
                        if let Ok(us) = val.parse::<i64>() {
                            if us >= 0 {
                                out_time_secs = us as f64 / 1_000_000.0;
                            }
                        }
                    }
                    "speed" => {
                        let cleaned = val.trim_end_matches('x').trim();
                        if let Ok(sp) = cleaned.parse::<f64>() {
                            if sp > 0.0 {
                                speed = Some(sp);
                            }
                        }
                    }
                    "fps" => {
                        if let Ok(f) = val.parse::<f64>() {
                            if f > 0.0 {
                                fps = Some(f);
                            }
                        }
                    }
                    "total_size" => {
                        if let Ok(sz) = val.parse::<u64>() {
                            total_size = Some(sz);
                        }
                    }
                    "progress" => {
                        if val == "end" {
                            saw_progress_end = true;
                        }
                        if last_emit.elapsed() >= Duration::from_millis(450) || val == "end" {
                            let fs_bytes = std::fs::metadata(&partial_clone)
                                .map(|m| m.len())
                                .unwrap_or(0);
                            let bytes_written = total_size.unwrap_or(0).max(fs_bytes);
                            let eta_secs = match (duration_secs, speed) {
                                (Some(d), Some(sp)) if sp > 0.001 && d > out_time_secs => {
                                    Some((d - out_time_secs) / sp)
                                }
                                _ => None,
                            };
                            // Estimate final ratio once >= 2s of encoded media & non-zero output exists,
                            // smoothing over ticks where muxer buffers before flushing.
                            let est_final_ratio = match duration_secs {
                                Some(d) if d > 0.0 && out_time_secs >= 2.0 && bytes_written > 0 => {
                                    let advancing = (out_time_secs > prev_out_time
                                        && bytes_written > prev_bytes)
                                        || last_est_ratio.is_none();
                                    if advancing || val == "end" {
                                        let frac = (out_time_secs / d).clamp(0.0005, 1.0);
                                        let est_out = (bytes_written as f64) / frac;
                                        if est_out > 0.0 && input_bytes > 0 {
                                            last_est_ratio = Some((input_bytes as f64) / est_out);
                                        }
                                    }
                                    last_est_ratio
                                }
                                _ => None,
                            };
                            prev_out_time = out_time_secs;
                            prev_bytes = bytes_written;
                            last_emit = Instant::now();

                            (progress_cb_thread)(JobProgressEvent {
                                job_id: job_id.clone(),
                                queue_id: queue_id.clone(),
                                status: JobStatus::Encoding,
                                out_time_secs,
                                duration_secs,
                                speed,
                                fps,
                                bytes_written,
                                eta_secs,
                                est_final_ratio,
                                elapsed_secs: started.elapsed().as_secs_f64(),
                            });

                            if let Some(policy) = early_abort_policy {
                                if let Some((prog_pct, est_sav_pct, est_out)) = evaluate_early_abort(
                                    policy,
                                    out_time_secs,
                                    duration_secs,
                                    est_final_ratio,
                                    input_bytes,
                                ) {
                                    if let Ok(mut g) = early_abort_thread.lock() {
                                        if g.is_none() {
                                            *g = Some((
                                                prog_pct,
                                                est_sav_pct,
                                                policy.min_savings_pct.clamp(0, 95),
                                                est_out,
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            });
        }
        saw_progress_end
    });

    // Poll child exit + cancellation + periodic disk free-space reserve check
    let mut last_space_check = Instant::now();
    let mut disk_crossed: Option<(u64, u64)> = None;
    let mut was_canceled = false;
    let mut is_suspended = false;

    let exit_status = loop {
        match supervised.child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }

        if let Some(sf) = params.suspend_flag {
            let want_suspended = sf.load(Ordering::Relaxed);
            if want_suspended && !is_suspended {
                if supervised.suspend_group().is_ok() {
                    is_suspended = true;
                }
            } else if !want_suspended && is_suspended {
                if supervised.resume_group().is_ok() {
                    is_suspended = false;
                }
            }
        }

        let mut should_terminate = false;
        if params.cancel_flag.load(Ordering::Relaxed) {
            was_canceled = true;
            should_terminate = true;
        } else if early_abort_triggered
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
        {
            should_terminate = true;
        } else if !is_suspended
            && params.reserve_bytes > 0
            && last_space_check.elapsed() >= Duration::from_secs(2)
        {
            last_space_check = Instant::now();
            if let Ok(vs) = disk_space_for_path(params.staging_dir) {
                if vs.free_bytes < params.reserve_bytes {
                    disk_crossed = Some((vs.free_bytes, params.reserve_bytes));
                    should_terminate = true;
                }
            }
        }

        if should_terminate {
            if is_suspended {
                let _ = supervised.resume_group();
            }
            if was_canceled {
                if let Some(mut stdin) = stdin_opt.take() {
                    let _ = stdin.write_all(b"q\n");
                    let _ = stdin.flush();
                    drop(stdin);
                }
                let grace_deadline = Instant::now() + Duration::from_millis(1800);
                let mut graceful_st = None;
                while Instant::now() < grace_deadline {
                    match supervised.child.try_wait() {
                        Ok(Some(st)) => {
                            graceful_st = Some(st);
                            break;
                        }
                        Ok(None) => std::thread::sleep(Duration::from_millis(30)),
                        Err(_) => break,
                    }
                }
                if graceful_st.is_some() {
                    break graceful_st;
                }
                supervised.kill_group();
                let st = supervised.child.wait().ok();
                break st;
            } else {
                drop(stdin_opt.take());
                supervised.kill_group();
                let st = supervised.child.wait().ok();
                break st;
            }
        }

        std::thread::sleep(Duration::from_millis(40));
    };

    if let Some(slot) = active_encode_pids {
        if let Ok(mut g) = slot.lock() {
            g.remove(&params.job.id);
        }
    }
    drop(stdin_opt);
    let _saw_end = stdout_handle.join().unwrap_or(false);
    let _ = stderr_handle.join();
    fifo_stop.store(true, Ordering::Relaxed);
    #[cfg(unix)]
    if let Some(fh) = fifo_drain_handle {
        let _ = fh.join();
    }
    if let Some(fp) = fifo_cleanup_path {
        let _ = std::fs::remove_file(fp);
    }

    let diagnostics = stderr_lines
        .lock()
        .map(|q| q.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();

    if let Some((free_bytes, reserve_bytes)) = disk_crossed {
        // Remove positively identified app-owned partial file and staging dir
        let _ = std::fs::remove_file(params.partial_path);
        let _ = std::fs::remove_dir(params.staging_dir);
        return EncodeRunOutcome::DiskReserveCrossed {
            free_bytes,
            reserve_bytes,
            diagnostics,
        };
    }

    if was_canceled || params.cancel_flag.load(Ordering::Relaxed) {
        let preserved = std::fs::metadata(params.partial_path)
            .ok()
            .filter(|m| m.is_file() && m.len() > 4096)
            .map(|m| (params.partial_path.to_path_buf(), m.len()));
        let (preserved_partial_path, preserved_partial_bytes) = match preserved {
            Some((p, len)) => (Some(p), Some(len)),
            None => {
                let _ = std::fs::remove_file(params.partial_path);
                let _ = std::fs::remove_dir(params.staging_dir);
                (None, None)
            }
        };
        return EncodeRunOutcome::Canceled {
            diagnostics,
            preserved_partial_path,
            preserved_partial_bytes,
        };
    }

    if let Some((progress_pct, est_savings_pct, required_savings_pct, est_output_bytes)) =
        early_abort_triggered.lock().ok().and_then(|g| *g)
    {
        let _ = std::fs::remove_file(params.partial_path);
        let _ = std::fs::remove_dir(params.staging_dir);
        return EncodeRunOutcome::EarlyAbortedBelowSavings {
            progress_pct,
            est_savings_pct,
            required_savings_pct,
            est_output_bytes,
            diagnostics,
        };
    }

    match exit_status {
        Some(st) if st.success() => EncodeRunOutcome::Finished {
            staging_dir: params.staging_dir.to_path_buf(),
            partial_path: params.partial_path.to_path_buf(),
            diagnostics,
        },
        Some(st) => {
            let tail = summarize_ffmpeg_error(&diagnostics, st.code());
            let _ = std::fs::remove_file(params.partial_path);
            let _ = std::fs::remove_dir(params.staging_dir);
            EncodeRunOutcome::Failed {
                exit_code: st.code(),
                error_message: tail,
                diagnostics,
            }
        }
        None => {
            let _ = std::fs::remove_file(params.partial_path);
            let _ = std::fs::remove_dir(params.staging_dir);
            EncodeRunOutcome::Failed {
                exit_code: None,
                error_message: "FFmpeg process terminated unexpectedly".to_string(),
                diagnostics,
            }
        }
    }
}

/// Reads newline-delimited lines from `reader` using UTF-8 lossy decoding so invalid byte
/// sequences (such as legacy GBK/Shift-JIS metadata emitted by FFmpeg on stderr) never abort
/// pipe draining or close the pipe early.
pub(crate) fn drain_lossy_lines<R: std::io::Read, F: FnMut(String)>(reader: R, mut on_line: F) {
    let mut buf_reader = BufReader::new(reader);
    let mut raw = Vec::with_capacity(256);
    loop {
        raw.clear();
        match buf_reader.read_until(b'\n', &mut raw) {
            Ok(0) => break,
            Ok(_) => {
                while matches!(raw.last(), Some(b'\n' | b'\r')) {
                    raw.pop();
                }
                on_line(String::from_utf8_lossy(&raw).into_owned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

fn is_encoder_info_noise(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    trimmed.starts_with("x265 [info]:")
        || trimmed.starts_with("Svt[info]:")
        || trimmed.starts_with("SVT [info]:")
        || (lower.starts_with("encoded ") && lower.contains(" frames in "))
        || ((lower.starts_with("[libx265") || lower.starts_with("[libsvtav1"))
            && lower.contains("[info]"))
        || (trimmed.starts_with("frame=") && lower.contains("fps="))
}

pub fn summarize_ffmpeg_error(diagnostics: &str, exit_code: Option<i32>) -> String {
    let specific: Vec<&str> = diagnostics
        .lines()
        .map(str::trim)
        .filter(|line| {
            !is_encoder_info_noise(line) && !line.eq_ignore_ascii_case("Conversion failed!")
        })
        .collect();

    if !specific.is_empty() {
        let is_teardown_line = |line: &str| {
            let l = line.to_ascii_lowercase();
            l.contains("error closing file")
                || l.contains("error writing trailer")
                || l.contains("terminating thread with return code")
        };
        let len = specific.len();
        let tail = &specific[len.saturating_sub(4)..];
        // If the trailing 4 lines are mostly teardown cascade (e.g. -22 / Error writing trailer /
        // Error closing file), surface the last root-cause error line that preceded them.
        if tail.iter().all(|l| is_teardown_line(l)) {
            if let Some(root_cause) = specific[..len.saturating_sub(4)]
                .iter()
                .rev()
                .find(|l| !is_teardown_line(l))
            {
                let mut combined = vec![*root_cause];
                combined.extend_from_slice(&specific[len.saturating_sub(3)..]);
                return combined.join(" | ");
            }
        }
        return tail.join(" | ");
    }

    let non_empty: Vec<&str> = diagnostics
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if !non_empty.is_empty() {
        let len = non_empty.len();
        return non_empty[len.saturating_sub(4)..].join(" | ");
    }

    format!("FFmpeg exited with status {:?}", exit_code)
}

#[cfg(test)]
mod tests {
    use super::{drain_lossy_lines, evaluate_early_abort, summarize_ffmpeg_error, EarlyAbortPolicy};

    #[test]
    fn drain_lossy_lines_survives_non_utf8_metadata_without_stopping() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"[in#0] Invalid stream index 2\n");
        raw.extend_from_slice(b"  Metadata:\n");
        // GBK/Shift-JIS non-UTF-8 bytes followed by valid trailing lines
        raw.extend_from_slice(b"    title : ");
        raw.extend_from_slice(&[0xBB, 0xB5, 0xBA, 0xA2, 0xD7, 0xD3, b'\r', b'\n']);
        raw.extend_from_slice(b"Stream #0:0: Video: rv40\n");
        raw.extend_from_slice(b"video:1024KiB audio:256KiB\n");

        let mut lines = Vec::new();
        drain_lossy_lines(raw.as_slice(), |line| lines.push(line));
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], "[in#0] Invalid stream index 2");
        assert_eq!(lines[1], "  Metadata:");
        assert!(lines[2].starts_with("    title : "));
        assert_eq!(lines[3], "Stream #0:0: Video: rv40");
        assert_eq!(lines[4], "video:1024KiB audio:256KiB");
    }

    #[test]
    fn filters_x265_info_and_summary_lines() {
        let log = "\
[matroska @ 0x123] Can't write packet with unknown timestamp
av_interleaved_write_frame(): Invalid argument
Error writing trailer of out.mkv.ffq.part: Invalid argument
x265 [info]: frame I: 42, Avg QP:18.0
x265 [info]: Weighted P-Frames: Y:0.2% UV:0.0%

encoded 7780 frames in 466.57s (16.67 fps), 3186.92 kb/s, Avg QP:24.01
Conversion failed!
";
        let summary = summarize_ffmpeg_error(log, Some(1));
        assert!(summary.contains("Error writing trailer"));
        assert!(!summary.contains("x265 [info]"));
        assert!(!summary.contains("encoded 7780 frames"));
    }

    #[test]
    fn filters_svt_av1_info_lines_and_keeps_error() {
        let log = "\
Svt[info]: SVT [version]: SVT-AV1 Encoder Lib v2.3.0
Svt[info]: Number of logical cores available: 16
Svt[error]: Instance 1: Source height must be a multiple of 2
Error opening output files: Invalid argument
Conversion failed!
";
        let summary = summarize_ffmpeg_error(log, Some(234));
        assert!(summary.contains("Svt[error]: Instance 1"));
        assert!(summary.contains("Error opening output files"));
        assert!(!summary.contains("Svt[info]:"));
    }

    #[test]
    fn early_abort_triggers_only_past_threshold_when_savings_insufficient() {
        let pol = EarlyAbortPolicy {
            check_at_pct: 10,
            min_savings_pct: 10,
        };
        // Before 10% progress: never triggers
        assert!(evaluate_early_abort(pol, 9.0, Some(100.0), Some(1.02), 1_000_000).is_none());
        // At 12% progress with 20% savings (ratio 1.25): passes
        assert!(evaluate_early_abort(pol, 12.0, Some(100.0), Some(1.25), 1_000_000).is_none());
        // At 12% progress with ~4.8% savings (ratio 1.05 < 10% savings): aborts
        let hit = evaluate_early_abort(pol, 12.0, Some(100.0), Some(1.05), 1_000_000)
            .expect("expected early abort");
        assert!((hit.0 - 12.0).abs() < 0.01);
        assert!(hit.1 < 10.0);
        assert!(hit.2 > 900_000);
        // Projected larger file (ratio 0.85 -> -17.6% savings): aborts
        let hit_larger = evaluate_early_abort(pol, 10.5, Some(100.0), Some(0.85), 1_000_000)
            .expect("expected early abort on larger projection");
        assert!(hit_larger.1 < 0.0);
    }

    #[cfg(unix)]
    #[test]
    fn cargo_test_harness_runs_the_requested_supervised_command() {
        use crate::models::ProcessPriority;
        use crate::platform::spawn_supervised_ffmpeg;
        use std::io::Read;
        use std::path::Path;

        let args = vec![
            "-c".to_string(),
            "printf supervisor-command-ran".to_string(),
        ];
        let mut supervised =
            spawn_supervised_ffmpeg(Path::new("/bin/sh"), &args, ProcessPriority::Normal)
                .expect("spawn supervised shell");
        let mut stdout = Vec::new();
        supervised
            .stdout
            .take()
            .expect("stdout pipe")
            .read_to_end(&mut stdout)
            .expect("read child stdout");
        let status = supervised.child.wait().expect("wait for child");
        let mut stderr = Vec::new();
        supervised
            .stderr
            .take()
            .expect("stderr pipe")
            .read_to_end(&mut stderr)
            .expect("read child stderr");

        assert!(
            status.success(),
            "child failed: {}",
            String::from_utf8_lossy(&stderr)
        );
        assert_eq!(String::from_utf8_lossy(&stdout), "supervisor-command-ran");
    }

    #[cfg(unix)]
    #[test]
    fn kill_group_terminates_supervised_child_and_closes_pipes_promptly() {
        use crate::models::ProcessPriority;
        use crate::platform::spawn_supervised_ffmpeg;
        use std::io::Read;
        use std::path::Path;
        use std::time::{Duration, Instant};

        // Trap SIGTERM inside the child so we exercise the full control-pipe EOF -> SIGTERM -> SIGKILL path.
        let args = vec!["-c".to_string(), "trap '' TERM; sleep 60".to_string()];
        let mut sup = spawn_supervised_ffmpeg(Path::new("/bin/sh"), &args, ProcessPriority::Normal)
            .expect("spawn supervised shell");
        let mut stdout = sup.stdout.take().expect("stdout pipe");
        let mut stderr = sup.stderr.take().expect("stderr pipe");
        let out_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
        });
        let err_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf);
        });

        // Give the child a moment to install the SIGTERM trap.
        std::thread::sleep(Duration::from_millis(80));
        let t0 = Instant::now();
        sup.kill_group();
        let _ = sup.child.wait();
        out_handle
            .join()
            .expect("stdout pipe should close without hanging");
        err_handle
            .join()
            .expect("stderr pipe should close without hanging");
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "kill_group took too long: {:?}",
            t0.elapsed()
        );
    }
}
