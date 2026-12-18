use crate::catalog::to_long_fs_path;
use crate::db::Database;
use chrono::Utc;
use image::{DynamicImage, GenericImageView};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

pub const FRAME_CACHE_ALGO_VERSION: &str = "frames_v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SamplingMode {
    FixedInterval {
        interval_secs: f64,
    },
    Percentage {
        count: usize,
    },
    SceneChange {
        threshold: f64,
        max_frames: usize,
    },
    Keyframes {
        max_frames: usize,
    },
    Adaptive {
        initial_count: usize,
        dense_count: usize,
    },
}

impl Default for SamplingMode {
    fn default() -> Self {
        Self::Percentage { count: 8 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SampledFrame {
    pub index: usize,
    pub timestamp_secs: f64,
    pub path: String,
}

impl SampledFrame {
    /// A background migration can complete between sampling and inference.
    /// Resolve the corresponding sibling only inside the app's frame store.
    pub(crate) fn load(&self, db: &Database) -> Result<DynamicImage, String> {
        let path = Path::new(&self.path);
        let image = crate::cache_crypto::load_cached_image(&db.app_data_dir, path);
        if image.is_ok() || path.exists() || !path.starts_with(db.app_data_dir.join("analysis_cache")) {
            return image;
        }
        let ext = if crate::cache_crypto::is_encrypted_path(path) {
            "png"
        } else {
            crate::cache_crypto::ENCRYPTED_EXT
        };
        crate::cache_crypto::load_cached_image(&db.app_data_dir, &path.with_extension(ext))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlackFrozenReport {
    pub file_key: String,
    pub sampled_frames: usize,
    pub black_frame_timestamps: Vec<f64>,
    pub frozen_intervals: Vec<(f64, f64)>,
    pub black_ratio: f64,
    pub is_mostly_black: bool,
    pub has_frozen_segments: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheStats {
    pub cache_dir: String,
    pub total_bytes: u64,
    pub file_count: usize,
    pub budget_bytes: u64,
}

pub fn analysis_cache_dir(db: &Database) -> PathBuf {
    let dir = db.app_data_dir.join("analysis_cache");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("[analysis] failed to create analysis cache dir {}: {e}", dir.display());
    }
    dir
}

pub fn get_cache_stats(db: &Database) -> Result<CacheStats, String> {
    let dir = analysis_cache_dir(db);
    let budget_bytes: u64 = db
        .get_setting("analysis_cache_budget_bytes")?
        .unwrap_or(2 * 1024 * 1024 * 1024);
    let mut total_bytes = 0u64;
    let mut file_count = 0usize;
    walk_cache_size(&dir, &mut total_bytes, &mut file_count);
    Ok(CacheStats {
        cache_dir: dir.to_string_lossy().to_string(),
        total_bytes,
        file_count,
        budget_bytes,
    })
}

fn walk_cache_size(dir: &Path, total: &mut u64, count: &mut usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk_cache_size(&p, total, count);
        } else if let Ok(m) = e.metadata() {
            *total += m.len();
            *count += 1;
        }
    }
}

pub fn evict_cache_to_budget(db: &Database, max_bytes: u64) -> Result<u64, String> {
    let dir = analysis_cache_dir(db);
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    collect_cache_files(&dir, &mut files);
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= max_bytes {
        return Ok(0);
    }
    files.sort_by_key(|f| f.2);
    let mut freed = 0u64;
    for (path, sz, _) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(sz);
            freed += sz;
        }
    }
    Ok(freed)
}

pub fn clear_analysis_cache(db: &Database) -> Result<u64, String> {
    let dir = analysis_cache_dir(db);
    let stats = get_cache_stats(db)?;
    if dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[analysis] failed to remove analysis cache dir {}: {e}", dir.display());
            }
        }
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to recreate analysis cache dir: {e}"))?;
    }
    let conn = db.lock_conn()?;
    conn.execute("UPDATE media_files SET thumbnail_path = NULL", [])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM analysis_results WHERE analysis_type = 'sampled_frames'",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(stats.total_bytes)
}

fn collect_cache_files(dir: &Path, out: &mut Vec<(PathBuf, u64, std::time::SystemTime)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_cache_files(&p, out);
        } else if let Ok(m) = e.metadata() {
            let t = m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            out.push((p, m.len(), t));
        }
    }
}

fn sampling_algo_key(mode: &SamplingMode) -> String {
    match mode {
        SamplingMode::FixedInterval { interval_secs } => {
            format!("{FRAME_CACHE_ALGO_VERSION}:fixed_{:.1}", interval_secs)
        }
        SamplingMode::Percentage { count } => format!("{FRAME_CACHE_ALGO_VERSION}:pct_{count}"),
        SamplingMode::SceneChange {
            threshold,
            max_frames,
        } => {
            format!(
                "{FRAME_CACHE_ALGO_VERSION}:scene_{:.2}_{max_frames}",
                threshold
            )
        }
        SamplingMode::Keyframes { max_frames } => {
            format!("{FRAME_CACHE_ALGO_VERSION}:kf_{max_frames}")
        }
        SamplingMode::Adaptive {
            initial_count,
            dense_count,
        } => {
            format!("{FRAME_CACHE_ALGO_VERSION}:adapt_{initial_count}_{dense_count}")
        }
    }
}

/// Shared adaptive frame extraction used by thumbnails, perceptual hashing, OCR, semantic search, and black/frozen checks.
/// Cached by content identity (`file_key` + `sampling_algo_key`), surviving renames and tag edits without colliding across modes.
pub fn extract_sampled_frames(
    db: &Database,
    ffmpeg_path: &Path,
    file_key: &str,
    mode: &SamplingMode,
) -> Result<Vec<SampledFrame>, String> {
    let sampling_key = serde_json::to_string(mode).unwrap_or_else(|_| "default".to_string());
    let algo_key = sampling_algo_key(mode);
    let writer = crate::cache_crypto::cache_writer(db)?;
    let cache_prefs = crate::cache::checked_cache_preferences(db)?;
    let cache_enabled = cache_prefs.analysis_frames;
    let encrypt_caches = cache_prefs.encrypt_image_caches;
    if cache_enabled {
        let conn = db.lock_conn()?;
        let cached: Option<String> = conn
            .query_row(
                "SELECT result_json FROM analysis_results
                 WHERE file_key = ?1 AND analysis_type = 'sampled_frames' AND algo_version = ?2",
                params![file_key, algo_key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(json) = cached {
            if let Ok(frames) = serde_json::from_str::<Vec<SampledFrame>>(&json) {
                if !frames.is_empty() && frames.iter().all(|f| Path::new(&f.path).exists()
                    && crate::cache_crypto::is_encrypted_path(Path::new(&f.path)) == encrypt_caches) {
                    return Ok(frames);
                }
            }
        }
    }

    let (file_path, media_type, duration_secs, vr_projection, width, height): (
        String,
        String,
        Option<f64>,
        Option<String>,
        Option<i64>,
        Option<i64>,
    ) =
        {
            let conn = db.lock_conn()?;
            conn.query_row(
            "SELECT fl.path, ma.media_type, mf.duration_secs, mf.vr_projection, mf.width, mf.height
             FROM media_files mf
             JOIN media_assets ma ON ma.asset_id = mf.asset_id
             JOIN file_locations fl ON fl.file_key = mf.file_key AND fl.is_current = 1
             WHERE mf.file_key = ?1
             LIMIT 1",
            params![file_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .map_err(|e| format!("Media file not found in catalog: {e}"))?
        };

    let src = to_long_fs_path(Path::new(&file_path));
    if !src.exists() {
        return Err(format!("Source file is offline or missing: {file_path}"));
    }

    let cache_subdir = analysis_cache_dir(db).join(file_key);
    std::fs::create_dir_all(&cache_subdir).map_err(|e| e.to_string())?;
    // FFmpeg's image-sequence muxer requires paths. Keep temporary decoder
    // output out of the persistent cache; publish only authenticated envelopes.
    let staging = encrypt_caches.then(tempfile::tempdir).transpose().map_err(|e| e.to_string())?;
    let frame_dir = staging.as_ref().map_or(cache_subdir.as_path(), |dir| dir.path());

    // Handle static images directly without FFmpeg video decoding
    if media_type == "image" {
        let mut out_png = cache_subdir.join("frame_0000.png");
        let img = image::open(&src).map_err(|e| format!("Failed to open image: {e}"))?;
        let thumb = img.thumbnail(640, 640);
        if encrypt_caches {
            let mut png = std::io::Cursor::new(Vec::new());
            thumb.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
            out_png.set_extension(crate::cache_crypto::ENCRYPTED_EXT);
            crate::cache_crypto::write_cache_file_atomic(&db.app_data_dir, &out_png, png.get_ref(), true)?;
        } else {
            thumb.save(&out_png).map_err(|e| format!("Failed to save cached frame: {e}"))?;
        }
        let frames = vec![SampledFrame {
            index: 0,
            timestamp_secs: 0.0,
            path: out_png.to_string_lossy().to_string(),
        }];
        if cache_enabled {
            save_sampled_frames_cache(db, file_key, &algo_key, &sampling_key, &frames)?;
        }
        return Ok(frames);
    }

    if media_type != "video" {
        return Ok(Vec::new());
    }

    let dur = duration_secs.unwrap_or(10.0).max(0.2);
    let timestamps = compute_timestamps(dur, mode);
    let is_tb = height.unwrap_or(0) >= width.unwrap_or(1) && vr_projection.is_some();
    let vr_crop = match vr_projection.as_deref() {
        Some("VR180") if is_tb => Some("crop=iw:ih/2:0:0,"),
        Some("VR180") => Some("crop=iw/2:ih:0:0,"),
        Some("VR360") => Some("v360=e:rectilinear:h_fov=100:v_fov=75:w=640:h=480,"),
        _ => None,
    };

    let mut frames = Vec::new();
    match mode {
        SamplingMode::SceneChange {
            threshold,
            max_frames,
        } => {
            let pattern = frame_dir.join("scene_%04d.png");
            let vf = format!(
                "{}select='gt(scene,{threshold:.3})',scale='min(640,iw)':-2",
                vr_crop.unwrap_or("")
            );
            let mut cmd = Command::new(ffmpeg_path);
            cmd.args([
                "-hide_banner",
                "-y",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ])
            .arg(&src)
            .args([
                "-vf",
                &vf,
                "-vsync",
                "vfr",
                "-frames:v",
                &max_frames.to_string(),
            ])
            .arg(&pattern);
            apply_no_window(&mut cmd);
            let _ = cmd.output();
            if let Ok(entries) = std::fs::read_dir(frame_dir) {
                let mut found: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|s| s.starts_with("scene_") && s.ends_with(".png"))
                            .unwrap_or(false)
                    })
                    .collect();
                found.sort();
                let n = found.len().max(1);
                for (i, p) in found.into_iter().enumerate() {
                    let t = dur * ((i as f64 + 0.5) / n as f64);
                    frames.push(SampledFrame {
                        index: i,
                        timestamp_secs: t,
                        path: p.to_string_lossy().to_string(),
                    });
                }
            }
            if frames.is_empty() {
                // Fallback to percentage sampling when a video has uniform scenes
                drop(writer);
                return extract_sampled_frames(
                    db,
                    ffmpeg_path,
                    file_key,
                    &SamplingMode::Percentage {
                        count: (*max_frames).min(8),
                    },
                );
            }
        }
        SamplingMode::Keyframes { max_frames } => {
            let pattern = frame_dir.join("kf_%04d.png");
            let vf = format!(
                "{}select='eq(pict_type,I)',scale='min(640,iw)':-2",
                vr_crop.unwrap_or("")
            );
            let mut cmd = Command::new(ffmpeg_path);
            cmd.args([
                "-hide_banner",
                "-y",
                "-skip_frame",
                "nokey",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ])
            .arg(&src)
            .args([
                "-vf",
                &vf,
                "-vsync",
                "vfr",
                "-frames:v",
                &max_frames.to_string(),
            ])
            .arg(&pattern);
            apply_no_window(&mut cmd);
            let _ = cmd.output();
            if let Ok(entries) = std::fs::read_dir(frame_dir) {
                let mut found: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|s| s.starts_with("kf_") && s.ends_with(".png"))
                            .unwrap_or(false)
                    })
                    .collect();
                found.sort();
                let n = found.len().max(1);
                for (i, p) in found.into_iter().enumerate() {
                    let t = dur * ((i as f64 + 0.5) / n as f64);
                    frames.push(SampledFrame {
                        index: i,
                        timestamp_secs: t,
                        path: p.to_string_lossy().to_string(),
                    });
                }
            }
        }
        _ => {
            for (idx, ts) in timestamps.iter().enumerate() {
                let out_png =
                    frame_dir.join(format!("f_{}_{idx:04}.png", (ts * 100.0).round() as u64));
                if !out_png.exists() {
                    let vf = format!("{}scale='min(640,iw)':-2", vr_crop.unwrap_or(""));
                    let mut cmd = Command::new(ffmpeg_path);
                    cmd.args([
                        "-hide_banner",
                        "-y",
                        "-protocol_whitelist",
                        "file,pipe",
                        "-ss",
                        &format!("{ts:.3}"),
                        "-i",
                    ])
                    .arg(&src)
                    .args(["-frames:v", "1", "-vf", &vf])
                    .arg(&out_png);
                    apply_no_window(&mut cmd);
                    let _ = cmd.output();
                }
                if out_png.exists() {
                    frames.push(SampledFrame {
                        index: idx,
                        timestamp_secs: *ts,
                        path: out_png.to_string_lossy().to_string(),
                    });
                }
            }
        }
    }

    if !frames.is_empty() {
        if encrypt_caches {
            for frame in &mut frames {
                let path = Path::new(&frame.path);
                let dest = cache_subdir.join(path.file_name().ok_or("Missing frame name")?)
                    .with_extension(crate::cache_crypto::ENCRYPTED_EXT);
                let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                crate::cache_crypto::write_cache_file_atomic(&db.app_data_dir, &dest, &bytes, true)?;
                frame.path = dest.to_string_lossy().into_owned();
            }
            drop(staging);
        }
        let best_frame = select_best_sampled_frame(&frames, |p| {
            crate::cache_crypto::load_cached_image(&db.app_data_dir, p)
                .ok()
                .map(|img| crate::preview::score_thumbnail_image(&img).composite)
                .unwrap_or(-1.0)
        });

        if let Some(best) = best_frame {
            let thumb_path = if encrypt_caches {
                cache_subdir.join(format!("thumb.{}", crate::cache_crypto::ENCRYPTED_EXT))
            } else {
                cache_subdir.join("thumb.jpg")
            };
            if let Ok(img) = crate::cache_crypto::load_cached_image(&db.app_data_dir, Path::new(&best.path)) {
                let thumb_img = img.thumbnail(320, 180);
                if encrypt_caches {
                    let mut buf = Vec::new();
                    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 85);
                    enc.encode_image(&thumb_img.to_rgb8()).map_err(|e| e.to_string())?;
                    crate::cache_crypto::write_cache_file_atomic(&db.app_data_dir, &thumb_path, &buf, true)?;
                } else if let Err(e) = thumb_img.save(&thumb_path) {
                    eprintln!("[analysis] failed to save thumbnail {}: {e}", thumb_path.display());
                }
                // Also populate the shared poster cache through the single atomic publisher
                if media_type == "video" && cache_prefs.posters {
                    let preview_dir = db.app_data_dir.join("previews");
                    if let Ok(info) = crate::preview::publish_poster_image_with_crypto(
                        &preview_dir,
                        &src,
                        &img,
                        false,
                        encrypt_caches,
                    ) {
                        crate::cache::register_cache_entry(
                            db,
                            &info.cache_key,
                            crate::preview::poster_namespace(encrypt_caches),
                            &info.abs_path,
                            Some("file"),
                            Some(file_key),
                            info.size_bytes,
                        );
                    }
                }
            }
            if thumb_path.exists() {
                let conn = db.lock_conn()?;
                conn.execute(
                    "UPDATE media_files SET thumbnail_path = ?1, analysis_level = MAX(analysis_level, 2) WHERE file_key = ?2",
                    params![thumb_path.to_string_lossy().to_string(), file_key],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }

    // Adaptive second-pass refinement when initial frames show high motion/variance
    if let SamplingMode::Adaptive {
        initial_count: _,
        dense_count,
    } = mode
    {
        if frames.len() >= 2 && *dense_count > frames.len() {
            let mut high_diff = false;
            let mut prev: Option<Vec<u8>> = None;
            for f in &frames {
                if let Ok(im) = f.load(db) {
                    let g = im
                        .resize_exact(16, 16, image::imageops::FilterType::Triangle)
                        .to_luma8()
                        .into_raw();
                    if let Some(ref p) = prev {
                        let sad: f64 = g
                            .iter()
                            .zip(p.iter())
                            .map(|(&a, &b)| (a as i32 - b as i32).abs() as f64)
                            .sum::<f64>()
                            / 256.0;
                        if sad > 22.0 {
                            high_diff = true;
                            break;
                        }
                    }
                    prev = Some(g);
                }
            }
            if high_diff {
                drop(writer);
                return extract_sampled_frames(
                    db,
                    ffmpeg_path,
                    file_key,
                    &SamplingMode::Percentage {
                        count: *dense_count,
                    },
                );
            }
        }
    }

    if cache_enabled {
        save_sampled_frames_cache(db, file_key, &algo_key, &sampling_key, &frames)?;
    }
    Ok(frames)
}

fn save_sampled_frames_cache(
    db: &Database,
    file_key: &str,
    algo_key: &str,
    sampling_key: &str,
    frames: &[SampledFrame],
) -> Result<(), String> {
    let json = serde_json::to_string(frames).map_err(|e| e.to_string())?;
    let conn = db.lock_conn()?;
    conn.execute(
        "INSERT INTO analysis_results (
            id, file_key, analysis_type, algo_version, model_version, sampling_config, result_json, created_at
         ) VALUES (?1, ?2, 'sampled_frames', ?3, NULL, ?4, ?5, ?6)
         ON CONFLICT(file_key, analysis_type, algo_version) DO UPDATE SET
            sampling_config = excluded.sampling_config,
            result_json = excluded.result_json,
            created_at = excluded.created_at",
        params![
            Uuid::new_v4().to_string(),
            file_key,
            algo_key,
            sampling_key,
            json,
            Utc::now().timestamp()
        ],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    for f in frames {
        let p = Path::new(&f.path);
        if let Ok(meta) = std::fs::metadata(p) {
            let cache_key = format!("analysis_frame:{file_key}:{algo_key}:{}", f.index);
            crate::cache::register_cache_entry(
                db,
                &cache_key,
                if crate::cache_crypto::is_encrypted_path(p) { "analysis_frames_enc" } else { "analysis_frames" },
                p,
                Some("file"),
                Some(file_key),
                meta.len(),
            );
        }
    }
    Ok(())
}

fn compute_timestamps(dur: f64, mode: &SamplingMode) -> Vec<f64> {
    match mode {
        SamplingMode::FixedInterval { interval_secs } => {
            let step = interval_secs.max(0.5);
            let mut out = Vec::new();
            let mut t = 0.0;
            while t < dur && out.len() < 120 {
                out.push(t);
                t += step;
            }
            if out.is_empty() {
                out.push(0.0);
            }
            out
        }
        SamplingMode::Percentage { count } => {
            let n = (*count).clamp(1, 64);
            (0..n)
                .map(|i| {
                    let frac = (i as f64 + 0.5) / (n as f64);
                    (dur * frac).clamp(0.0, (dur - 0.05).max(0.0))
                })
                .collect()
        }
        SamplingMode::Adaptive { initial_count, .. } => {
            let n = (*initial_count).clamp(2, 64);
            (0..n)
                .map(|i| {
                    let frac = (i as f64 + 0.5) / (n as f64);
                    (dur * frac).clamp(0.0, (dur - 0.05).max(0.0))
                })
                .collect()
        }
        _ => vec![0.0],
    }
}

/// Detect black frames and frozen segments using shared sampled frames.
pub fn detect_black_and_frozen_frames(
    db: &Database,
    ffmpeg_path: &Path,
    file_key: &str,
) -> Result<BlackFrozenReport, String> {
    let frames = extract_sampled_frames(
        db,
        ffmpeg_path,
        file_key,
        &SamplingMode::Percentage { count: 10 },
    )?;
    let mut black_ts = Vec::new();
    let mut frozen_intervals = Vec::new();
    let mut prev_luma: Option<(f64, Vec<u8>)> = None;

    for f in &frames {
        let Ok(img) = f.load(db) else {
            continue;
        };
        let small = img
            .resize_exact(32, 32, image::imageops::FilterType::Triangle)
            .to_luma8();
        let bytes = small.into_raw();
        let mean = bytes.iter().map(|&b| b as f64).sum::<f64>() / (bytes.len().max(1) as f64);
        if mean < 18.0 {
            black_ts.push(f.timestamp_secs);
        }
        if let Some((pt, ref pbytes)) = prev_luma {
            let sad: f64 = bytes
                .iter()
                .zip(pbytes.iter())
                .map(|(&a, &b)| (a as i32 - b as i32).abs() as f64)
                .sum::<f64>()
                / (bytes.len().max(1) as f64);
            if sad < 1.5 {
                frozen_intervals.push((pt, f.timestamp_secs));
            }
        }
        prev_luma = Some((f.timestamp_secs, bytes));
    }

    let black_ratio = if frames.is_empty() {
        0.0
    } else {
        black_ts.len() as f64 / frames.len() as f64
    };
    let report = BlackFrozenReport {
        file_key: file_key.to_string(),
        sampled_frames: frames.len(),
        is_mostly_black: black_ratio >= 0.75,
        has_frozen_segments: !frozen_intervals.is_empty(),
        black_frame_timestamps: black_ts,
        frozen_intervals,
        black_ratio,
    };

    let conn = db.lock_conn()?;
    conn.execute(
        "INSERT INTO analysis_results (
            id, file_key, analysis_type, algo_version, result_json, created_at
         ) VALUES (?1, ?2, 'black_frozen', 'bf_v1', ?3, ?4)
         ON CONFLICT(file_key, analysis_type, algo_version) DO UPDATE SET
            result_json = excluded.result_json, created_at = excluded.created_at",
        params![
            Uuid::new_v4().to_string(),
            file_key,
            serde_json::to_string(&report).unwrap_or_default(),
            Utc::now().timestamp()
        ],
    )
    .map_err(|e| e.to_string())?;

    Ok(report)
}

pub fn apply_no_window(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

/// Score each sampled frame once and return the highest-scoring frame (falling back to the first).
fn select_best_sampled_frame<'a>(
    frames: &'a [SampledFrame],
    mut score_fn: impl FnMut(&Path) -> f64,
) -> Option<&'a SampledFrame> {
    let mut best: Option<(&'a SampledFrame, f64)> = None;
    for frame in frames {
        let score = score_fn(Path::new(&frame.path));
        match best {
            Some((_, best_score)) if score.total_cmp(&best_score).is_le() => {}
            _ => best = Some((frame, score)),
        }
    }
    best.map(|(f, _)| f).or_else(|| frames.first())
}

/// Utility to get image dimensions cleanly
pub fn image_dimensions(img: &DynamicImage) -> (u32, u32) {
    img.dimensions()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TolerantDecodeSafety {
    LikelySafe,
    Caution,
    UnlikelyToHelp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TolerantDecodeAdvice {
    pub safety: TolerantDecodeSafety,
    pub headline: String,
    pub reason: String,
}

fn parse_last_ffmpeg_timestamp_secs(text: &str) -> Option<f64> {
    let mut last: Option<f64> = None;
    let mut rest = text;
    while let Some(idx) = rest.find("time=") {
        let after = &rest[idx + 5..];
        let token: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == ':' || *c == '.')
            .collect();
        let mut parts = token.split(':');
        if let (Some(h), Some(m), Some(s)) = (parts.next(), parts.next(), parts.next()) {
            if parts.next().is_none() {
                if let (Ok(hv), Ok(mv), Ok(sv)) = (h.parse::<f64>(), m.parse::<f64>(), s.parse::<f64>()) {
                    last = Some(hv * 3600.0 + mv * 60.0 + sv);
                }
            }
        }
        rest = after;
    }
    last
}

fn is_decode_error_line(line_lower: &str) -> bool {
    line_lower.contains("invalid nal unit")
        || line_lower.contains("error splitting the input into nal units")
        || line_lower.contains("missing picture in access unit")
        || line_lower.contains("invalid data found when processing input")
        || line_lower.contains("error while decoding stream")
        || line_lower.contains("error submitting packet to decoder")
        || line_lower.contains("error processing packet in decoder")
        || line_lower.contains("corrupt decoded frame")
        || line_lower.contains("packet corrupt")
        || line_lower.contains("decode_slice_header error")
        || line_lower.contains("concealing ")
        || line_lower.contains("cabac decode")
}

/// Inspects FFmpeg error/diagnostic logs to estimate whether retrying with
/// tolerant decoding (omitting `-xerror` and adding `-err_detect ignore_err
/// -fflags +discardcorrupt+genpts`) is likely safe, risky, or unlikely to help.
pub fn assess_tolerant_decode_from_logs(
    error_message: Option<&str>,
    diagnostics: Option<&str>,
    command: Option<&str>,
    duration_secs: Option<f64>,
) -> Option<TolerantDecodeAdvice> {
    let combined = format!(
        "{}\n{}",
        error_message.unwrap_or(""),
        diagnostics.unwrap_or("")
    );
    let combined = combined.trim();
    if combined.is_empty() {
        return None;
    }

    let lower = combined.to_ascii_lowercase();
    let cmd_lower = command.unwrap_or("").to_ascii_lowercase();
    let used_xerror = cmd_lower.contains("-xerror")
        || lower.contains("terminating thread with return code");

    let has_leading_nal_or_packet_error = lower.contains("invalid nal unit")
        || lower.contains("error splitting the input into nal units")
        || lower.contains("missing picture in access unit");
    let has_any_decode_error = has_leading_nal_or_packet_error
        || lower.contains("invalid data found when processing input")
        || lower.contains("error while decoding stream")
        || lower.contains("error submitting packet to decoder")
        || lower.contains("error processing packet in decoder")
        || lower.contains("corrupt decoded frame")
        || lower.contains("packet corrupt")
        || lower.contains("decode_slice_header error")
        || lower.contains("concealing ");

    let has_non_decode_hard_error = lower.contains("no space left on device")
        || lower.contains("permission denied")
        || lower.contains("unknown encoder")
        || lower.contains("invalid pixel format")
        || lower.contains("unsupported pixel format")
        || lower.contains("not divisible by 2")
        || lower.contains("could not find tag for codec")
        || lower.contains("muxer does not support")
        || lower.contains("cannot allocate memory")
        || lower.contains("out of memory")
        || lower.contains("no such file or directory");

    if has_non_decode_hard_error && !has_any_decode_error {
        return Some(TolerantDecodeAdvice {
            safety: TolerantDecodeSafety::UnlikelyToHelp,
            headline: "Tolerant decode unlikely to help".to_string(),
            reason: "Failure looks like an encoder, container, disk, or file-access error rather than a corrupt input packet.".to_string(),
        });
    }

    let frame_zero_abort = lower.contains("could not open encoder before eof")
        || lower.contains("nothing was written into output file")
        || lower.contains("frame=    0 ")
        || lower.contains("frame= 0 ")
        || lower.contains("frame=0 ");
    let probed_valid_video = (lower.contains("input #0") && lower.contains("stream #0:"))
        || lower.contains("missing reference picture")
        || lower.contains("duration:");

    if frame_zero_abort && has_any_decode_error && probed_valid_video {
        return Some(TolerantDecodeAdvice {
            safety: TolerantDecodeSafety::LikelySafe,
            headline: "Likely safe to retry tolerant".to_string(),
            reason: if has_leading_nal_or_packet_error {
                "Strict -xerror aborted at frame 0 on corrupt leading NAL packets before encoding started, while FFmpeg still probed valid video afterward. Tolerant decode skips the damaged start (typically <1–2s).".to_string()
            } else {
                "Strict -xerror aborted at frame 0 on a corrupt leading packet while FFmpeg still probed a valid stream afterward. Tolerant decode skips the damaged opening packets.".to_string()
            },
        });
    }

    let has_timestamp_quirk = lower.contains("non-monotonous dts")
        || lower.contains("dts out of order")
        || lower.contains("invalid dts")
        || lower.contains("invalid pts")
        || lower.contains("moov atom");
    if has_timestamp_quirk && !has_any_decode_error {
        return Some(TolerantDecodeAdvice {
            safety: TolerantDecodeSafety::LikelySafe,
            headline: "Likely safe to retry tolerant".to_string(),
            reason: "Strict -xerror stopped on container/timestamp quirks rather than unreadable video frames. Tolerant decode ignores strict error flags and regenerates timestamps (+genpts).".to_string(),
        });
    }

    if let (Some(last_ts), Some(dur)) = (parse_last_ffmpeg_timestamp_secs(combined), duration_secs) {
        if dur > 10.0
            && (dur - last_ts <= 5.0 || last_ts / dur >= 0.98)
            && (has_any_decode_error || lower.contains("end of file") || lower.contains("truncated"))
        {
            return Some(TolerantDecodeAdvice {
                safety: TolerantDecodeSafety::LikelySafe,
                headline: "Likely safe to retry tolerant".to_string(),
                reason: "Strict -xerror failed near the very end of the file (likely a truncated final GOP at EOF). Tolerant decode preserves the video and only trims the damaged tail.".to_string(),
            });
        }
    }

    if has_any_decode_error {
        let encode_portion = lower
            .find("press [q] to stop")
            .map(|i| &lower[i..])
            .unwrap_or(&lower);
        let mut decode_error_count = 0usize;
        let mut has_video_dec_err = false;
        let mut has_audio_dec_err = false;
        for line in encode_portion.lines() {
            if is_decode_error_line(line) {
                decode_error_count += 1;
                if ["[h264", "[hevc", "[vp9", "[av1", "[mpeg2video", "[mpeg4", "[vc1", "[dec:h264", "[dec:hevc", "[vist#"]
                    .iter()
                    .any(|p| line.contains(p))
                {
                    has_video_dec_err = true;
                }
                if ["[aac", "[mp3", "[ac3", "[eac3", "[opus", "[flac", "[vorbis", "[dts", "[aist#"]
                    .iter()
                    .any(|p| line.contains(p))
                {
                    has_audio_dec_err = true;
                }
            }
        }

        if has_audio_dec_err && !has_video_dec_err {
            return Some(TolerantDecodeAdvice {
                safety: TolerantDecodeSafety::LikelySafe,
                headline: "Likely safe to retry tolerant".to_string(),
                reason: "Strict -xerror aborted on an isolated audio packet decode error. Tolerant decode skips the damaged audio frame(s); spot-check A/V sync after encoding.".to_string(),
            });
        }

        if decode_error_count <= 5 {
            return Some(TolerantDecodeAdvice {
                safety: TolerantDecodeSafety::LikelySafe,
                headline: "Likely safe to retry tolerant".to_string(),
                reason: if used_xerror {
                    "Strict -xerror stopped immediately on an isolated corrupt packet. Tolerant decode skips damaged packet(s) and continues — spot-check duration and A/V sync before replacing.".to_string()
                } else {
                    "Only isolated packet decode errors were logged. Tolerant decode skips damaged packet(s) — spot-check duration and A/V sync before replacing.".to_string()
                },
            });
        }

        return Some(TolerantDecodeAdvice {
            safety: TolerantDecodeSafety::Caution,
            headline: "Tolerant decode may drop segments".to_string(),
            reason: format!(
                "Logged {decode_error_count} packet decode errors during encoding. Tolerant decode may recover the file, but could skip noticeable segments or shift A/V sync — inspect the output before replacing."
            ),
        });
    }

    None
}

#[cfg(test)]
mod analysis_tests {
    use super::*;

    #[test]
    fn encrypted_samples_survive_reopening_migration_and_offline_source() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let source = dir.path().join("input.png");
        image::DynamicImage::new_rgb8(64, 48).save(&source).unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute_batch("INSERT INTO media_assets(asset_id,media_type,created_at,updated_at)
                VALUES('a','image',0,0);
                INSERT INTO media_files(file_key,asset_id,volume_id,os_file_id,size_bytes,mtime_ns,head_hash,last_seen_at,created_at,updated_at)
                VALUES('f','a','vol','id',1,1,'hash',1,0,0);").unwrap();
            conn.execute("INSERT INTO file_locations(location_id,file_key,path,filename,parent_dir,first_seen_at,last_seen_at)
                VALUES('loc','f',?1,'input.png','.',0,0)",[source.to_string_lossy().as_ref()]).unwrap();
        }
        let mode = SamplingMode::default();
        let ffmpeg = Path::new("unused");
        crate::cache_crypto::get_or_create_cache_key(dir.path()).unwrap();
        let mut prefs = crate::cache::CachePreferences::default();
        prefs.encrypt_image_caches = true;
        crate::cache::save_cache_preferences(&db, &prefs).unwrap();
        let frames = extract_sampled_frames(&db, ffmpeg, "f", &mode).unwrap();
        assert!(frames[0].path.ends_with(".msenc"));
        assert!(!Path::new(&frames[0].path).with_extension("png").exists());
        let dims = frames[0].load(&db).unwrap().dimensions();
        std::fs::rename(&source, dir.path().join("offline.png")).unwrap();
        prefs.encrypt_image_caches = false;
        crate::cache::save_cache_preferences(&db, &prefs).unwrap();
        crate::cache_crypto::migrate_image_caches(&db, false, None, |_,_|{}).unwrap();
        assert_eq!(frames[0].load(&db).unwrap().dimensions(), dims);
        let recovered = extract_sampled_frames(&db, ffmpeg, "f", &mode).unwrap();
        assert!(recovered[0].path.ends_with(".png"));
        assert_eq!(recovered[0].load(&db).unwrap().dimensions(), dims);
    }

    #[test]
    fn select_best_sampled_frame_scores_each_frame_once() {
        let frames = vec![
            SampledFrame {
                index: 0,
                timestamp_secs: 1.0,
                path: "f0.png".into(),
            },
            SampledFrame {
                index: 1,
                timestamp_secs: 2.0,
                path: "f1.png".into(),
            },
            SampledFrame {
                index: 2,
                timestamp_secs: 3.0,
                path: "f2.png".into(),
            },
            SampledFrame {
                index: 3,
                timestamp_secs: 4.0,
                path: "f3.png".into(),
            },
        ];
        let mut call_count = 0usize;
        let best = select_best_sampled_frame(&frames, |p| {
            call_count += 1;
            match p.to_str().unwrap_or_default() {
                "f0.png" => 10.0,
                "f1.png" => 42.5,
                "f2.png" => 20.0,
                "f3.png" => 42.5,
                _ => -1.0,
            }
        });
        assert_eq!(call_count, frames.len());
        assert_eq!(best.map(|f| f.index), Some(1));
    }

    #[test]
    fn tolerant_decode_advice_detects_leading_nal_frame_zero_abort() {
        let err = "[vost#0:0/libsvtav1] Could not open encoder before EOF | Nothing was written into output file";
        let diag = "[h264 @ 0x1] Invalid NAL unit size (0 > 7418).\nInput #0, mov,mp4, from 'a.mp4':\n  Duration: 00:29:09.42\n  Stream #0:0: Video: h264\nPress [q] to stop\n[h264 @ 0x2] Invalid NAL unit size (0 > 2246).\n[vist#0:0/h264] Decoding error: Invalid data found when processing input\nframe=    0 fps=0.0";
        let adv = assess_tolerant_decode_from_logs(Some(err), Some(diag), Some("ffmpeg -xerror -i a.mp4"), Some(1749.42))
            .expect("should produce advice");
        assert_eq!(adv.safety, TolerantDecodeSafety::LikelySafe);
        assert!(adv.reason.contains("corrupt leading NAL"));
    }

    #[test]
    fn tolerant_decode_advice_flags_non_decode_disk_error() {
        let adv = assess_tolerant_decode_from_logs(
            Some("No space left on device"),
            Some("av_interleaved_write_frame(): No space left on device"),
            Some("ffmpeg -xerror -i a.mp4"),
            Some(60.0),
        )
        .expect("should produce advice");
        assert_eq!(adv.safety, TolerantDecodeSafety::UnlikelyToHelp);
    }
}
