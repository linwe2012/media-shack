use super::downloads::*;
use super::vision::{
    active_visual_tag_vocabulary, is_text_model_ready, is_vision_model_ready, vision_model_path,
    vision_text_model_path, vision_tokenizer_path, RUST_NEURAL_VISION_MODEL_VERSION,
};
use super::{file_identity_for_cache, OcrDetectionRecord};
use crate::analysis::{apply_no_window, extract_sampled_frames, SamplingMode};
use crate::catalog::to_long_fs_path;
use crate::db::Database;
use crate::organize::{assign_tag_tx, create_or_get_tag_id_locked};
use chrono::Utc;
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use uuid::Uuid;

// ============================================================================
// 9. Local Chinese/English OCR & Watermark vs Subtitle Detection
// ============================================================================

/// Strip HTML tags (`<font ...>`, `</font>`, `<i>`), ASS override tags (`{\an7}`, `{\pos(...)}`),
/// and decode common HTML entities into clean plain text.
pub fn strip_subtitle_markup(raw: &str) -> String {
    static RE_ASS: OnceLock<Regex> = OnceLock::new();
    static RE_HTML: OnceLock<Regex> = OnceLock::new();
    let re_ass = RE_ASS.get_or_init(|| Regex::new(r"\{\\[^}]*\}").expect("valid ASS regex"));
    let re_html = RE_HTML.get_or_init(|| Regex::new(r"<[^>]+>").expect("valid HTML regex"));

    let no_ass = re_ass.replace_all(raw, " ");
    let no_html = re_html.replace_all(&no_ass, " ");
    let decoded = no_html
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace('\u{3000}', " ");

    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn normalize_ocr_text(raw: &str, creator_aliases: &HashMap<String, String>) -> String {
    let cleaned = strip_subtitle_markup(raw);
    let lower = cleaned.to_ascii_lowercase();
    for (alias, canonical) in creator_aliases {
        if lower == alias.to_ascii_lowercase() || lower.contains(&alias.to_ascii_lowercase()) {
            return canonical.clone();
        }
    }
    cleaned
}

pub fn get_creator_aliases(db: &Database) -> Result<HashMap<String, String>, String> {
    Ok(db
        .get_setting::<HashMap<String, String>>("creator_aliases")?
        .unwrap_or_default())
}

pub fn save_creator_alias(db: &Database, alias: &str, canonical: &str) -> Result<(), String> {
    let mut map = get_creator_aliases(db)?;
    map.insert(alias.trim().to_string(), canonical.trim().to_string());
    db.set_setting("creator_aliases", &map)
}

pub const OCR_MODE_AUTO: &str = "auto";
pub const OCR_MODE_RUST_AI: &str = "rust_ai";
pub const OCR_MODE_HEURISTIC_ONLY: &str = "heuristic_only";

const PPOCRV6_DET_REPO: &str = "PaddlePaddle/PP-OCRv6_small_det_onnx";
const PPOCRV6_REC_REPO: &str = "PaddlePaddle/PP-OCRv6_small_rec_onnx";
const PPOCRV6_MODEL_SPECS: &[(&str, &str, &str)] = &[
    (
        "small_det/inference.onnx",
        PPOCRV6_DET_REPO,
        "inference.onnx",
    ),
    ("small_det/inference.yml", PPOCRV6_DET_REPO, "inference.yml"),
    (
        "small_rec/inference.onnx",
        PPOCRV6_REC_REPO,
        "inference.onnx",
    ),
    ("small_rec/inference.yml", PPOCRV6_REC_REPO, "inference.yml"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrEngineStatus {
    pub mode: String,                // auto | rust_ai | heuristic_only
    pub active_engine: String,       // rust_ai | heuristic_only
    pub active_engine_label: String, // Human-readable label
    pub rust_models_ready: bool,
    pub rust_models_dir: String,
    pub rust_models_bytes: u64,
}

type CachedOcrEngine = Mutex<Option<(PathBuf, Arc<pure_onnx_ocr::OcrEngine>)>>;

pub(super) static RUST_OCR_ENGINE: OnceLock<CachedOcrEngine> = OnceLock::new();

pub fn ppocrv6_models_dir(db: &Database) -> PathBuf {
    db.app_data_dir.join("models").join("ppocrv6")
}

pub fn are_ppocrv6_models_ready(models_dir: &Path) -> bool {
    PPOCRV6_MODEL_SPECS.iter().all(|(rel, _, _)| {
        let p = models_dir.join(rel);
        std::fs::metadata(&p)
            .map(|m| m.is_file() && m.len() > 100)
            .unwrap_or(false)
    })
}

pub fn ppocrv6_models_size_bytes(models_dir: &Path) -> u64 {
    PPOCRV6_MODEL_SPECS
        .iter()
        .filter_map(|(rel, _, _)| std::fs::metadata(models_dir.join(rel)).ok())
        .map(|m| m.len())
        .sum()
}

pub fn get_ocr_engine_mode(db: &Database) -> Result<String, String> {
    let raw = db
        .get_setting::<String>("ocr_engine_mode")?
        .unwrap_or_else(|| OCR_MODE_AUTO.to_string());
    match raw.as_str() {
        OCR_MODE_AUTO | OCR_MODE_RUST_AI | OCR_MODE_HEURISTIC_ONLY => {
            Ok(raw)
        }
        _ => Ok(OCR_MODE_AUTO.to_string()),
    }
}

pub fn set_ocr_engine_mode(db: &Database, mode: &str) -> Result<OcrEngineStatus, String> {
    let normalized = match mode.trim() {
        OCR_MODE_AUTO => OCR_MODE_AUTO,
        OCR_MODE_RUST_AI => OCR_MODE_RUST_AI,
        OCR_MODE_HEURISTIC_ONLY => OCR_MODE_HEURISTIC_ONLY,
        other => return Err(format!("Unsupported OCR engine mode: {other}")),
    };
    db.set_setting("ocr_engine_mode", &normalized.to_string())?;
    get_ocr_engine_status(db)
}

pub fn get_ocr_engine_status(db: &Database) -> Result<OcrEngineStatus, String> {
    let mode = get_ocr_engine_mode(db)?;
    let models_dir = ppocrv6_models_dir(db);
    let rust_ready = are_ppocrv6_models_ready(&models_dir);
    let rust_bytes = ppocrv6_models_size_bytes(&models_dir);

    let (active_engine, active_engine_label) = match mode.as_str() {
        OCR_MODE_HEURISTIC_ONLY => (
            OCR_MODE_HEURISTIC_ONLY.to_string(),
            "Heuristic Only".to_string(),
        ),
        OCR_MODE_RUST_AI => {
            if rust_ready {
                (
                    OCR_MODE_RUST_AI.to_string(),
                    "Rust AI (PP-OCRv6)".to_string(),
                )
            } else {
                (
                    OCR_MODE_HEURISTIC_ONLY.to_string(),
                    "Download AI models to use AI".to_string(),
                )
            }
        }
        _ => {
            if rust_ready {
                (
                    OCR_MODE_RUST_AI.to_string(),
                    "Rust AI (PP-OCRv6)".to_string(),
                )
            } else {
                (
                    OCR_MODE_HEURISTIC_ONLY.to_string(),
                    "Download AI models to use AI".to_string(),
                )
            }
        }
    };

    Ok(OcrEngineStatus {
        mode,
        active_engine,
        active_engine_label,
        rust_models_ready: rust_ready,
        rust_models_dir: models_dir.to_string_lossy().to_string(),
        rust_models_bytes: rust_bytes,
    })
}

pub fn download_ppocrv6_models(db: &Database) -> Result<OcrEngineStatus, String> {
    download_ppocrv6_models_with_progress(db, None)
}

pub fn download_ppocrv6_models_with_progress(
    db: &Database,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<OcrEngineStatus, String> {
    let models_dir = ppocrv6_models_dir(db);
    let total_files = PPOCRV6_MODEL_SPECS.len();
    let res = (|| -> Result<(), String> {
        for (idx, (rel, repo, filename)) in PPOCRV6_MODEL_SPECS.iter().enumerate() {
            let dest = models_dir.join(rel);
            if std::fs::metadata(&dest)
                .map(|m| m.is_file() && m.len() > 100)
                .unwrap_or(false)
            {
                continue;
            }
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create OCR model directory: {e}"))?;
            }
            let url = format!("https://huggingface.co/{repo}/resolve/main/{filename}");
            download_url_with_progress(
                "ocr",
                &url,
                &dest,
                101,
                rel,
                idx + 1,
                total_files,
                120,
                on_progress,
            )?;
        }
        Ok(())
    })();
    clear_model_download_progress("ocr", on_progress);
    res?;

    if let Some(lock) = RUST_OCR_ENGINE.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }

    get_ocr_engine_status(db)
}

fn get_or_init_rust_ocr_engine(models_dir: &Path) -> Result<Arc<pure_onnx_ocr::OcrEngine>, String> {
    let lock = RUST_OCR_ENGINE.get_or_init(|| Mutex::new(None));
    {
        let guard = lock
            .lock()
            .map_err(|e| format!("OCR engine lock poisoned: {e}"))?;
        if let Some((ref cached_dir, ref engine)) = *guard {
            if cached_dir == models_dir {
                return Ok(Arc::clone(engine));
            }
        }
    }
    let det_dir = models_dir.join("small_det");
    let rec_dir = models_dir.join("small_rec");
    let engine = pure_onnx_ocr::OcrEngineBuilder::new()
        .det_model_dir(&det_dir)
        .rec_model_dir(&rec_dir)
        .build()
        .map_err(|e| format!("Failed to initialize native Rust AI OCR engine: {e}"))?;
    let arc = Arc::new(engine);
    let mut guard = lock
        .lock()
        .map_err(|e| format!("OCR engine lock poisoned: {e}"))?;
    *guard = Some((models_dir.to_path_buf(), Arc::clone(&arc)));
    Ok(arc)
}

fn run_rust_ai_ocr_on_frames(
    models_dir: &Path,
    db: &Database,
    frames: &[crate::analysis::SampledFrame],
) -> Result<Vec<(usize, String, f64, serde_json::Value)>, String> {
    if frames.is_empty() {
        return Ok(Vec::new());
    }
    let engine = get_or_init_rust_ocr_engine(models_dir)?;
    // Pass decoded images in memory; the path API cannot open encrypted samples.
    let mut results = Vec::with_capacity(frames.len());
    for batch in frames.chunks(4) {
        let images = batch.iter().map(|frame| frame.load(db)).collect::<Result<Vec<_>,_>>()?;
        results.extend(engine.run_many_from_images(&images));
    }
    let mut out = Vec::new();
    for (frame_idx, res) in results.into_iter().enumerate() {
        if let Ok(regions) = res {
            for region in regions {
                let text = strip_subtitle_markup(&region.text);
                let conf = f64::from(region.confidence);
                if !text.is_empty() && conf >= 0.45 {
                    out.push((
                        frame_idx,
                        text,
                        conf,
                        serde_json::json!({
                            "engine": "ppocrv6_rust",
                            "box": format!("{:?}", region.bounding_box),
                        }),
                    ));
                }
            }
        }
    }
    Ok(out)
}



pub fn ocr_cache_signature(db: &Database) -> String {
    let status = get_ocr_engine_status(db).ok();
    let active = status
        .as_ref()
        .map(|s| s.active_engine.as_str())
        .unwrap_or(OCR_MODE_HEURISTIC_ONLY);
    let mut aliases: Vec<(String, String)> = get_creator_aliases(db)
        .unwrap_or_default()
        .into_iter()
        .collect();
    aliases.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"ocr_v1:");
    hasher.update(active.as_bytes());
    for (k, v) in aliases {
        hasher.update(b"|");
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
    }
    format!("ocr_v1:{active}:{}", &hasher.finalize().to_hex()[..16])
}

pub fn visual_tags_cache_signature(db: &Database, max_tags: usize) -> String {
    let mut vocab = active_visual_tag_vocabulary(db);
    vocab.sort();
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"vis_v1:");
    hasher.update(RUST_NEURAL_VISION_MODEL_VERSION.as_bytes());
    hasher.update(format!(":{max_tags}:").as_bytes());
    for term in vocab {
        hasher.update(term.as_bytes());
        hasher.update(b"\n");
    }
    format!("vis_v1:{}", &hasher.finalize().to_hex()[..16])
}

/// Returns true when both OCR and (if SigLIP 2 models are ready) visual tag extraction
/// are already cached in SQLite for this file's current size/mtime and engine/vocab config.
pub fn is_file_ai_extraction_cached(db: &Database, file_key: &str, max_tags: usize) -> bool {
    let Some((size_bytes, mtime_ns)) = file_identity_for_cache(db, file_key) else {
        return false;
    };
    let ocr_sig = ocr_cache_signature(db);
    let ocr_ok = db
        .is_ai_extraction_cached(file_key, "ocr", &ocr_sig, size_bytes, mtime_ns)
        .ok()
        .flatten()
        .is_some();
    if !ocr_ok {
        return false;
    }
    let vision_ready = is_vision_model_ready(&vision_model_path(db))
        && is_text_model_ready(&vision_text_model_path(db), &vision_tokenizer_path(db));
    if !vision_ready {
        return true;
    }
    let vis_sig = visual_tags_cache_signature(db, max_tags);
    db.is_ai_extraction_cached(file_key, "visual_tags", &vis_sig, size_bytes, mtime_ns)
        .ok()
        .flatten()
        .is_some()
}

pub fn list_ocr_detections_for_file(
    db: &Database,
    file_key: &str,
) -> Result<Vec<OcrDetectionRecord>, String> {
    list_ocr_detections_for_keys(db, &[file_key])
}

pub fn run_ocr_and_watermark_analysis(
    db: &Database,
    ffmpeg_path: &Path,
    file_key: &str,
) -> Result<Vec<OcrDetectionRecord>, String> {
    let cache_id = file_identity_for_cache(db, file_key);
    let cache_sig = ocr_cache_signature(db);
    if let Some((size_bytes, mtime_ns)) = cache_id {
        if db
            .is_ai_extraction_cached(file_key, "ocr", &cache_sig, size_bytes, mtime_ns)
            .ok()
            .flatten()
            .is_some()
        {
            return list_ocr_detections_for_file(db, file_key);
        }
    }

    let frames = extract_sampled_frames(
        db,
        ffmpeg_path,
        file_key,
        &SamplingMode::Percentage { count: 8 },
    )?;
    let (file_path, media_type): (String, String) = {
        let conn = db.lock_conn()?;
        conn.query_row(
            "SELECT fl.path, ma.media_type FROM media_files mf
             JOIN media_assets ma ON ma.asset_id = mf.asset_id
             JOIN file_locations fl ON fl.file_key = mf.file_key AND fl.is_current = 1
             WHERE mf.file_key = ?1 LIMIT 1",
            params![file_key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?
    };

    let aliases = get_creator_aliases(db)?;
    let mut raw_hits: Vec<(String, f64, serde_json::Value, f64, String)> = Vec::new();

    let mode = get_ocr_engine_mode(db)?;
    let models_dir = ppocrv6_models_dir(db);
    // 1. Native cross-platform Rust AI OCR (PP-OCRv6 via pure-onnx-ocr)
    if mode == OCR_MODE_RUST_AI || mode == OCR_MODE_AUTO {
        let mut ready = are_ppocrv6_models_ready(&models_dir);
        if !ready {
            match download_ppocrv6_models(db) {
                Ok(status) => ready = status.rust_models_ready,
                Err(err) => {
                    if mode == OCR_MODE_RUST_AI {
                        return Err(format!("Rust AI OCR models could not be downloaded: {err}"));
                    }
                }
            }
        }
        if ready {
            match run_rust_ai_ocr_on_frames(&models_dir, db, &frames) {
                Ok(dets) => {
                    for (frame_idx, text, conf, bbox) in dets {
                        let ts = frames
                            .get(frame_idx)
                            .map(|f| f.timestamp_secs)
                            .unwrap_or(0.0);
                        raw_hits.push((text, conf, bbox, ts, "ocr".to_string()));
                    }
                }
                Err(err) => {
                    if mode == OCR_MODE_RUST_AI {
                        return Err(err);
                    }
                }
            }
        }
    }

    // 2. Embedded text/subtitle lines via FFmpeg if present (stripped of HTML/ASS markup)
    if media_type == "video" {
        if let Some(subs) = extract_embedded_subtitle_samples(ffmpeg_path, Path::new(&file_path)) {
            for (ts, line) in subs {
                raw_hits.push((
                    line,
                    0.92,
                    serde_json::json!({"region": "bottom_subtitle"}),
                    ts,
                    "subtitle".to_string(),
                ));
            }
        }
    }

    // 3. Pure-Rust spatial-temporal persistent watermark / overlay detector across sampled frames
    if frames.len() >= 3 {
        if let Some((region_label, bbox, persistence)) = detect_persistent_corner_overlay(db, &frames) {
            raw_hits.push((
                format!("[persistent_overlay:{region_label}]"),
                persistence,
                bbox,
                frames[0].timestamp_secs,
                "watermark_region".to_string(),
            ));
        }
    }

    // Aggregate frequency & spatial consistency across frames
    let mut grouped: HashMap<String, (String, f64, f64, serde_json::Value, i32, bool)> =
        HashMap::new();
    for (raw, conf, bbox, ts, hint) in raw_hits {
        let norm = normalize_ocr_text(&raw, &aliases);
        if norm.is_empty() {
            continue;
        }
        let is_sub_hint = hint == "subtitle";
        let entry =
            grouped
                .entry(norm.clone())
                .or_insert((raw.clone(), conf, ts, bbox, 0, is_sub_hint));
        entry.4 += 1;
        if conf > entry.1 {
            entry.1 = conf;
        }
    }

    let frame_total = frames.len().max(1) as f64;
    let now = Utc::now().timestamp();
    let mut out = Vec::new();
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM ocr_detections WHERE file_key = ?1 AND review_status = 'pending'",
        params![file_key],
    )
    .map_err(|e| e.to_string())?;

    for (norm, (raw, conf, ts, bbox, freq, is_sub_hint)) in grouped {
        let ratio = (freq as f64) / frame_total;
        let classification = if is_sub_hint
            || (freq == 1 && frames.len() > 3 && !raw.starts_with("[persistent_overlay"))
        {
            "subtitle"
        } else if raw.starts_with("[persistent_overlay") || (ratio >= 0.45 && freq >= 2) {
            "watermark"
        } else if norm
            .chars()
            .all(|c| c.is_ascii_digit() || c == '-' || c == ':' || c == '/')
            && norm.len() >= 6
        {
            "date"
        } else {
            "unknown"
        };

        // Never fabricate creator names when no reliable evidence exists
        let suggested_creator_tag = creator_suggestion(classification, &raw, conf, &norm);

        let id = Uuid::new_v4().to_string();
        let bbox_s = bbox.to_string();
        tx.execute(
            "INSERT INTO ocr_detections (
                id, file_key, raw_text, normalized_text, confidence, timestamp_secs,
                bbox_json, frequency, classification, review_status, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10)",
            params![
                id,
                file_key,
                raw,
                norm,
                conf,
                ts,
                bbox_s,
                freq,
                classification,
                now
            ],
        )
        .map_err(|e| e.to_string())?;

        out.push(OcrDetectionRecord {
            id,
            file_key: file_key.to_string(),
            path: file_path.clone(),
            raw_text: raw,
            normalized_text: norm,
            confidence: conf,
            timestamp_secs: ts,
            bbox_json: bbox_s,
            frequency: freq,
            classification: classification.to_string(),
            review_status: "pending".to_string(),
            suggested_creator_tag,
        });
    }

    tx.execute(
        "UPDATE media_files SET analysis_level = MAX(analysis_level, 4) WHERE file_key = ?1",
        params![file_key],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    drop(conn);
    if let Some((size_bytes, mtime_ns)) = cache_id {
        let _ = db.upsert_ai_extraction_cache(
            file_key,
            "ocr",
            &cache_sig,
            size_bytes,
            mtime_ns,
            out.len(),
        );
    }
    Ok(out)
}

fn extract_embedded_subtitle_samples(
    ffmpeg_path: &Path,
    path: &Path,
) -> Option<Vec<(f64, String)>> {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(["-hide_banner", "-v", "error", "-i"])
        .arg(to_long_fs_path(path))
        .args(["-map", "0:s:0", "-f", "srt", "-"]);
    apply_no_window(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut samples = Vec::new();
    let mut cur_ts = 0.0f64;
    for line in text.lines() {
        let l = line.trim();
        if l.contains("-->") {
            if let Some(start) = l.split("-->").next() {
                cur_ts = parse_srt_ts(start.trim());
            }
        } else if !l.is_empty() && !l.chars().all(|c| c.is_ascii_digit()) {
            let cleaned = strip_subtitle_markup(l);
            if !cleaned.is_empty() {
                samples.push((cur_ts, cleaned));
                if samples.len() >= 15 {
                    break;
                }
            }
        }
    }
    if samples.is_empty() {
        None
    } else {
        Some(samples)
    }
}

fn parse_srt_ts(s: &str) -> f64 {
    let clean = s.replace(',', ".");
    let parts: Vec<&str> = clean.split(':').collect();
    if parts.len() == 3 {
        let h: f64 = parts[0].parse().unwrap_or(0.0);
        let m: f64 = parts[1].parse().unwrap_or(0.0);
        let sec: f64 = parts[2].parse().unwrap_or(0.0);
        h * 3600.0 + m * 60.0 + sec
    } else {
        0.0
    }
}

/// Detect high-contrast static overlay regions (persistent logo/text watermark) across corner quadrants.
fn detect_persistent_corner_overlay(
    db: &Database,
    frames: &[crate::analysis::SampledFrame],
) -> Option<(String, serde_json::Value, f64)> {
    let mut imgs = Vec::new();
    for f in frames.iter().take(6) {
        if let Ok(img) = f.load(db) {
            imgs.push(
                img.resize_exact(120, 68, image::imageops::FilterType::Triangle)
                    .to_luma8(),
            );
        }
    }
    if imgs.len() < 3 {
        return None;
    }
    let corners = [
        ("top_left", 0u32, 0u32, 40u32, 18u32),
        ("top_right", 80, 0, 120, 18),
        ("bottom_left", 0, 50, 40, 68),
        ("bottom_right", 80, 50, 120, 68),
    ];

    let mut best: Option<(String, serde_json::Value, f64)> = None;
    for (name, x0, y0, x1, y1) in corners {
        let mut static_edges = 0usize;
        let mut total_px = 0usize;
        for y in y0..y1 {
            for x in x0..x1.saturating_sub(1) {
                total_px += 1;
                let mut min_v = 255u8;
                let mut max_v = 0u8;
                let mut bright_edge = false;
                for im in &imgs {
                    let p = im.get_pixel(x, y)[0];
                    let p2 = im.get_pixel(x + 1, y)[0];
                    min_v = min_v.min(p);
                    max_v = max_v.max(p);
                    if (p as i32 - p2 as i32).abs() > 35 {
                        bright_edge = true;
                    }
                }
                if bright_edge && (max_v - min_v) < 12 {
                    static_edges += 1;
                }
            }
        }
        let ratio = static_edges as f64 / total_px.max(1) as f64;
        if ratio >= 0.04 {
            let conf = (0.55 + ratio * 2.0).min(0.95);
            if best.as_ref().map(|b| conf > b.2).unwrap_or(true) {
                best = Some((
                    name.to_string(),
                    serde_json::json!({ "quadrant": name, "x0": x0, "y0": y0, "x1": x1, "y1": y1 }),
                    conf,
                ));
            }
        }
    }
    best
}

fn creator_suggestion(
    classification: &str,
    raw: &str,
    confidence: f64,
    norm: &str,
) -> Option<String> {
    let creator = norm.trim_start_matches('@').trim();
    (classification == "watermark"
        && !raw.starts_with("[persistent_overlay")
        && confidence >= 0.65
        && (2..=40).contains(&norm.len())
        && !creator.is_empty())
    .then(|| format!("creator:{creator}"))
}

// Never join one detection into multiple receipts when a file has multiple locations.
// Predicates below are fixed SQL fragments; all identifiers and statuses are bound.
fn read_ocr_rows(
    conn: &rusqlite::Connection,
    predicate: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<OcrDetectionRecord>, String> {
    let sql = format!(
        "SELECT o.id, o.file_key,
                COALESCE((SELECT fl.path FROM file_locations fl
                          WHERE fl.file_key=o.file_key AND fl.is_current=1
                          ORDER BY fl.is_online DESC, fl.path LIMIT 1), ''),
                o.raw_text, o.normalized_text, o.confidence, o.timestamp_secs,
                o.bbox_json, o.frequency, o.classification, o.review_status
         FROM ocr_detections o {predicate}
         ORDER BY o.frequency DESC, o.confidence DESC, o.id"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<OcrDetectionRecord> {
        let raw: String = r.get(3)?;
        let norm_stored: String = r.get(4)?;
        let norm = strip_subtitle_markup(&norm_stored);
        let cls: String = r.get(9)?;
        let conf: f64 = r.get(5)?;
        let suggested = creator_suggestion(&cls, &raw, conf, &norm);
        Ok(OcrDetectionRecord {
            id: r.get(0)?,
            file_key: r.get(1)?,
            path: r.get(2)?,
            raw_text: raw,
            normalized_text: norm,
            confidence: conf,
            timestamp_secs: r.get(6)?,
            bbox_json: r.get(7)?,
            frequency: r.get(8)?,
            classification: cls,
            review_status: r.get(10)?,
            suggested_creator_tag: suggested,
        })
    };
    let rows = stmt.query_map(args, mapper).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn list_ocr_detections(
    db: &Database,
    review_status: Option<&str>,
) -> Result<Vec<OcrDetectionRecord>, String> {
    let conn = db.lock_conn()?;
    if let Some(status) = review_status {
        read_ocr_rows(&conn, "WHERE o.review_status = ?1", params![status])
    } else {
        read_ocr_rows(&conn, "", [])
    }
}

pub(crate) fn list_ocr_detections_for_keys(
    db: &Database,
    file_keys: &[&str],
) -> Result<Vec<OcrDetectionRecord>, String> {
    let mut out = Vec::new();
    for keys in file_keys.chunks(200) {
        let conn = db.lock_conn()?;
        let placeholders = vec!["?"; keys.len()].join(",");
        out.extend(read_ocr_rows(
            &conn,
            &format!("WHERE o.file_key IN ({placeholders})"),
            rusqlite::params_from_iter(keys.iter()),
        )?);
    }
    if file_keys.len() > 200 {
        out.sort_by(|a, b| {
            b.frequency
                .cmp(&a.frequency)
                .then_with(|| b.confidence.total_cmp(&a.confidence))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    Ok(out)
}

/// Each submitted batch is atomic. A stale, ineligible or manually rejected
/// suggestion can't overwrite the earlier decision or count as a fresh grant.
pub fn review_ocr_detections_batch(
    db: &Database,
    detection_ids: &[String],
    approve: bool,
    tag_prefix: Option<&str>,
) -> Result<usize, String> {
    let status = if approve { "approved" } else { "rejected" };
    let mut updated = 0;
    let mut changed_assets = HashSet::new();
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let now = Utc::now().timestamp();
    let creator_prefix = tag_prefix.filter(|p| approve && !p.trim().is_empty());
    for id in detection_ids {
        if let Some(prefix) = creator_prefix {
            let Some((key, raw, norm, confidence, class)) = tx
                .query_row(
                    "SELECT file_key, raw_text, normalized_text, confidence, classification
                 FROM ocr_detections WHERE id=?1 AND review_status='pending'",
                    params![id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, f64>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()
                .map_err(|e| e.to_string())?
            else {
                continue;
            };
            let Some(creator) =
                creator_suggestion(&class, &raw, confidence, &strip_subtitle_markup(&norm))
            else {
                continue;
            };
            let tag = creator.replacen("creator:", &format!("{prefix}:"), 1);
            let asset_id = tx
                .query_row(
                    "SELECT asset_id FROM media_files WHERE file_key=?1",
                    params![key],
                    |row| row.get::<_, String>(0),
                )
                .map_err(|e| format!("Cannot find the asset for OCR detection {id}: {e}"))?;
            let tag_id = create_or_get_tag_id_locked(&tx, &tag, None)?;
            if assign_tag_tx(&tx, &asset_id, &tag_id, "ocr_watermark", confidence, now)? {
                changed_assets.insert(asset_id);
            } else {
                let active: bool = tx
                    .query_row(
                        "SELECT status='active' FROM media_tags WHERE asset_id=?1 AND tag_id=?2",
                        params![asset_id, tag_id],
                        |row| row.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                if !active {
                    continue;
                }
            }
        }
        let changed = tx.execute(
            "UPDATE ocr_detections SET review_status=?1 WHERE id=?2 AND review_status='pending'",
            params![status, id],
        ).map_err(|e| e.to_string())?;
        if creator_prefix.is_some() && changed != 1 {
            return Err(format!("Could not save review status for detection {id}."));
        }
        updated += changed;
    }
    for asset in changed_assets {
        crate::catalog::refresh_fts_row_tx(&tx, &asset)?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(updated)
}

#[cfg(test)]
mod review_tests {
    use super::*;
    fn seed() -> Database {
        let db = Database::in_memory().unwrap();
        db.lock_conn().unwrap().execute_batch("
        INSERT INTO media_assets (asset_id,created_at,updated_at) VALUES ('a',1,1);
        INSERT INTO media_files (file_key,asset_id,volume_id,os_file_id,size_bytes,mtime_ns,head_hash,last_seen_at,created_at,updated_at)
        VALUES ('f','a','v','f',1,1,'hash',1,1,1);
        INSERT INTO ocr_detections (id,file_key,raw_text,normalized_text,confidence,timestamp_secs,frequency,classification,created_at)
        VALUES ('candidate','f','@candidate','@candidate',0.9,0,1,'watermark',1);
    ").unwrap();
        db
    }

    #[test]
    fn earlier_unrelated_text_must_not_hide_the_only_actionable_creator() {
        let db = seed();
        db.lock_conn().unwrap().execute_batch("
        WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM numbers WHERE n < 500)
        INSERT INTO ocr_detections (id,file_key,raw_text,normalized_text,confidence,timestamp_secs,frequency,classification,created_at)
        SELECT 'subtitle-' || n,'f','subtitle','subtitle',0.9,0,20,'subtitle',1 FROM numbers;
    ").unwrap();
        let returned = list_ocr_detections(&db, Some("pending")).unwrap();
        let eligible = returned
            .iter()
            .filter(|d| d.suggested_creator_tag.is_some())
            .count();
        assert_eq!(
            eligible, 1,
            "the only eligible suggestion must remain accessible"
        );
    }

    #[test]
    fn approval_must_not_succeed_if_tags_cannot_be_saved() {
        let db = seed();
        db.lock_conn().unwrap().execute_batch("CREATE TRIGGER fail_tag BEFORE INSERT ON media_tags BEGIN SELECT RAISE(ABORT, 'synthetic write failure'); END;").unwrap();
        let result = review_ocr_detections_batch(&db, &["candidate".into()], true, Some("creator"));
        let pending = list_ocr_detections(&db, Some("pending")).unwrap().len();
        let tags: i64 = db
            .lock_conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM media_tags", [], |r| r.get(0))
            .unwrap();
        assert!(
            result.is_err() && pending == 1 && tags == 0,
            "rejected tag must be recoverable, not a false approval"
        );
    }

    #[test]
    fn stale_approval_must_not_override_a_rejection() {
        let db = seed();
        let ids = ["candidate".into()];
        assert_eq!(
            review_ocr_detections_batch(&db, &ids, false, None).unwrap(),
            1
        );
        assert_eq!(
            review_ocr_detections_batch(&db, &ids, true, Some("creator")).unwrap(),
            0
        );
        let rejected = list_ocr_detections(&db, Some("rejected")).unwrap().len();
        let tags: i64 = db
            .lock_conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM media_tags", [], |r| r.get(0))
            .unwrap();
        assert!(
            rejected == 1 && tags == 0,
            "a stale approval should not override a later decision"
        );
    }

    #[test]
    fn batch_must_not_report_a_whole_failure_after_silently_committing_one_row() {
        let db = seed();
        db.lock_conn().unwrap().execute_batch("
        INSERT INTO ocr_detections (id,file_key,raw_text,normalized_text,confidence,timestamp_secs,frequency,classification,created_at)
        VALUES ('other','f','@other','@other',0.9,0,1,'watermark',1);
        CREATE TRIGGER fail_second BEFORE UPDATE ON ocr_detections WHEN NEW.id='other' BEGIN SELECT RAISE(ABORT, 'synthetic write failure'); END;
    ").unwrap();
        let result = review_ocr_detections_batch(
            &db,
            &["candidate".into(), "other".into()],
            true,
            Some("creator"),
        );
        let pending = list_ocr_detections(&db, Some("pending")).unwrap().len();
        let tags: i64 = db
            .lock_conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM media_tags", [], |r| r.get(0))
            .unwrap();
        assert!(
            result.is_err() && pending == 2 && tags == 0,
            "atomic batch rollback is necessary unless a partial receipt is returned"
        );
    }

    #[test]
    fn creator_batches_only_grant_eligible_pending_rows_and_never_override_manual_tags() {
        let db = seed();
        db.lock_conn().unwrap().execute_batch("
        INSERT INTO ocr_detections (id,file_key,raw_text,normalized_text,confidence,timestamp_secs,frequency,classification,created_at)
        VALUES ('weak','f','@weak','@weak',0.2,0,2,'watermark',1),
               ('subtitle','f','@ordinary','@ordinary',1,0,3,'subtitle',1),
               ('placeholder','f','[persistent_overlay]','placeholder',1,0,4,'watermark',1),
               ('empty','f','@@','@@',1,0,5,'watermark',1);
    ").unwrap();
        let pending = list_ocr_detections(&db, Some("pending")).unwrap();
        let mut ids: Vec<String> = pending.iter().map(|d| d.id.clone()).collect();
        ids.push("candidate".into());
        assert_eq!(
            review_ocr_detections_batch(&db, &ids, true, Some("creator")).unwrap(),
            1
        );
        assert_eq!(
            review_ocr_detections_batch(&db, &["subtitle".into()], true, None).unwrap(),
            1
        );
        let tags = crate::organize::list_tags(&db).unwrap();
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].name, "creator:candidate");
        assert_eq!(tags[0].usage_count, 1);
        crate::organize::remove_tags_bulk(&db, &["a".into()], &[tags[0].id.clone()], true).unwrap();
        db.lock_conn()
            .unwrap()
            .execute(
                "UPDATE ocr_detections SET review_status='pending' WHERE id='candidate'",
                [],
            )
            .unwrap();
        assert_eq!(
            review_ocr_detections_batch(&db, &ids, true, Some("creator")).unwrap(),
            0
        );
        assert_eq!(crate::organize::list_tags(&db).unwrap()[0].usage_count, 0);
        assert_eq!(list_ocr_detections_for_keys(&db, &["f"]).unwrap().len(), 5);
        assert!(list_ocr_detections_for_keys(&db, &["other"])
            .unwrap()
            .is_empty());
    }
}
