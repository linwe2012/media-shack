use crate::analysis::{apply_no_window, extract_sampled_frames, SamplingMode};
use crate::catalog::{query_catalog, to_long_fs_path, CatalogFilter};
use crate::db::Database;
use crate::organize::{
    assign_tags_bulk, preview_batch_move_or_copy, preview_batch_rename, FileOpPreviewResult,
    RenameOptions,
};
use chrono::Utc;
use image::GenericImageView;
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use uuid::Uuid;

pub const RUST_EMBEDDING_MODEL_VERSION: &str = "rust_visual_concept_v1";
pub const RUST_EMBEDDING_DIMS: usize = 64;
pub const FACE_EMBEDDING_DIMS: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrDetectionRecord {
    pub id: String,
    pub file_key: String,
    pub path: String,
    pub raw_text: String,
    pub normalized_text: String,
    pub confidence: f64,
    pub timestamp_secs: f64,
    pub bbox_json: String,
    pub frequency: i32,
    pub classification: String, // watermark | subtitle | title | date | creator | unknown
    pub review_status: String,  // pending | approved | rejected
    pub suggested_creator_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticSearchHit {
    pub file_key: String,
    pub asset_id: String,
    pub filename: String,
    pub path: String,
    pub score: f64,
    pub best_timestamp_secs: f64,
    pub matching_timestamps: Vec<f64>,
    pub model_version: String,
    pub thumbnail_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceGroupRecord {
    pub id: String,
    pub label: Option<String>,
    pub is_unassigned: bool,
    pub is_excluded: bool,
    pub sample_crop_path: Option<String>,
    pub observation_count: usize,
    pub media_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceObservationRecord {
    pub id: String,
    pub file_key: String,
    pub path: String,
    pub group_id: Option<String>,
    pub timestamp_secs: f64,
    pub bbox_json: String,
    pub crop_path: Option<String>,
    pub confidence: f64,
    pub is_excluded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    pub enabled: bool,
    pub provider: String, // ollama | lm_studio | openai_compat
    pub endpoint_url: String,
    pub model_name: String,
    pub api_key: Option<String>,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "ollama".to_string(),
            endpoint_url: "http://127.0.0.1:11434".to_string(),
            model_name: "qwen2.5:7b".to_string(),
            api_key: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmOrganizationProposal {
    pub summary: String,
    pub suggested_tags: Vec<(String, Vec<String>)>, // (file_key, tags)
    pub rename_preview: Option<FileOpPreviewResult>,
    pub move_preview: Option<FileOpPreviewResult>,
    pub raw_model_output: String,
}

pub fn discover_ml_worker_in_roots(exe_path: Option<&Path>, cwd: Option<&Path>) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(exe) = exe_path {
        let mut cur = exe.parent().map(Path::to_path_buf);
        for _ in 0..5 {
            if let Some(d) = cur {
                dirs.push(d.clone());
                cur = d.parent().map(Path::to_path_buf);
            }
        }
    }
    if let Some(c) = cwd {
        dirs.push(c.to_path_buf());
    }
    for base in dirs {
        for rel in [
            "workers/ml_worker.py",
            "Resources/workers/ml_worker.py",
            "../Resources/workers/ml_worker.py",
            "../workers/ml_worker.py",
            "../../workers/ml_worker.py",
        ] {
            let p = base.join(rel);
            if p.is_file() {
                return Some(p.canonicalize().unwrap_or(p));
            }
        }
    }
    None
}

pub fn discover_ml_worker() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    discover_ml_worker_in_roots(exe.as_deref(), cwd.as_deref())
}

fn python_executable_candidates() -> Vec<PathBuf> {
    if cfg!(target_os = "windows") {
        vec![PathBuf::from("python"), PathBuf::from("py")]
    } else {
        let mut cands = vec![PathBuf::from("python3")];
        for extra in [
            "/opt/homebrew/bin/python3",
            "/usr/local/bin/python3",
            "/Library/Frameworks/Python.framework/Versions/Current/bin/python3",
        ] {
            let p = PathBuf::from(extra);
            if p.is_file() {
                cands.push(p);
            }
        }
        cands
    }
}

fn try_run_ml_worker(action: &str, payload: serde_json::Value) -> Option<serde_json::Value> {
    let worker = discover_ml_worker()?;
    let payload_str = payload.to_string();
    let mut fallback_val: Option<serde_json::Value> = None;
    for python in python_executable_candidates() {
        let mut cmd = Command::new(&python);
        cmd.arg(&worker).arg(action).arg(&payload_str);
        apply_no_window(&mut cmd);
        let Ok(out) = cmd.output() else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
            let is_unavailable = val
                .get("engine")
                .and_then(|e| e.as_str())
                .map(|s| s == "unavailable")
                .unwrap_or(false);
            if !is_unavailable {
                return Some(val);
            }
            if fallback_val.is_none() {
                fallback_val = Some(val);
            }
        }
    }
    fallback_val
}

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
pub const OCR_MODE_PYTHON_RAPIDOCR: &str = "python_rapidocr";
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
    pub mode: String,                // auto | rust_ai | python_rapidocr | heuristic_only
    pub active_engine: String,       // rust_ai | python_rapidocr | heuristic_only
    pub active_engine_label: String, // Human-readable label
    pub rust_models_ready: bool,
    pub rust_models_dir: String,
    pub rust_models_bytes: u64,
    pub python_worker_path: Option<String>,
    pub python_rapidocr_ready: bool,
}

type CachedOcrEngine = Mutex<Option<(PathBuf, Arc<pure_onnx_ocr::OcrEngine>)>>;

static RUST_OCR_ENGINE: OnceLock<CachedOcrEngine> = OnceLock::new();
static PYTHON_RAPIDOCR_READY: OnceLock<bool> = OnceLock::new();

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

pub fn is_python_rapidocr_ready() -> bool {
    *PYTHON_RAPIDOCR_READY.get_or_init(|| {
        try_run_ml_worker("ocr", serde_json::json!({ "frames": [] }))
            .and_then(|v| v.get("engine").and_then(|e| e.as_str()).map(str::to_string))
            .map(|eng| eng == "rapidocr_onnxruntime")
            .unwrap_or(false)
    })
}

pub fn get_ocr_engine_mode(db: &Database) -> Result<String, String> {
    let raw = db
        .get_setting::<String>("ocr_engine_mode")?
        .unwrap_or_else(|| OCR_MODE_AUTO.to_string());
    match raw.as_str() {
        OCR_MODE_AUTO | OCR_MODE_RUST_AI | OCR_MODE_PYTHON_RAPIDOCR | OCR_MODE_HEURISTIC_ONLY => {
            Ok(raw)
        }
        _ => Ok(OCR_MODE_AUTO.to_string()),
    }
}

pub fn set_ocr_engine_mode(db: &Database, mode: &str) -> Result<OcrEngineStatus, String> {
    let normalized = match mode.trim() {
        OCR_MODE_AUTO => OCR_MODE_AUTO,
        OCR_MODE_RUST_AI => OCR_MODE_RUST_AI,
        OCR_MODE_PYTHON_RAPIDOCR => OCR_MODE_PYTHON_RAPIDOCR,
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
    let python_worker_path = discover_ml_worker().map(|p| p.to_string_lossy().to_string());
    let python_ready = is_python_rapidocr_ready();

    let (active_engine, active_engine_label) = match mode.as_str() {
        OCR_MODE_RUST_AI => {
            if rust_ready {
                (
                    OCR_MODE_RUST_AI.to_string(),
                    "Native Rust AI OCR (PP-OCRv6)".to_string(),
                )
            } else {
                (
                    OCR_MODE_HEURISTIC_ONLY.to_string(),
                    "Rust AI OCR (models not downloaded)".to_string(),
                )
            }
        }
        OCR_MODE_PYTHON_RAPIDOCR => {
            if python_ready {
                (
                    OCR_MODE_PYTHON_RAPIDOCR.to_string(),
                    "Python RapidOCR".to_string(),
                )
            } else {
                (
                    OCR_MODE_HEURISTIC_ONLY.to_string(),
                    "Python RapidOCR (not installed)".to_string(),
                )
            }
        }
        OCR_MODE_HEURISTIC_ONLY => (
            OCR_MODE_HEURISTIC_ONLY.to_string(),
            "Heuristic Only (Corner Overlay)".to_string(),
        ),
        _ => {
            if rust_ready {
                (
                    OCR_MODE_RUST_AI.to_string(),
                    "Native Rust AI OCR (PP-OCRv6)".to_string(),
                )
            } else if python_ready {
                (
                    OCR_MODE_PYTHON_RAPIDOCR.to_string(),
                    "Python RapidOCR".to_string(),
                )
            } else {
                (
                    OCR_MODE_HEURISTIC_ONLY.to_string(),
                    "Heuristic Only (Download AI OCR models)".to_string(),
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
        python_worker_path,
        python_rapidocr_ready: python_ready,
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelDownloadProgress {
    pub kind: String,
    pub file_label: String,
    pub file_index: usize,
    pub file_count: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<f64>,
    pub active: bool,
}

static MODEL_DOWNLOAD_PROGRESS: OnceLock<Mutex<HashMap<String, ModelDownloadProgress>>> =
    OnceLock::new();

pub fn get_model_download_progress(kind: &str) -> Option<ModelDownloadProgress> {
    let map = MODEL_DOWNLOAD_PROGRESS.get_or_init(|| Mutex::new(HashMap::new()));
    map.lock().ok()?.get(kind).cloned()
}

pub(crate) fn update_model_download_progress(
    prog: ModelDownloadProgress,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) {
    let map = MODEL_DOWNLOAD_PROGRESS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.insert(prog.kind.clone(), prog.clone());
    }
    if let Some(cb) = on_progress {
        cb(&prog);
    }
}

pub(crate) fn clear_model_download_progress(
    kind: &str,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) {
    let map = MODEL_DOWNLOAD_PROGRESS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.remove(kind);
    }
    if let Some(cb) = on_progress {
        cb(&ModelDownloadProgress {
            kind: kind.to_string(),
            active: false,
            ..ModelDownloadProgress::default()
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn download_url_with_progress(
    kind: &str,
    url: &str,
    dest: &Path,
    min_bytes: u64,
    label: &str,
    file_index: usize,
    file_count: usize,
    timeout_secs: u64,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    use std::io::{Read, Write};
    let part = dest.with_extension("part");
    let resp = ureq::get(url)
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .call()
        .map_err(|e| format!("Failed to download {label}: {e}"))?;
    let total_bytes = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&n| n > 0);
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&part)
        .map_err(|e| format!("Failed to create temp model file for {label}: {e}"))?;

    update_model_download_progress(
        ModelDownloadProgress {
            kind: kind.to_string(),
            file_label: label.to_string(),
            file_index,
            file_count,
            downloaded_bytes: 0,
            total_bytes,
            percent: total_bytes.map(|_| 0.0),
            active: true,
        },
        on_progress,
    );

    let mut buf = [0u8; 65536];
    let mut written: u64 = 0;
    let mut last_emit = std::time::Instant::now();
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Failed to read {label}: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("Failed to write {label}: {e}"))?;
        written += n as u64;
        if last_emit.elapsed() >= std::time::Duration::from_millis(120) {
            last_emit = std::time::Instant::now();
            let percent =
                total_bytes.map(|t| ((written as f64 / t as f64) * 100.0).clamp(0.0, 100.0));
            update_model_download_progress(
                ModelDownloadProgress {
                    kind: kind.to_string(),
                    file_label: label.to_string(),
                    file_index,
                    file_count,
                    downloaded_bytes: written,
                    total_bytes,
                    percent,
                    active: true,
                },
                on_progress,
            );
        }
    }
    file.flush()
        .map_err(|e| format!("Failed to flush {label}: {e}"))?;
    drop(file);

    if written < min_bytes {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "Downloaded {label} was unexpectedly small ({written} bytes)."
        ));
    }
    update_model_download_progress(
        ModelDownloadProgress {
            kind: kind.to_string(),
            file_label: label.to_string(),
            file_index,
            file_count,
            downloaded_bytes: written,
            total_bytes: total_bytes.or(Some(written)),
            percent: Some(100.0),
            active: true,
        },
        on_progress,
    );
    std::fs::rename(&part, dest)
        .map_err(|e| format!("Failed to finalize model file for {label}: {e}"))?;
    Ok(())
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
    frame_paths: &[String],
) -> Result<Vec<(usize, String, f64, serde_json::Value)>, String> {
    if frame_paths.is_empty() {
        return Ok(Vec::new());
    }
    let engine = get_or_init_rust_ocr_engine(models_dir)?;
    let results = engine.run_many_from_paths(frame_paths);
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

fn file_identity_for_cache(db: &Database, file_key: &str) -> Option<(u64, i64)> {
    let conn = db.lock_conn().ok()?;
    conn.query_row(
        "SELECT size_bytes, mtime_ns FROM media_files WHERE file_key = ?1 LIMIT 1",
        params![file_key],
        |r| Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get::<_, i64>(1)?)),
    )
    .optional()
    .ok()
    .flatten()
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
    let conn = db.lock_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT o.id, o.file_key, COALESCE(fl.path, ''), o.raw_text, o.normalized_text,
                    o.confidence, o.timestamp_secs, o.bbox_json, o.frequency, o.classification, o.review_status
             FROM ocr_detections o
             LEFT JOIN file_locations fl ON fl.file_key = o.file_key AND fl.is_current = 1
             WHERE o.file_key = ?1
             ORDER BY o.frequency DESC, o.confidence DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![file_key], |r| {
            let raw: String = r.get(3)?;
            let norm_stored: String = r.get(4)?;
            let norm = strip_subtitle_markup(&norm_stored);
            let cls: String = r.get(9)?;
            let conf: f64 = r.get(5)?;
            let suggested = if cls == "watermark"
                && !raw.starts_with("[persistent_overlay")
                && conf >= 0.65
                && !norm.is_empty()
            {
                Some(format!("creator:{}", norm.trim_start_matches('@')))
            } else {
                None
            };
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
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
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
    let frame_paths: Vec<String> = frames.iter().map(|f| f.path.clone()).collect();
    let mut ai_ocr_ran = false;

    // 1. Native cross-platform Rust AI OCR (PP-OCRv6 via pure-onnx-ocr)
    if mode == OCR_MODE_RUST_AI || mode == OCR_MODE_AUTO {
        let mut ready = are_ppocrv6_models_ready(&models_dir);
        if !ready && (mode == OCR_MODE_RUST_AI || !is_python_rapidocr_ready()) {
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
            match run_rust_ai_ocr_on_frames(&models_dir, &frame_paths) {
                Ok(dets) => {
                    ai_ocr_ran = true;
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

    // 1b. Optional Python RapidOCR worker fallback (or explicit python_rapidocr mode)
    if !ai_ocr_ran && (mode == OCR_MODE_PYTHON_RAPIDOCR || mode == OCR_MODE_AUTO) {
        if let Some(res) = try_run_ml_worker("ocr", serde_json::json!({ "frames": frame_paths })) {
            if let Some(arr) = res.get("detections").and_then(|v| v.as_array()) {
                for det in arr {
                    let text = strip_subtitle_markup(
                        det.get("text").and_then(|v| v.as_str()).unwrap_or(""),
                    );
                    let conf = det
                        .get("confidence")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                    let frame_idx =
                        det.get("frame_index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let bbox = det
                        .get("bbox")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({}));
                    let ts = frames
                        .get(frame_idx)
                        .map(|f| f.timestamp_secs)
                        .unwrap_or(0.0);
                    if !text.is_empty() && conf >= 0.45 {
                        raw_hits.push((text, conf, bbox, ts, "ocr".to_string()));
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
        if let Some((region_label, bbox, persistence)) = detect_persistent_corner_overlay(&frames) {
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
        let suggested_creator_tag = if classification == "watermark"
            && !raw.starts_with("[persistent_overlay")
            && conf >= 0.65
            && norm.len() >= 2
            && norm.len() <= 40
        {
            Some(format!("creator:{}", norm.trim_start_matches('@')))
        } else {
            None
        };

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
    frames: &[crate::analysis::SampledFrame],
) -> Option<(String, serde_json::Value, f64)> {
    let mut imgs = Vec::new();
    for f in frames.iter().take(6) {
        if let Ok(img) = image::open(&f.path) {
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

pub fn list_ocr_detections(
    db: &Database,
    review_status: Option<&str>,
) -> Result<Vec<OcrDetectionRecord>, String> {
    let conn = db.lock_conn()?;
    let sql = if review_status.is_some() {
        "SELECT o.id, o.file_key, COALESCE(fl.path, ''), o.raw_text, o.normalized_text,
                o.confidence, o.timestamp_secs, o.bbox_json, o.frequency, o.classification, o.review_status
         FROM ocr_detections o
         LEFT JOIN file_locations fl ON fl.file_key = o.file_key AND fl.is_current = 1
         WHERE o.review_status = ?1
         ORDER BY o.frequency DESC, o.confidence DESC LIMIT 500"
    } else {
        "SELECT o.id, o.file_key, COALESCE(fl.path, ''), o.raw_text, o.normalized_text,
                o.confidence, o.timestamp_secs, o.bbox_json, o.frequency, o.classification, o.review_status
         FROM ocr_detections o
         LEFT JOIN file_locations fl ON fl.file_key = o.file_key AND fl.is_current = 1
         ORDER BY o.frequency DESC, o.confidence DESC LIMIT 500"
    };
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<OcrDetectionRecord> {
        let raw: String = r.get(3)?;
        let norm_stored: String = r.get(4)?;
        let norm = strip_subtitle_markup(&norm_stored);
        let cls: String = r.get(9)?;
        let conf: f64 = r.get(5)?;
        let suggested = if cls == "watermark"
            && !raw.starts_with("[persistent_overlay")
            && conf >= 0.65
            && !norm.is_empty()
        {
            Some(format!("creator:{}", norm.trim_start_matches('@')))
        } else {
            None
        };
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
    let rows = if let Some(rs) = review_status {
        stmt.query_map(params![rs], mapper)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
    } else {
        stmt.query_map([], mapper)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
    };
    rows.map_err(|e| e.to_string())
}

pub fn review_ocr_detections_batch(
    db: &Database,
    detection_ids: &[String],
    approve: bool,
    tag_prefix: Option<&str>,
) -> Result<usize, String> {
    let status = if approve { "approved" } else { "rejected" };
    let mut updated = 0usize;
    let mut tag_ops: Vec<(String, String, f64)> = Vec::new();
    {
        let conn = db.lock_conn()?;
        for id in detection_ids {
            if let Ok((fkey, norm, conf)) = conn.query_row(
                "SELECT file_key, normalized_text, confidence FROM ocr_detections WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, f64>(2)?,
                    ))
                },
            ) {
                conn.execute(
                    "UPDATE ocr_detections SET review_status = ?1 WHERE id = ?2",
                    params![status, id],
                )
                .map_err(|e| e.to_string())?;
                updated += 1;
                if approve && !norm.starts_with('[') {
                    if let Ok(asset_id) = conn.query_row(
                        "SELECT asset_id FROM media_files WHERE file_key = ?1",
                        params![fkey],
                        |r| r.get::<_, String>(0),
                    ) {
                        let tag_name = match tag_prefix {
                            Some(pfx) if !pfx.is_empty() => {
                                format!("{pfx}:{}", norm.trim_start_matches('@'))
                            }
                            _ => format!("creator:{}", norm.trim_start_matches('@')),
                        };
                        tag_ops.push((asset_id, tag_name, conf));
                    }
                }
            }
        }
    }
    for (aid, tname, conf) in tag_ops {
        let _ = assign_tags_bulk(db, &[aid], &[tname], "ocr_watermark", conf);
    }
    Ok(updated)
}

// ============================================================================
// 11. Local Semantic Media Search, Native Rust Neural Vision & Learn-from-Tags
// ============================================================================

pub const RUST_NEURAL_VISION_MODEL_VERSION: &str = "siglip2_base_p16_224_rust_v1";
pub const VISION_MODE_AUTO: &str = "auto";
pub const VISION_MODE_RUST_AI: &str = "rust_ai";
pub const VISION_MODE_FAST_RUST: &str = "fast_rust";

const SIGLIP2_VISION_REPO: &str = "eyepop-ai/siglip2-base-patch16-224-onnx";
const SIGLIP2_VISION_FILE: &str = "vision_model.onnx";
const SIGLIP2_TEXT_FILE: &str = "text_model.onnx";
const SIGLIP2_TOKENIZER_FILE: &str = "tokenizer.json";

pub const DEFAULT_VISUAL_TAG_VOCABULARY: &[&str] = &[
    "anime",
    "animation",
    "gaming",
    "screen recording",
    "tutorial",
    "vlog",
    "interview",
    "music video",
    "concert",
    "sports",
    "cooking",
    "food",
    "travel",
    "nature",
    "beach",
    "mountain",
    "forest",
    "city",
    "street",
    "night",
    "sunset",
    "indoor",
    "outdoor",
    "portrait",
    "selfie",
    "crowd",
    "party",
    "animals",
    "cat",
    "dog",
    "cars",
    "motorcycle",
    "drone",
    "aerial view",
    "timelapse",
    "slow motion",
    "dance",
    "fitness",
    "workout",
    "comedy",
    "art",
    "drawing",
    "tech",
    "unboxing",
    "product review",
    "documentary",
    "news",
    "lecture",
    "podcast",
    "cinema",
    "movie scene",
    "black and white",
    "macro",
    "underwater",
    "rain",
    "snow",
    "fireworks",
    "architecture",
    "fashion",
    "musical instrument",
    "diy",
    "science",
    "space",
    "text overlay",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisionEngineStatus {
    pub mode: String,                // auto | rust_ai | fast_rust
    pub active_engine: String,       // rust_ai | fast_rust
    pub active_engine_label: String, // Human-readable label
    pub rust_model_ready: bool,
    pub rust_model_path: String,
    pub rust_model_bytes: u64,
    #[serde(default)]
    pub text_model_ready: bool,
    #[serde(default)]
    pub text_model_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagSuggestionRecord {
    pub file_key: String,
    pub asset_id: String,
    pub path: String,
    pub filename: String,
    pub tag_name: String,
    pub score: f64,
    pub reason: String,
    pub matched_examples: Vec<String>,
    pub signals: Vec<String>,
}

type VisionTractRunnable = Arc<tract_onnx::prelude::TypedRunnableModel>;

static RUST_VISION_MODEL: OnceLock<Mutex<Option<(PathBuf, VisionTractRunnable)>>> = OnceLock::new();
static RUST_TEXT_MODEL: OnceLock<Mutex<Option<(PathBuf, VisionTractRunnable)>>> = OnceLock::new();
type CachedTextTokenizer = Mutex<Option<(PathBuf, Arc<tokenizers::Tokenizer>)>>;

static RUST_TEXT_TOKENIZER: OnceLock<CachedTextTokenizer> = OnceLock::new();
static SIGLIP2_PROMPT_CACHE: OnceLock<Mutex<HashMap<String, Vec<f32>>>> = OnceLock::new();

pub fn vision_model_path(db: &Database) -> PathBuf {
    db.app_data_dir
        .join("models")
        .join("vision")
        .join("siglip2_vision.onnx")
}

pub fn vision_text_model_path(db: &Database) -> PathBuf {
    db.app_data_dir
        .join("models")
        .join("vision")
        .join("siglip2_text.onnx")
}

pub fn vision_tokenizer_path(db: &Database) -> PathBuf {
    db.app_data_dir
        .join("models")
        .join("vision")
        .join("siglip2_tokenizer.json")
}

pub fn is_vision_model_ready(model_path: &Path) -> bool {
    std::fs::metadata(model_path)
        .map(|m| m.is_file() && m.len() > 1_000_000)
        .unwrap_or(false)
}

pub fn is_text_model_ready(text_path: &Path, tokenizer_path: &Path) -> bool {
    let text_ok = std::fs::metadata(text_path)
        .map(|m| m.is_file() && m.len() > 1_000_000)
        .unwrap_or(false);
    let tok_ok = std::fs::metadata(tokenizer_path)
        .map(|m| m.is_file() && m.len() > 10_000)
        .unwrap_or(false);
    text_ok && tok_ok
}

pub fn get_visual_tag_custom_vocab(db: &Database) -> Vec<String> {
    db.get_setting::<Vec<String>>("visual_tag_custom_vocab")
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn set_visual_tag_custom_vocab(db: &Database, tags: &[String]) -> Result<Vec<String>, String> {
    let mut cleaned: Vec<String> = Vec::new();
    for raw in tags {
        let t = raw.trim().to_ascii_lowercase();
        if !t.is_empty() && !cleaned.contains(&t) {
            cleaned.push(t);
        }
    }
    db.set_setting("visual_tag_custom_vocab", &cleaned)?;
    Ok(cleaned)
}

pub fn active_visual_tag_vocabulary(db: &Database) -> Vec<String> {
    let mut vocab: Vec<String> = DEFAULT_VISUAL_TAG_VOCABULARY
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    for custom in get_visual_tag_custom_vocab(db) {
        if !vocab.contains(&custom) {
            vocab.push(custom);
        }
    }
    vocab
}

pub fn get_vision_engine_mode(db: &Database) -> Result<String, String> {
    let raw = db
        .get_setting::<String>("vision_engine_mode")?
        .unwrap_or_else(|| VISION_MODE_AUTO.to_string());
    match raw.as_str() {
        VISION_MODE_AUTO | VISION_MODE_RUST_AI | VISION_MODE_FAST_RUST => Ok(raw),
        _ => Ok(VISION_MODE_AUTO.to_string()),
    }
}

pub fn set_vision_engine_mode(db: &Database, mode: &str) -> Result<VisionEngineStatus, String> {
    let normalized = match mode.trim() {
        VISION_MODE_AUTO => VISION_MODE_AUTO,
        VISION_MODE_RUST_AI => VISION_MODE_RUST_AI,
        VISION_MODE_FAST_RUST => VISION_MODE_FAST_RUST,
        other => return Err(format!("Unsupported vision engine mode: {other}")),
    };
    db.set_setting("vision_engine_mode", &normalized.to_string())?;
    get_vision_engine_status(db)
}

pub fn get_vision_engine_status(db: &Database) -> Result<VisionEngineStatus, String> {
    let mode = get_vision_engine_mode(db)?;
    let path = vision_model_path(db);
    let text_path = vision_text_model_path(db);
    let tok_path = vision_tokenizer_path(db);
    let ready = is_vision_model_ready(&path);
    let text_ready = is_text_model_ready(&text_path, &tok_path);
    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let text_bytes = std::fs::metadata(&text_path).map(|m| m.len()).unwrap_or(0)
        + std::fs::metadata(&tok_path).map(|m| m.len()).unwrap_or(0);

    let (active_engine, active_engine_label) = match mode.as_str() {
        VISION_MODE_RUST_AI => {
            if ready && text_ready {
                (
                    VISION_MODE_RUST_AI.to_string(),
                    "Native Rust Neural (SigLIP 2 Open-Vocab)".to_string(),
                )
            } else if ready {
                (
                    VISION_MODE_RUST_AI.to_string(),
                    "SigLIP 2 Vision (download Text Encoder for Open-Vocab)".to_string(),
                )
            } else {
                (
                    VISION_MODE_FAST_RUST.to_string(),
                    "SigLIP 2 (model not downloaded)".to_string(),
                )
            }
        }
        VISION_MODE_FAST_RUST => (
            VISION_MODE_FAST_RUST.to_string(),
            "Fast Built-in Vector (64-dim)".to_string(),
        ),
        _ => {
            if ready && text_ready {
                (
                    VISION_MODE_RUST_AI.to_string(),
                    "Native Rust Neural (SigLIP 2 Open-Vocab)".to_string(),
                )
            } else if ready {
                (
                    VISION_MODE_RUST_AI.to_string(),
                    "SigLIP 2 Vision (download Text Encoder for Open-Vocab)".to_string(),
                )
            } else {
                (
                    VISION_MODE_FAST_RUST.to_string(),
                    "Fast Built-in Vector (Download SigLIP 2 for Neural)".to_string(),
                )
            }
        }
    };

    Ok(VisionEngineStatus {
        mode,
        active_engine,
        active_engine_label,
        rust_model_ready: ready,
        rust_model_path: path.to_string_lossy().to_string(),
        rust_model_bytes: bytes,
        text_model_ready: text_ready,
        text_model_bytes: text_bytes,
    })
}

pub fn download_vision_model(db: &Database) -> Result<VisionEngineStatus, String> {
    download_vision_model_with_progress(db, None)
}

pub fn download_vision_model_with_progress(
    db: &Database,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<VisionEngineStatus, String> {
    let vision_dest = vision_model_path(db);
    let text_dest = vision_text_model_path(db);
    let tok_dest = vision_tokenizer_path(db);
    let res = (|| -> Result<(), String> {
        if let Some(parent) = vision_dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create vision model directory: {e}"))?;
        }
        if !is_vision_model_ready(&vision_dest) {
            let url = format!(
                "https://huggingface.co/{SIGLIP2_VISION_REPO}/resolve/main/{SIGLIP2_VISION_FILE}"
            );
            download_url_with_progress(
                "vision",
                &url,
                &vision_dest,
                1_000_000,
                "SigLIP 2 vision model",
                1,
                3,
                300,
                on_progress,
            )?;
        }
        if !std::fs::metadata(&text_dest)
            .map(|m| m.is_file() && m.len() > 1_000_000)
            .unwrap_or(false)
        {
            let url = format!(
                "https://huggingface.co/{SIGLIP2_VISION_REPO}/resolve/main/{SIGLIP2_TEXT_FILE}"
            );
            download_url_with_progress(
                "vision",
                &url,
                &text_dest,
                1_000_000,
                "SigLIP 2 open-vocab text encoder",
                2,
                3,
                600,
                on_progress,
            )?;
        }
        if !std::fs::metadata(&tok_dest)
            .map(|m| m.is_file() && m.len() > 10_000)
            .unwrap_or(false)
        {
            let url = format!(
                "https://huggingface.co/{SIGLIP2_VISION_REPO}/resolve/main/{SIGLIP2_TOKENIZER_FILE}"
            );
            download_url_with_progress(
                "vision",
                &url,
                &tok_dest,
                10_000,
                "SigLIP 2 tokenizer",
                3,
                3,
                120,
                on_progress,
            )?;
        }
        Ok(())
    })();
    clear_model_download_progress("vision", on_progress);
    res?;

    if let Some(lock) = RUST_VISION_MODEL.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }
    if let Some(lock) = RUST_TEXT_MODEL.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }
    if let Some(lock) = RUST_TEXT_TOKENIZER.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }

    get_vision_engine_status(db)
}

fn get_or_init_rust_text_model(model_path: &Path) -> Result<VisionTractRunnable, String> {
    use tract_onnx::prelude::*;

    let lock = RUST_TEXT_MODEL.get_or_init(|| Mutex::new(None));
    {
        let guard = lock
            .lock()
            .map_err(|e| format!("Text model lock poisoned: {e}"))?;
        if let Some((ref cached_path, ref plan)) = *guard {
            if cached_path == model_path {
                return Ok(Arc::clone(plan));
            }
        }
    }

    let plan = tract_onnx::onnx()
        .model_for_path(model_path)
        .map_err(|e| format!("Failed to parse SigLIP 2 text ONNX model: {e}"))?
        .with_input_fact(0, InferenceFact::dt_shape(i64::datum_type(), tvec![1, 64]))
        .map_err(|e| format!("Failed to bind SigLIP 2 text input shape: {e}"))?
        .into_optimized()
        .map_err(|e| format!("Failed to optimize SigLIP 2 text model: {e}"))?
        .into_runnable()
        .map_err(|e| format!("Failed to build runnable SigLIP 2 text plan: {e}"))?;

    let mut guard = lock
        .lock()
        .map_err(|e| format!("Text model lock poisoned: {e}"))?;
    *guard = Some((model_path.to_path_buf(), Arc::clone(&plan)));
    Ok(plan)
}

fn get_or_init_rust_tokenizer(tok_path: &Path) -> Result<Arc<tokenizers::Tokenizer>, String> {
    let lock = RUST_TEXT_TOKENIZER.get_or_init(|| Mutex::new(None));
    {
        let guard = lock
            .lock()
            .map_err(|e| format!("Tokenizer lock poisoned: {e}"))?;
        if let Some((ref cached_path, ref tok)) = *guard {
            if cached_path == tok_path {
                return Ok(Arc::clone(tok));
            }
        }
    }

    let tok = tokenizers::Tokenizer::from_file(tok_path)
        .map_err(|e| format!("Failed loading SigLIP 2 tokenizer: {e}"))?;
    let arc = Arc::new(tok);
    let mut guard = lock
        .lock()
        .map_err(|e| format!("Tokenizer lock poisoned: {e}"))?;
    *guard = Some((tok_path.to_path_buf(), Arc::clone(&arc)));
    Ok(arc)
}

fn encode_text_with_siglip2(
    plan: &VisionTractRunnable,
    tokenizer: &tokenizers::Tokenizer,
    prompt: &str,
) -> Result<Vec<f32>, String> {
    use tract_onnx::prelude::*;

    // SigLIP 2 expects lowercased prompts, EOS token, padded/truncated to 64 tokens.
    let lower = prompt.trim().to_ascii_lowercase();
    let encoding = tokenizer
        .encode(lower, true)
        .map_err(|e| format!("SigLIP 2 tokenization failed: {e}"))?;
    let pad_id = tokenizer
        .token_to_id("<pad>")
        .or_else(|| tokenizer.token_to_id("</s>"))
        .unwrap_or(0) as i64;
    let eos_id = tokenizer
        .token_to_id("</s>")
        .or_else(|| tokenizer.token_to_id("<eos>"))
        .map(|id| id as i64);

    let mut ids = vec![pad_id; 64];
    let raw_ids = encoding.get_ids();
    let copy_len = raw_ids.len().min(64);
    for (i, &tok_id) in raw_ids.iter().take(copy_len).enumerate() {
        ids[i] = tok_id as i64;
    }
    if let Some(eos) = eos_id {
        if copy_len < 64 && (copy_len == 0 || ids[copy_len - 1] != eos) {
            ids[copy_len] = eos;
        } else if copy_len == 64 {
            ids[63] = eos;
        }
    }

    let tensor = Tensor::from_shape(&[1, 64], &ids)
        .map_err(|e| format!("Failed creating text token tensor: {e}"))?;
    let outputs = plan
        .run(tvec!(tensor.into()))
        .map_err(|e| format!("SigLIP 2 text inference failed: {e}"))?;
    let chosen = outputs
        .iter()
        .find(|t| t.shape().len() == 2 && t.shape()[0] == 1 && t.shape()[1] >= 128)
        .or_else(|| outputs.last())
        .ok_or_else(|| "SigLIP 2 text model produced no output tensors.".to_string())?;
    let view = chosen
        .to_plain_array_view::<f32>()
        .map_err(|e| format!("Unexpected SigLIP 2 text output dtype: {e}"))?;
    Ok(l2_normalize(view.iter().copied().collect()))
}

fn get_or_compute_prompt_embeddings(
    db: &Database,
    vocab: &[String],
) -> Result<Vec<(String, Vec<f32>)>, String> {
    let text_path = vision_text_model_path(db);
    let tok_path = vision_tokenizer_path(db);
    if !is_text_model_ready(&text_path, &tok_path) {
        return Err(
            "SigLIP 2 open-vocabulary text encoder is not downloaded yet. Click Download SigLIP 2 Models in the sidebar."
                .to_string(),
        );
    }

    let mem_lock = SIGLIP2_PROMPT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache: HashMap<String, Vec<f32>> = {
        let mut guard = mem_lock.lock().map_err(|e| e.to_string())?;
        if guard.is_empty() {
            if let Ok(Some(persisted)) =
                db.get_setting::<HashMap<String, Vec<f32>>>("siglip2_prompt_embed_cache_v1")
            {
                *guard = persisted;
            }
        }
        guard.clone()
    };

    let missing: Vec<String> = vocab
        .iter()
        .filter(|tag| !cache.contains_key(*tag))
        .cloned()
        .collect();

    if !missing.is_empty() {
        let plan = get_or_init_rust_text_model(&text_path)?;
        let tokenizer = get_or_init_rust_tokenizer(&tok_path)?;
        for tag in missing {
            let prompt = format!("a photo of {tag}");
            if let Ok(vec) = encode_text_with_siglip2(&plan, &tokenizer, &prompt) {
                if !vec.is_empty() {
                    cache.insert(tag, vec);
                }
            }
        }
        if let Ok(mut guard) = mem_lock.lock() {
            *guard = cache.clone();
        }
        let _ = db.set_setting("siglip2_prompt_embed_cache_v1", &cache);
    }

    Ok(vocab
        .iter()
        .filter_map(|tag| cache.get(tag).map(|v| (tag.clone(), v.clone())))
        .collect())
}

/// Extracts open-vocabulary visual tags for a video using SigLIP 2 vision + text encoders,
/// saving top matches as reviewable `status = 'candidate'` tags in `media_tags` (never
/// overwriting user-accepted or dismissed tags).
pub fn extract_visual_tags_for_file(
    db: &Database,
    ffmpeg_path: &Path,
    file_key: &str,
    max_tags: usize,
) -> Result<usize, String> {
    let vision_path = vision_model_path(db);
    let text_path = vision_text_model_path(db);
    let tok_path = vision_tokenizer_path(db);
    if !is_vision_model_ready(&vision_path) || !is_text_model_ready(&text_path, &tok_path) {
        return Ok(0);
    }
    let cache_id = file_identity_for_cache(db, file_key);
    let cache_sig = visual_tags_cache_signature(db, max_tags);
    if let Some((size_bytes, mtime_ns)) = cache_id {
        if let Some(cached_cnt) = db
            .is_ai_extraction_cached(file_key, "visual_tags", &cache_sig, size_bytes, mtime_ns)
            .ok()
            .flatten()
        {
            return Ok(cached_cnt);
        }
    }

    // Ensure SigLIP 2 frame embeddings exist for this file
    let existing_vecs: Vec<Vec<f32>> = {
        let conn = db.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT vector_blob FROM media_embeddings
                 WHERE file_key = ?1 AND model_version = ?2",
            )
            .map_err(|e| e.to_string())?;
        let out = stmt
            .query_map(params![file_key, RUST_NEURAL_VISION_MODEL_VERSION], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|b| bytes_to_f32_slice(&b))
            .filter(|v| !v.is_empty())
            .collect();
        out
    };

    let frame_vecs = if existing_vecs.is_empty() {
        let _ = index_semantic_embeddings(db, ffmpeg_path, file_key)?;
        let conn = db.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT vector_blob FROM media_embeddings
                 WHERE file_key = ?1 AND model_version = ?2",
            )
            .map_err(|e| e.to_string())?;
        let out = stmt
            .query_map(params![file_key, RUST_NEURAL_VISION_MODEL_VERSION], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|b| bytes_to_f32_slice(&b))
            .filter(|v| !v.is_empty())
            .collect();
        out
    } else {
        existing_vecs
    };

    if frame_vecs.is_empty() {
        return Ok(0);
    }

    let dim = frame_vecs[0].len();
    let mut avg = vec![0.0f32; dim];
    let mut count = 0usize;
    for v in &frame_vecs {
        if v.len() == dim {
            for (a, &x) in avg.iter_mut().zip(v.iter()) {
                *a += x;
            }
            count += 1;
        }
    }
    if count == 0 {
        return Ok(0);
    }
    let video_emb = l2_normalize(avg);

    let vocab = active_visual_tag_vocabulary(db);
    let prompt_embs = get_or_compute_prompt_embeddings(db, &vocab)?;
    if prompt_embs.is_empty() {
        return Ok(0);
    }

    let mut scored: Vec<(String, f64)> = prompt_embs
        .iter()
        .filter_map(|(tag, pvec)| {
            if pvec.len() != video_emb.len() {
                return None;
            }
            let sim: f32 = video_emb.iter().zip(pvec.iter()).map(|(a, b)| a * b).sum();
            Some((tag.clone(), sim as f64))
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    // SigLIP 2 cosine similarities for matching text-image pairs typically cluster around 0.08..0.25+.
    // Compute relative z-score / margin above median so only genuinely distinctive concepts are proposed.
    let median = scored.get(scored.len() / 2).map(|(_, s)| *s).unwrap_or(0.0);
    let min_score = (median + 0.035).max(0.06);

    let asset_id: String = {
        let conn = db.lock_conn()?;
        match conn
            .query_row(
                "SELECT asset_id FROM media_files WHERE file_key = ?1",
                params![file_key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
        {
            Some(a) => a,
            None => return Ok(0),
        }
    };

    // Never overwrite already active or user-dismissed/rejected tags
    let existing_tags: HashSet<String> = {
        let conn = db.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT t.name FROM media_tags mt
                 JOIN tags t ON t.id = mt.tag_id
                 WHERE mt.asset_id = ?1 AND mt.status IN ('active', 'dismissed', 'rejected')",
            )
            .map_err(|e| e.to_string())?;
        let out = stmt
            .query_map(params![&asset_id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        out
    };

    let now = Utc::now().timestamp();
    let mut inserted = 0usize;
    for (tag_name, raw_sim) in scored.into_iter().take(max_tags.clamp(1, 10)) {
        if raw_sim < min_score {
            break;
        }
        let (norm_tag, _, _) = crate::organize::parse_tag_parts(&tag_name);
        if norm_tag.is_empty() || existing_tags.contains(&norm_tag.to_ascii_lowercase()) {
            continue;
        }
        let tag_id = crate::organize::create_or_get_tag(db, &norm_tag, None)?.id;
        // Map raw SigLIP 2 cosine (0.06..0.28) to an intuitive 0.55..0.98 confidence
        let conf = (0.55 + ((raw_sim - 0.06) / 0.22).clamp(0.0, 1.0) * 0.43).clamp(0.50, 0.99);
        let conn = db.lock_conn()?;
        conn.execute(
            "INSERT INTO media_tags (asset_id, tag_id, source, confidence, status, created_at, updated_at)
             VALUES (?1, ?2, 'ai_vision', ?3, 'candidate', ?4, ?4)
             ON CONFLICT(asset_id, tag_id) DO UPDATE SET
                confidence = excluded.confidence,
                updated_at = excluded.updated_at
             WHERE media_tags.status = 'candidate'",
            params![asset_id, tag_id, conf, now],
        )
        .map_err(|e| e.to_string())?;
        inserted += 1;
    }

    if let Some((size_bytes, mtime_ns)) = cache_id {
        let _ = db.upsert_ai_extraction_cache(
            file_key,
            "visual_tags",
            &cache_sig,
            size_bytes,
            mtime_ns,
            inserted,
        );
    }
    Ok(inserted)
}

/// Lists candidate and active tag names currently recorded for an asset (highest confidence first).
pub fn list_extracted_tags_for_asset(db: &Database, asset_id: &str, limit: usize) -> Vec<String> {
    list_extracted_tags_with_sources_for_asset(db, asset_id, limit)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// Lists `(tag_name, source)` pairs currently recorded for an asset (highest confidence first).
pub fn list_extracted_tags_with_sources_for_asset(
    db: &Database,
    asset_id: &str,
    limit: usize,
) -> Vec<(String, String)> {
    let Ok(conn) = db.lock_conn() else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT t.name, mt.source
         FROM media_tags mt
         JOIN tags t ON t.id = mt.tag_id
         WHERE mt.asset_id = ?1 AND mt.status IN ('candidate', 'active')
         ORDER BY mt.confidence DESC, mt.updated_at DESC
         LIMIT ?2",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(params![asset_id, limit as i64], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

fn get_or_init_rust_vision_model(model_path: &Path) -> Result<VisionTractRunnable, String> {
    use tract_onnx::prelude::*;

    let lock = RUST_VISION_MODEL.get_or_init(|| Mutex::new(None));
    {
        let guard = lock
            .lock()
            .map_err(|e| format!("Vision model lock poisoned: {e}"))?;
        if let Some((ref cached_path, ref plan)) = *guard {
            if cached_path == model_path {
                return Ok(Arc::clone(plan));
            }
        }
    }

    let plan = tract_onnx::onnx()
        .model_for_path(model_path)
        .map_err(|e| format!("Failed to parse SigLIP 2 ONNX model: {e}"))?
        .with_input_fact(
            0,
            InferenceFact::dt_shape(f32::datum_type(), tvec![1, 3, 224, 224]),
        )
        .map_err(|e| format!("Failed to bind SigLIP 2 input shape: {e}"))?
        .into_optimized()
        .map_err(|e| format!("Failed to optimize SigLIP 2 model: {e}"))?
        .into_runnable()
        .map_err(|e| format!("Failed to build runnable SigLIP 2 plan: {e}"))?;

    let mut guard = lock
        .lock()
        .map_err(|e| format!("Vision model lock poisoned: {e}"))?;
    *guard = Some((model_path.to_path_buf(), Arc::clone(&plan)));
    Ok(plan)
}

fn encode_image_with_siglip2(
    plan: &VisionTractRunnable,
    img: &image::DynamicImage,
) -> Result<Vec<f32>, String> {
    use tract_onnx::prelude::*;

    let rgb = img
        .resize_exact(224, 224, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let plane = 224 * 224;
    let mut data = vec![0.0f32; 3 * plane];
    for y in 0..224usize {
        for x in 0..224usize {
            let p = rgb.get_pixel(x as u32, y as u32).0;
            let idx = y * 224 + x;
            // SigLIP 2 normalization: scale [0, 255] -> [-1.0, 1.0]
            data[idx] = (p[0] as f32 / 127.5) - 1.0;
            data[plane + idx] = (p[1] as f32 / 127.5) - 1.0;
            data[2 * plane + idx] = (p[2] as f32 / 127.5) - 1.0;
        }
    }
    let tensor = Tensor::from_shape(&[1, 3, 224, 224], &data)
        .map_err(|e| format!("Failed to create image tensor: {e}"))?;
    let outputs = plan
        .run(tvec!(tensor.into()))
        .map_err(|e| format!("SigLIP 2 inference failed: {e}"))?;

    // SigLIP 2 outputs [last_hidden_state, pooler_output]; prefer the 2D [1, D] pooled vector.
    let chosen = outputs
        .iter()
        .find(|t| t.shape().len() == 2 && t.shape()[0] == 1 && t.shape()[1] >= 128)
        .or_else(|| outputs.last())
        .ok_or_else(|| "SigLIP 2 model produced no output tensors.".to_string())?;
    let view = chosen
        .to_plain_array_view::<f32>()
        .map_err(|e| format!("Unexpected SigLIP 2 output dtype: {e}"))?;
    Ok(l2_normalize(view.iter().copied().collect()))
}

type NeuralFrameEmbeddings = (String, usize, Vec<(f64, Vec<f32>)>);

fn compute_rust_neural_frame_embeddings(
    model_path: &Path,
    frames: &[crate::analysis::SampledFrame],
) -> Result<NeuralFrameEmbeddings, String> {
    let plan = get_or_init_rust_vision_model(model_path)?;
    let mut out = Vec::new();
    let mut dims = 0usize;
    // Sample up to 4 representative frames per video for fast CPU neural embedding
    let step = (frames.len() / 4).max(1);
    for f in frames.iter().step_by(step).take(4) {
        if let Ok(img) = image::open(&f.path) {
            let v = encode_image_with_siglip2(&plan, &img)?;
            if !v.is_empty() {
                dims = v.len();
                out.push((f.timestamp_secs, v));
            }
        }
    }
    if out.is_empty() {
        return Err("No readable frames for neural vision embedding.".to_string());
    }
    Ok((RUST_NEURAL_VISION_MODEL_VERSION.to_string(), dims, out))
}

pub fn index_semantic_embeddings(
    db: &Database,
    ffmpeg_path: &Path,
    file_key: &str,
) -> Result<usize, String> {
    let frames = extract_sampled_frames(
        db,
        ffmpeg_path,
        file_key,
        &SamplingMode::Percentage { count: 8 },
    )?;
    if frames.is_empty() {
        return Ok(0);
    }

    let mode = get_vision_engine_mode(db)?;
    let model_path = vision_model_path(db);
    let mut neural_result: Option<NeuralFrameEmbeddings> = None;

    // 1. Native cross-platform Rust neural vision encoder (SigLIP 2 ONNX via tract-onnx)
    if mode == VISION_MODE_RUST_AI || mode == VISION_MODE_AUTO {
        let mut ready = is_vision_model_ready(&model_path);
        if !ready && mode == VISION_MODE_RUST_AI {
            ready = download_vision_model(db)?.rust_model_ready;
        }
        if ready {
            match compute_rust_neural_frame_embeddings(&model_path, &frames) {
                Ok(res) => neural_result = Some(res),
                Err(err) => {
                    if mode == VISION_MODE_RUST_AI {
                        return Err(err);
                    }
                }
            }
        }
    }

    // 2. Fallback: optional Python OpenCLIP worker (auto mode) or built-in 64-dim visual vector
    let (model_version, dims, vectors): (String, usize, Vec<(f64, Vec<f32>)>) =
        if let Some(res) = neural_result {
            res
        } else if mode == VISION_MODE_AUTO {
            let frame_paths: Vec<String> = frames.iter().map(|f| f.path.clone()).collect();
            if let Some(res) =
                try_run_ml_worker("embed_images", serde_json::json!({ "frames": frame_paths }))
            {
                let mv = res
                    .get("model_version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("clip_onnx_v1")
                    .to_string();
                let arr = res
                    .get("embeddings")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let mut out = Vec::new();
                let mut d = 0usize;
                for (i, item) in arr.into_iter().enumerate() {
                    let vec: Vec<f32> = item
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_f64().map(|f| f as f32))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !vec.is_empty() {
                        d = vec.len();
                        let ts = frames.get(i).map(|f| f.timestamp_secs).unwrap_or(0.0);
                        out.push((ts, l2_normalize(vec)));
                    }
                }
                if !out.is_empty() {
                    (mv, d, out)
                } else {
                    compute_rust_frame_embeddings(&frames)
                }
            } else {
                compute_rust_frame_embeddings(&frames)
            }
        } else {
            compute_rust_frame_embeddings(&frames)
        };

    let now = Utc::now().timestamp();
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM media_embeddings WHERE file_key = ?1 AND model_version = ?2",
        params![file_key, model_version],
    )
    .map_err(|e| e.to_string())?;

    for (ts, vec) in &vectors {
        let blob = f32_slice_to_bytes(vec);
        tx.execute(
            "INSERT INTO media_embeddings (id, file_key, timestamp_secs, model_version, dimensions, vector_blob, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                Uuid::new_v4().to_string(),
                file_key,
                ts,
                model_version,
                dims as i64,
                blob,
                now
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute(
        "UPDATE media_files SET analysis_level = MAX(analysis_level, 4) WHERE file_key = ?1",
        params![file_key],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(vectors.len())
}

/// Mark a suggested tag as rejected on an asset so Learn-from-Your-Tags never suggests it again.
pub fn dismiss_tag_suggestion(db: &Database, asset_id: &str, tag_name: &str) -> Result<(), String> {
    let tag = crate::organize::create_or_get_tag(db, tag_name, None)?;
    let now = Utc::now().timestamp();
    let conn = db.lock_conn()?;
    conn.execute(
        "INSERT INTO media_tags (asset_id, tag_id, source, confidence, status, created_at, updated_at)
         VALUES (?1, ?2, 'manual', 1.0, 'rejected', ?3, ?3)
         ON CONFLICT(asset_id, tag_id) DO UPDATE SET
            status = 'rejected',
            source = 'manual',
            updated_at = excluded.updated_at",
        params![asset_id, tag.id, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn tokenize_filename_for_similarity(filename: &str) -> HashSet<String> {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "from", "video", "clip", "movie", "final", "copy", "edit",
        "1080p", "2160p", "720p", "480p", "x264", "x265", "h264", "h265", "hevc", "av1", "mp4",
        "mkv", "mov", "avi", "img", "vid", "dsc", "rec", "new",
    ];
    stem.split(|c: char| !c.is_alphanumeric())
        .map(|s| s.to_lowercase())
        .filter(|tok| {
            tok.chars().count() >= 3
                && !tok.chars().all(|c| c.is_ascii_digit())
                && !STOP.contains(&tok.as_str())
        })
        .collect()
}

fn average_embeddings_by_file(
    rows: &[(String, String, Vec<u8>)],
) -> HashMap<(String, String), Vec<f32>> {
    let mut accum: HashMap<(String, String), (Vec<f32>, usize)> = HashMap::new();
    for (fkey, model_ver, blob) in rows {
        let vec = bytes_to_f32_slice(blob);
        if vec.is_empty() {
            continue;
        }
        let entry = accum
            .entry((fkey.clone(), model_ver.clone()))
            .or_insert_with(|| (vec![0.0f32; vec.len()], 0));
        if entry.0.len() == vec.len() {
            for (a, b) in entry.0.iter_mut().zip(vec.iter()) {
                *a += *b;
            }
            entry.1 += 1;
        }
    }
    accum
        .into_iter()
        .map(|(k, (mut sum, cnt))| {
            if cnt > 0 {
                let inv = 1.0 / (cnt as f32);
                for x in &mut sum {
                    *x *= inv;
                }
            }
            (k, l2_normalize(sum))
        })
        .collect()
}

/// Suggest tags for `target_file_keys` by learning from tags the user previously assigned
/// across the catalog (visual k-NN embeddings, perceptual similarity edges, tag co-occurrence,
/// shared folder/filename tokens, and shared OCR/face detections).
pub fn suggest_tags_from_user_history(
    db: &Database,
    ffmpeg_path: Option<&Path>,
    target_file_keys: &[String],
    auto_index_visual: bool,
    limit_per_file: usize,
) -> Result<Vec<TagSuggestionRecord>, String> {
    if target_file_keys.is_empty() {
        return Ok(Vec::new());
    }

    // 1. Optional on-demand visual indexing for targets & tagged reference videos
    if auto_index_visual {
        if let Some(ff) = ffmpeg_path {
            let preferred_model = if is_vision_model_ready(&vision_model_path(db))
                && get_vision_engine_mode(db).unwrap_or_default() != VISION_MODE_FAST_RUST
            {
                RUST_NEURAL_VISION_MODEL_VERSION
            } else {
                RUST_EMBEDDING_MODEL_VERSION
            };

            let indexed_keys: HashSet<String> = {
                let conn = db.lock_conn()?;
                let mut stmt = conn
                    .prepare(
                        "SELECT DISTINCT file_key FROM media_embeddings WHERE model_version = ?1",
                    )
                    .map_err(|e| e.to_string())?;
                let res = stmt
                    .query_map(params![preferred_model], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?
                    .flatten()
                    .collect();
                res
            };

            // Index target files missing embeddings (capped at 40 per run to stay responsive)
            for fk in target_file_keys
                .iter()
                .filter(|k| !indexed_keys.contains(*k))
                .take(40)
            {
                let _ = index_semantic_embeddings(db, ff, fk);
            }

            // Also ensure up to 40 manually tagged reference files have embeddings for comparison
            let tagged_ref_keys: Vec<String> = {
                let conn = db.lock_conn()?;
                let mut stmt = conn
                    .prepare(
                        "SELECT DISTINCT mf.file_key
                         FROM media_files mf
                         JOIN media_tags mt ON mt.asset_id = mf.asset_id
                         JOIN file_locations fl ON fl.file_key = mf.file_key AND fl.is_current = 1 AND fl.is_online = 1
                         WHERE mt.status = 'active'
                         LIMIT 60",
                    )
                    .map_err(|e| e.to_string())?;
                let res = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?
                    .flatten()
                    .collect();
                res
            };
            for fk in tagged_ref_keys
                .into_iter()
                .filter(|k| !indexed_keys.contains(k))
                .take(40)
            {
                let _ = index_semantic_embeddings(db, ff, &fk);
            }
        }
    }

    // 2. Load catalog metadata, tags, embeddings, similarity edges, OCR, and faces from SQLite
    #[derive(Clone)]
    struct FileMeta {
        file_key: String,
        asset_id: String,
        path: String,
        filename: String,
        parent_dir: String,
        tokens: HashSet<String>,
    }

    let (
        file_metas,
        active_tags_by_asset,
        rejected_tags_by_asset,
        avg_embeddings,
        sim_edges,
        ocr_by_file,
        faces_by_file,
    ) = {
        let conn = db.lock_conn()?;

        let mut fstmt = conn
            .prepare(
                "SELECT mf.file_key, mf.asset_id, fl.path, fl.filename, fl.parent_dir
                 FROM media_files mf
                 JOIN file_locations fl ON fl.file_key = mf.file_key AND fl.is_current = 1",
            )
            .map_err(|e| e.to_string())?;
        let mut metas: HashMap<String, FileMeta> = HashMap::new();
        for row in fstmt
            .query_map([], |r| {
                let fname: String = r.get(3)?;
                Ok(FileMeta {
                    file_key: r.get(0)?,
                    asset_id: r.get(1)?,
                    path: r.get(2)?,
                    tokens: tokenize_filename_for_similarity(&fname),
                    filename: fname,
                    parent_dir: r.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?
            .flatten()
        {
            metas.insert(row.file_key.clone(), row);
        }
        drop(fstmt);

        let mut tstmt = conn
            .prepare(
                "SELECT mt.asset_id, t.name, mt.source, mt.status
                 FROM media_tags mt
                 JOIN tags t ON t.id = mt.tag_id",
            )
            .map_err(|e| e.to_string())?;
        let mut active_tags: HashMap<String, Vec<(String, f64)>> = HashMap::new();
        let mut rejected_tags: HashMap<String, HashSet<String>> = HashMap::new();
        for (aid, tname, src, status) in tstmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .flatten()
        {
            if status == "rejected" {
                rejected_tags
                    .entry(aid)
                    .or_default()
                    .insert(tname.to_ascii_lowercase());
            } else if status == "active" {
                let w = if matches!(
                    src.as_str(),
                    "manual" | "ai_vision_accepted" | "ocr_watermark"
                ) {
                    1.0
                } else {
                    0.55
                };
                active_tags.entry(aid).or_default().push((tname, w));
            }
        }
        drop(tstmt);

        let mut estmt = conn
            .prepare("SELECT file_key, model_version, vector_blob FROM media_embeddings")
            .map_err(|e| e.to_string())?;
        let raw_embs: Vec<(String, String, Vec<u8>)> = estmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();
        drop(estmt);
        let avg_embs = average_embeddings_by_file(&raw_embs);

        let mut sstmt = conn
            .prepare(
                "SELECT file_key_a, file_key_b, confidence
                 FROM similarity_edges
                 WHERE review_status != 'dismissed' AND confidence >= 0.75",
            )
            .map_err(|e| e.to_string())?;
        let mut edges: HashMap<String, Vec<(String, f64)>> = HashMap::new();
        for (a, b, sc) in sstmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .flatten()
        {
            edges.entry(a.clone()).or_default().push((b.clone(), sc));
            edges.entry(b).or_default().push((a, sc));
        }
        drop(sstmt);

        let mut ostmt = conn
            .prepare(
                "SELECT file_key, normalized_text
                 FROM ocr_detections
                 WHERE classification != 'subtitle' AND confidence >= 0.60",
            )
            .map_err(|e| e.to_string())?;
        let mut ocr_map: HashMap<String, HashSet<String>> = HashMap::new();
        for (fk, txt) in ostmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .flatten()
        {
            let clean = strip_subtitle_markup(&txt).to_ascii_lowercase();
            if !clean.is_empty() && !clean.starts_with("[persistent_overlay") {
                ocr_map.entry(fk).or_default().insert(clean);
            }
        }
        drop(ostmt);

        let mut facestmt = conn
            .prepare(
                "SELECT fo.file_key, fo.group_id
                 FROM face_observations fo
                 JOIN face_groups fg ON fg.id = fo.group_id
                 WHERE fo.is_excluded = 0 AND fg.is_unassigned = 0 AND fg.is_excluded = 0",
            )
            .map_err(|e| e.to_string())?;
        let mut face_map: HashMap<String, HashSet<String>> = HashMap::new();
        for (fk, gid) in facestmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .flatten()
        {
            face_map.entry(fk).or_default().insert(gid);
        }
        drop(facestmt);

        (
            metas,
            active_tags,
            rejected_tags,
            avg_embs,
            edges,
            ocr_map,
            face_map,
        )
    };

    // Build global tag co-occurrence matrix from all tagged assets
    let mut tag_doc_freq: HashMap<String, usize> = HashMap::new();
    let mut co_occur: HashMap<(String, String), usize> = HashMap::new();
    for tags in active_tags_by_asset.values() {
        let unique: Vec<String> = tags
            .iter()
            .map(|(n, _)| n.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for t in &unique {
            *tag_doc_freq.entry(t.clone()).or_insert(0) += 1;
        }
        for i in 0..unique.len() {
            for j in 0..unique.len() {
                if i != j {
                    *co_occur
                        .entry((unique[i].clone(), unique[j].clone()))
                        .or_insert(0) += 1;
                }
            }
        }
    }

    // Collect tagged reference files
    let tagged_refs: Vec<&FileMeta> = file_metas
        .values()
        .filter(|m| {
            active_tags_by_asset
                .get(&m.asset_id)
                .map(|v| !v.is_empty())
                .unwrap_or(false)
        })
        .collect();

    if tagged_refs.is_empty() {
        return Ok(Vec::new());
    }

    let model_priority = [
        RUST_NEURAL_VISION_MODEL_VERSION,
        "openclip_vit_b32_v1",
        "clip_onnx_v1",
        RUST_EMBEDDING_MODEL_VERSION,
    ];

    let mut all_suggestions: Vec<TagSuggestionRecord> = Vec::new();
    let cap = limit_per_file.clamp(1, 20);

    for target_fk in target_file_keys {
        let Some(target) = file_metas.get(target_fk) else {
            continue;
        };
        let existing_active: HashSet<String> = active_tags_by_asset
            .get(&target.asset_id)
            .map(|v| v.iter().map(|(n, _)| n.to_ascii_lowercase()).collect())
            .unwrap_or_default();
        let existing_rejected: HashSet<String> = rejected_tags_by_asset
            .get(&target.asset_id)
            .cloned()
            .unwrap_or_default();

        // Accumulator per candidate tag:
        // (signal_scores, reasons, example_filenames, signal_kinds)
        #[derive(Default)]
        struct CandAcc {
            scores: Vec<f64>,
            reasons: Vec<String>,
            examples: Vec<String>,
            signals: Vec<String>,
        }
        let mut cands: HashMap<String, CandAcc> = HashMap::new();
        let mut add_signal = |tag_name: &str,
                              sig_score: f64,
                              sig_kind: &str,
                              reason: String,
                              example: Option<&str>| {
            let low = tag_name.to_ascii_lowercase();
            if existing_active.contains(&low) || existing_rejected.contains(&low) {
                return;
            }
            let acc = cands.entry(tag_name.to_string()).or_default();
            acc.scores.push(sig_score.clamp(0.0, 0.98));
            if !acc.signals.iter().any(|s| s == sig_kind) {
                acc.signals.push(sig_kind.to_string());
            }
            if !acc.reasons.iter().any(|r| r == &reason) && acc.reasons.len() < 3 {
                acc.reasons.push(reason);
            }
            if let Some(ex) = example {
                if !acc.examples.iter().any(|e| e == ex) && acc.examples.len() < 3 {
                    acc.examples.push(ex.to_string());
                }
            }
        };

        // Signal A: Visual k-NN similarity using highest-priority shared embedding model
        let chosen_model = model_priority.iter().copied().find(|mv| {
            avg_embeddings.contains_key(&(target.file_key.clone(), (*mv).to_string()))
                && tagged_refs.iter().any(|r| {
                    r.file_key != target.file_key
                        && avg_embeddings.contains_key(&(r.file_key.clone(), (*mv).to_string()))
                })
        });

        if let Some(mv) = chosen_model {
            if let Some(tvec) = avg_embeddings.get(&(target.file_key.clone(), mv.to_string())) {
                let is_neural = mv != RUST_EMBEDDING_MODEL_VERSION;
                let min_sim = if is_neural { 0.68 } else { 0.88 };
                let mut neighbors: Vec<(&FileMeta, f64)> = tagged_refs
                    .iter()
                    .filter(|r| r.file_key != target.file_key)
                    .filter_map(|r| {
                        let rvec = avg_embeddings.get(&(r.file_key.clone(), mv.to_string()))?;
                        let sim = dot(tvec, rvec) as f64;
                        if sim >= min_sim {
                            Some((*r, sim))
                        } else {
                            None
                        }
                    })
                    .collect();
                neighbors
                    .sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                neighbors.truncate(8);

                let mut tag_vis_votes: HashMap<String, (f64, usize, Vec<String>)> = HashMap::new();
                for (nb, sim) in &neighbors {
                    if let Some(nb_tags) = active_tags_by_asset.get(&nb.asset_id) {
                        for (tname, tw) in nb_tags {
                            let e =
                                tag_vis_votes
                                    .entry(tname.clone())
                                    .or_insert((0.0, 0, Vec::new()));
                            e.0 = e.0.max(sim * tw);
                            e.1 += 1;
                            if e.2.len() < 3 {
                                e.2.push(nb.filename.clone());
                            }
                        }
                    }
                }
                for (tname, (best_sim, cnt, exs)) in tag_vis_votes {
                    let boost = if cnt >= 2 { 0.08 } else { 0.0 };
                    let weight = if is_neural {
                        (best_sim * 0.95 + boost).min(0.96)
                    } else {
                        ((best_sim - 0.5) * 1.15 + boost).clamp(0.40, 0.78)
                    };
                    let lbl = if is_neural {
                        format!(
                            "Visually similar (SigLIP 2) to {} tagged video{} ({:.0}%)",
                            cnt,
                            if cnt == 1 { "" } else { "s" },
                            best_sim * 100.0
                        )
                    } else {
                        format!(
                            "Visually similar to {} tagged video{} ({:.0}%)",
                            cnt,
                            if cnt == 1 { "" } else { "s" },
                            best_sim * 100.0
                        )
                    };
                    add_signal(
                        &tname,
                        weight,
                        "visual",
                        lbl,
                        exs.first().map(String::as_str),
                    );
                }
            }
        }

        // Signal B: Perceptual / Duplicate similarity edges
        if let Some(edge_list) = sim_edges.get(&target.file_key) {
            for (other_fk, sc) in edge_list {
                if let Some(other) = file_metas.get(other_fk) {
                    if let Some(other_tags) = active_tags_by_asset.get(&other.asset_id) {
                        for (tname, tw) in other_tags {
                            add_signal(
                                tname,
                                (sc * 0.90 * tw).min(0.95),
                                "perceptual",
                                format!(
                                    "Matches similar video \"{}\" ({:.0}%)",
                                    other.filename,
                                    sc * 100.0
                                ),
                                Some(&other.filename),
                            );
                        }
                    }
                }
            }
        }

        // Signal C: Tag co-occurrence from user's own tagging history
        if let Some(target_tags) = active_tags_by_asset.get(&target.asset_id) {
            for (src_tag, _) in target_tags {
                let src_freq = tag_doc_freq.get(src_tag).copied().unwrap_or(0);
                if src_freq < 2 {
                    continue;
                }
                for ((a, b), &co_cnt) in &co_occur {
                    if a == src_tag && co_cnt >= 2 {
                        let prob = (co_cnt as f64) / (src_freq as f64);
                        if prob >= 0.45 {
                            add_signal(
                                b,
                                (prob * 0.85).min(0.88),
                                "cooccurrence",
                                format!(
                                    "Often paired with \"{}\" ({}/{} videos)",
                                    src_tag, co_cnt, src_freq
                                ),
                                None,
                            );
                        }
                    }
                }
            }
        }

        // Signal D: Shared folder, filename tokens, OCR watermark, or face group
        let target_ocr = ocr_by_file.get(&target.file_key);
        let target_faces = faces_by_file.get(&target.file_key);
        let mut folder_tag_counts: HashMap<String, (usize, Option<String>)> = HashMap::new();
        let mut folder_tagged_total = 0usize;

        for r in &tagged_refs {
            if r.file_key == target.file_key {
                continue;
            }
            let Some(r_tags) = active_tags_by_asset.get(&r.asset_id) else {
                continue;
            };

            // Same folder siblings
            if !target.parent_dir.is_empty() && r.parent_dir == target.parent_dir {
                folder_tagged_total += 1;
                for (tname, _) in r_tags {
                    let e = folder_tag_counts
                        .entry(tname.clone())
                        .or_insert((0, Some(r.filename.clone())));
                    e.0 += 1;
                }
            }

            // Shared filename tokens (>= 2 meaningful shared words)
            if !target.tokens.is_empty() && !r.tokens.is_empty() {
                let shared = target.tokens.intersection(&r.tokens).count();
                if shared >= 2 {
                    let jaccard = (shared as f64)
                        / (target.tokens.len() + r.tokens.len() - shared).max(1) as f64;
                    if jaccard >= 0.33 {
                        for (tname, tw) in r_tags {
                            add_signal(
                                tname,
                                (0.45 + jaccard * 0.40) * tw,
                                "filename",
                                format!("Similar filename to \"{}\"", r.filename),
                                Some(&r.filename),
                            );
                        }
                    }
                }
            }

            // Shared OCR watermark
            if let (Some(t_ocr), Some(r_ocr)) = (target_ocr, ocr_by_file.get(&r.file_key)) {
                if let Some(shared_wm) = t_ocr.intersection(r_ocr).next() {
                    for (tname, tw) in r_tags {
                        add_signal(
                            tname,
                            0.82 * tw,
                            "ocr",
                            format!("Same detected watermark \"{shared_wm}\""),
                            Some(&r.filename),
                        );
                    }
                }
            }

            // Shared labeled person / face group
            if let (Some(t_faces), Some(r_faces)) = (target_faces, faces_by_file.get(&r.file_key)) {
                if t_faces.intersection(r_faces).next().is_some() {
                    for (tname, tw) in r_tags {
                        add_signal(
                            tname,
                            0.78 * tw,
                            "face",
                            format!("Same person detected as \"{}\"", r.filename),
                            Some(&r.filename),
                        );
                    }
                }
            }
        }

        if folder_tagged_total >= 2 {
            for (tname, (cnt, ex)) in folder_tag_counts {
                let ratio = (cnt as f64) / (folder_tagged_total as f64);
                if cnt >= 2 && ratio >= 0.50 {
                    add_signal(
                        &tname,
                        (0.42 + ratio * 0.38).min(0.80),
                        "folder",
                        format!(
                            "Used on {}/{} tagged files in same folder",
                            cnt, folder_tagged_total
                        ),
                        ex.as_deref(),
                    );
                }
            }
        }

        let mut file_recs: Vec<TagSuggestionRecord> = cands
            .into_iter()
            .filter_map(|(tag_name, acc)| {
                // Combine independent evidence scores smoothly: 1 - prod(1 - s_i)
                let combined = 1.0
                    - acc
                        .scores
                        .iter()
                        .fold(1.0f64, |p, &s| p * (1.0 - s.clamp(0.0, 0.98)));
                if combined < 0.40 {
                    return None;
                }
                Some(TagSuggestionRecord {
                    file_key: target.file_key.clone(),
                    asset_id: target.asset_id.clone(),
                    path: target.path.clone(),
                    filename: target.filename.clone(),
                    tag_name,
                    score: combined.min(0.99),
                    reason: acc.reasons.join(" · "),
                    matched_examples: acc.examples,
                    signals: acc.signals,
                })
            })
            .collect();

        file_recs.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.tag_name.cmp(&b.tag_name))
        });
        file_recs.truncate(cap);
        all_suggestions.extend(file_recs);
    }

    all_suggestions.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(all_suggestions)
}

fn compute_rust_frame_embeddings(
    frames: &[crate::analysis::SampledFrame],
) -> (String, usize, Vec<(f64, Vec<f32>)>) {
    let mut out = Vec::new();
    for f in frames {
        if let Ok(img) = image::open(&f.path) {
            let v = encode_visual_concept_vector(&img);
            out.push((f.timestamp_secs, v));
        }
    }
    (
        RUST_EMBEDDING_MODEL_VERSION.to_string(),
        RUST_EMBEDDING_DIMS,
        out,
    )
}

/// Pure-Rust 64-dim visual concept vector (color regions, brightness, blue/ocean, white/snow, dark/night, green/nature, screen-text edges).
fn encode_visual_concept_vector(img: &image::DynamicImage) -> Vec<f32> {
    let rgb = img
        .resize_exact(32, 32, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let mut v = vec![0.0f32; RUST_EMBEDDING_DIMS];
    let mut n = 0.0f32;

    for y in 0..32u32 {
        for x in 0..32u32 {
            let p = rgb.get_pixel(x, y).0;
            let r = p[0] as f32 / 255.0;
            let g = p[1] as f32 / 255.0;
            let b = p[2] as f32 / 255.0;
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            let sat = r.max(g).max(b) - r.min(g).min(b);

            // Spatial 4x4 grid color/luma (indices 0..48)
            let gx = (x / 8) as usize;
            let gy = (y / 8) as usize;
            let cell = (gy * 4 + gx) * 3;
            v[cell] += r;
            v[cell + 1] += g;
            v[cell + 2] += b;

            // Semantic visual concept bins (48..64)
            if b > r + 0.10 && b > g + 0.03 {
                v[48] += 1.0;
            } // ocean / sky blue
            if luma > 0.78 && sat < 0.18 {
                v[49] += 1.0;
            } // snow / white / bright UI
            if luma < 0.20 {
                v[50] += 1.0;
            } // night / dark
            if g > r + 0.08 && g > b + 0.05 {
                v[51] += 1.0;
            } // forest / nature green
            if r > g + 0.12 && r > b + 0.12 {
                v[52] += 1.0;
            } // warm / sunset / skin
            if sat < 0.08 && luma > 0.12 && luma < 0.88 {
                v[53] += 1.0;
            } // neutral gray / code editor

            if x + 1 < 32 {
                let pr = rgb.get_pixel(x + 1, y).0;
                let edge = ((p[0] as i32 - pr[0] as i32).abs()
                    + (p[1] as i32 - pr[1] as i32).abs()
                    + (p[2] as i32 - pr[2] as i32).abs()) as f32
                    / 765.0;
                if edge > 0.20 {
                    v[54] += 1.0; // sharp edges (screen recordings, text, UI)
                }
                if y >= 22 && edge > 0.25 && luma > 0.65 {
                    v[55] += 1.0; // bottom subtitle-like bright text region
                }
            }
            n += 1.0;
        }
    }
    if n > 0.0 {
        for x in &mut v {
            *x /= n;
        }
    }
    l2_normalize(v)
}

fn encode_query_to_rust_vector(query: &str) -> Vec<f32> {
    let q = query.to_ascii_lowercase();
    let mut v = vec![0.05f32; RUST_EMBEDDING_DIMS];
    if q.contains("ocean")
        || q.contains("sea")
        || q.contains("water")
        || q.contains("sky")
        || q.contains("海")
    {
        v[48] += 3.0;
        // Blue tint in lower/upper bands
        for cell in (0..48).step_by(3) {
            v[cell + 2] += 0.8;
        }
    }
    if q.contains("snow")
        || q.contains("ski")
        || q.contains("mountain")
        || q.contains("winter")
        || q.contains("雪")
    {
        v[49] += 3.5;
        for cell in (0..48).step_by(3) {
            v[cell] += 0.6;
            v[cell + 1] += 0.6;
            v[cell + 2] += 0.65;
        }
    }
    if q.contains("night") || q.contains("dark") || q.contains("evening") || q.contains("夜") {
        v[50] += 3.5;
    }
    if q.contains("forest")
        || q.contains("tree")
        || q.contains("grass")
        || q.contains("nature")
        || q.contains("山")
    {
        v[51] += 3.0;
        for cell in (0..48).step_by(3) {
            v[cell + 1] += 0.7;
        }
    }
    if q.contains("sunset")
        || q.contains("fire")
        || q.contains("cat")
        || q.contains("warm")
        || q.contains("猫")
    {
        v[52] += 2.5;
    }
    if q.contains("screen")
        || q.contains("programming")
        || q.contains("code")
        || q.contains("terminal")
    {
        v[53] += 2.0;
        v[54] += 3.0;
    }
    if q.contains("subtitle")
        || q.contains("caption")
        || q.contains("chinese")
        || q.contains("字幕")
    {
        v[55] += 3.5;
    }
    l2_normalize(v)
}

pub fn semantic_media_search(
    db: &Database,
    query: &str,
    filter: Option<&CatalogFilter>,
    limit: usize,
) -> Result<Vec<SemanticSearchHit>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    // Determine active embedding model version in DB (prefer CLIP ONNX if indexed, else rust_visual_concept_v1)
    let active_model: Option<(String, usize)> = {
        let conn = db.lock_conn()?;
        conn.query_row(
            "SELECT model_version, dimensions FROM media_embeddings
             ORDER BY CASE WHEN model_version != ?1 THEN 0 ELSE 1 END, created_at DESC LIMIT 1",
            params![RUST_EMBEDDING_MODEL_VERSION],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)),
        )
        .optional()
        .map_err(|e| e.to_string())?
    };

    let Some((model_version, dims)) = active_model else {
        return Ok(Vec::new());
    };

    let query_vec = if model_version != RUST_EMBEDDING_MODEL_VERSION {
        if let Some(res) = try_run_ml_worker("embed_text", serde_json::json!({ "query": trimmed }))
        {
            let vec: Vec<f32> = res
                .get("embedding")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_f64().map(|f| f as f32))
                        .collect()
                })
                .unwrap_or_default();
            if vec.len() == dims {
                l2_normalize(vec)
            } else {
                return Err(
                    "Text embedding dimensions do not match stored model_version.".to_string(),
                );
            }
        } else {
            return Err(format!(
                "Embedding model '{model_version}' requires optional ML worker for text queries."
            ));
        }
    } else {
        encode_query_to_rust_vector(trimmed)
    };

    let allowed_keys: Option<HashSet<String>> = if let Some(f) = filter {
        let p = query_catalog(db, f)?;
        Some(p.items.into_iter().map(|e| e.file_key).collect())
    } else {
        None
    };

    let catalog_map: HashMap<String, crate::catalog::CatalogEntry> = query_catalog(
        db,
        &CatalogFilter {
            limit: Some(250_000),
            ..Default::default()
        },
    )?
    .items
    .into_iter()
    .map(|e| (e.file_key.clone(), e))
    .collect();

    let conn = db.lock_conn()?;
    // Strict model_version & dimensions filter so incompatible embeddings are NEVER combined
    let mut stmt = conn
        .prepare(
            "SELECT file_key, timestamp_secs, vector_blob
             FROM media_embeddings
             WHERE model_version = ?1 AND dimensions = ?2",
        )
        .map_err(|e| e.to_string())?;

    let mut per_file: HashMap<String, Vec<(f64, f64)>> = HashMap::new();
    let rows = stmt
        .query_map(params![model_version, dims as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    for row in rows.flatten() {
        let (fkey, ts, blob) = row;
        if let Some(ref allow) = allowed_keys {
            if !allow.contains(&fkey) {
                continue;
            }
        }
        let vec = bytes_to_f32_slice(&blob);
        if vec.len() != dims {
            continue;
        }
        let mut sim = dot(&query_vec, &vec) as f64;
        // Boost exact metadata/OCR/tag text alignment gently when visual + text agree
        if let Some(entry) = catalog_map.get(&fkey) {
            let ql = trimmed.to_ascii_lowercase();
            let has_text_hit = entry.filename.to_ascii_lowercase().contains(&ql)
                || entry
                    .tags
                    .iter()
                    .any(|t| t.name.to_ascii_lowercase().contains(&ql));
            if has_text_hit {
                sim = (sim + 0.25).min(1.0);
            }
        }
        per_file.entry(fkey).or_default().push((sim, ts));
    }

    let mut hits: Vec<SemanticSearchHit> = Vec::new();
    for (fkey, mut ts_scores) in per_file {
        let Some(entry) = catalog_map.get(&fkey) else {
            continue;
        };
        ts_scores.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let best = ts_scores[0];
        let matching_ts: Vec<f64> = ts_scores
            .iter()
            .filter(|(s, _)| *s >= best.0 * 0.85)
            .take(5)
            .map(|(_, t)| *t)
            .collect();
        hits.push(SemanticSearchHit {
            file_key: fkey,
            asset_id: entry.asset_id.clone(),
            filename: entry.filename.clone(),
            path: entry.path.clone(),
            score: best.0,
            best_timestamp_secs: best.1,
            matching_timestamps: matching_ts,
            model_version: model_version.clone(),
            thumbnail_path: entry.thumbnail_path.clone(),
        });
    }
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.truncate(limit.clamp(1, 200));
    Ok(hits)
}

// ============================================================================
// 10. Optional Local Anonymous Face Grouping (Opt-in + Biometric Purge)
// ============================================================================

pub const FACE_MODE_AI_FAST: &str = "ai_fast";
pub const FACE_MODE_AI_QUALITY: &str = "ai_quality";
pub const FACE_MODE_CLASSICAL: &str = "classical";

const YUNET_MODEL_REPO: &str = "opencv/face_detection_yunet";
const YUNET_MODEL_FILE: &str = "face_detection_yunet_2023mar.onnx";
const YUNET_LOCAL_FILE: &str = "yunet_2023mar.onnx";

const FACE_FAST_REC_REPO: &str = "WePrompt/buffalo_sc";
const FACE_FAST_REC_FILE: &str = "w600k_mbf.onnx";
const FACE_FAST_REC_LOCAL: &str = "w600k_mbf.onnx";

const FACE_QUALITY_REC_REPO: &str = "maze/faceX";
const FACE_QUALITY_REC_FILE: &str = "w600k_r50.onnx";
const FACE_QUALITY_REC_LOCAL: &str = "w600k_r50.onnx";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceEngineStatus {
    pub mode: String,                // ai_fast | ai_quality | classical
    pub active_engine: String,       // ai_fast | ai_quality | classical
    pub active_engine_label: String, // Human-readable label
    pub detector_ready: bool,
    pub fast_models_ready: bool,
    pub fast_models_bytes: u64,
    pub quality_models_ready: bool,
    pub quality_models_bytes: u64,
    pub models_dir: String,
}

static RUST_YUNET_MODEL: OnceLock<Mutex<Option<(PathBuf, VisionTractRunnable)>>> = OnceLock::new();
static RUST_FACE_REC_MODEL: OnceLock<Mutex<Option<(PathBuf, VisionTractRunnable)>>> =
    OnceLock::new();

pub fn face_models_dir(db: &Database) -> PathBuf {
    db.app_data_dir.join("models").join("faces")
}

fn is_file_ready_with_min_bytes(path: &Path, min_bytes: u64) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= min_bytes)
        .unwrap_or(false)
}

fn file_size_or_zero(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub fn get_face_engine_mode(db: &Database) -> Result<String, String> {
    let raw = db
        .get_setting::<String>("face_engine_mode")?
        .unwrap_or_else(|| FACE_MODE_AI_FAST.to_string());
    match raw.as_str() {
        FACE_MODE_AI_FAST | FACE_MODE_AI_QUALITY | FACE_MODE_CLASSICAL => Ok(raw),
        _ => Ok(FACE_MODE_AI_FAST.to_string()),
    }
}

pub fn set_face_engine_mode(db: &Database, mode: &str) -> Result<FaceEngineStatus, String> {
    let normalized = match mode.trim() {
        FACE_MODE_AI_FAST => FACE_MODE_AI_FAST,
        FACE_MODE_AI_QUALITY => FACE_MODE_AI_QUALITY,
        FACE_MODE_CLASSICAL => FACE_MODE_CLASSICAL,
        other => return Err(format!("Unsupported face engine mode: {other}")),
    };
    db.set_setting("face_engine_mode", &normalized.to_string())?;
    get_face_engine_status(db)
}

pub fn get_face_engine_status(db: &Database) -> Result<FaceEngineStatus, String> {
    let mode = get_face_engine_mode(db)?;
    let dir = face_models_dir(db);
    let det_path = dir.join(YUNET_LOCAL_FILE);
    let fast_path = dir.join(FACE_FAST_REC_LOCAL);
    let quality_path = dir.join(FACE_QUALITY_REC_LOCAL);

    let det_ready = is_file_ready_with_min_bytes(&det_path, 50_000);
    let fast_rec_ready = is_file_ready_with_min_bytes(&fast_path, 1_000_000);
    let quality_rec_ready = is_file_ready_with_min_bytes(&quality_path, 10_000_000);

    let fast_models_ready = det_ready && fast_rec_ready;
    let quality_models_ready = det_ready && quality_rec_ready;
    let det_bytes = file_size_or_zero(&det_path);
    let fast_models_bytes = det_bytes + file_size_or_zero(&fast_path);
    let quality_models_bytes = det_bytes + file_size_or_zero(&quality_path);

    let (active_engine, active_engine_label) = match mode.as_str() {
        FACE_MODE_AI_QUALITY => {
            if quality_models_ready {
                (
                    FACE_MODE_AI_QUALITY.to_string(),
                    "AI Best Quality (YuNet + ArcFace)".to_string(),
                )
            } else {
                (
                    FACE_MODE_CLASSICAL.to_string(),
                    "YuNet + ArcFace (models not downloaded)".to_string(),
                )
            }
        }
        FACE_MODE_AI_FAST => {
            if fast_models_ready {
                (
                    FACE_MODE_AI_FAST.to_string(),
                    "AI Fast (YuNet + MobileFaceNet)".to_string(),
                )
            } else {
                (
                    FACE_MODE_CLASSICAL.to_string(),
                    "YuNet + MobileFaceNet (models not downloaded)".to_string(),
                )
            }
        }
        _ => (
            FACE_MODE_CLASSICAL.to_string(),
            "Classical (Heuristic / Haar)".to_string(),
        ),
    };

    Ok(FaceEngineStatus {
        mode,
        active_engine,
        active_engine_label,
        detector_ready: det_ready,
        fast_models_ready,
        fast_models_bytes,
        quality_models_ready,
        quality_models_bytes,
        models_dir: dir.to_string_lossy().to_string(),
    })
}

#[allow(clippy::too_many_arguments)]
fn download_hf_onnx_file(
    repo: &str,
    remote_path: &str,
    dest: &Path,
    min_bytes: u64,
    label: &str,
    file_index: usize,
    file_count: usize,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<(), String> {
    if is_file_ready_with_min_bytes(dest, min_bytes) {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create face model directory: {e}"))?;
    }
    let url = format!("https://huggingface.co/{repo}/resolve/main/{remote_path}");
    download_url_with_progress(
        "face",
        &url,
        dest,
        min_bytes,
        label,
        file_index,
        file_count,
        300,
        on_progress,
    )
}

pub fn download_face_models(
    db: &Database,
    profile: Option<&str>,
) -> Result<FaceEngineStatus, String> {
    download_face_models_with_progress(db, profile, None)
}

pub fn download_face_models_with_progress(
    db: &Database,
    profile: Option<&str>,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<FaceEngineStatus, String> {
    let dir = face_models_dir(db);
    let target_profile = match profile.map(str::trim) {
        Some(FACE_MODE_AI_QUALITY) => FACE_MODE_AI_QUALITY,
        Some(FACE_MODE_AI_FAST) => FACE_MODE_AI_FAST,
        _ => match get_face_engine_mode(db)?.as_str() {
            FACE_MODE_AI_QUALITY => FACE_MODE_AI_QUALITY,
            _ => FACE_MODE_AI_FAST,
        },
    };

    let res = (|| -> Result<(), String> {
        download_hf_onnx_file(
            YUNET_MODEL_REPO,
            YUNET_MODEL_FILE,
            &dir.join(YUNET_LOCAL_FILE),
            50_000,
            "YuNet face detector",
            1,
            2,
            on_progress,
        )?;

        if target_profile == FACE_MODE_AI_QUALITY {
            download_hf_onnx_file(
                FACE_QUALITY_REC_REPO,
                FACE_QUALITY_REC_FILE,
                &dir.join(FACE_QUALITY_REC_LOCAL),
                10_000_000,
                "ArcFace ResNet-50 recognizer",
                2,
                2,
                on_progress,
            )?;
        } else {
            download_hf_onnx_file(
                FACE_FAST_REC_REPO,
                FACE_FAST_REC_FILE,
                &dir.join(FACE_FAST_REC_LOCAL),
                1_000_000,
                "MobileFaceNet recognizer",
                2,
                2,
                on_progress,
            )?;
        }
        Ok(())
    })();
    clear_model_download_progress("face", on_progress);
    res?;

    if let Some(lock) = RUST_YUNET_MODEL.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }
    if let Some(lock) = RUST_FACE_REC_MODEL.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }

    get_face_engine_status(db)
}

fn get_or_init_yunet_model(model_path: &Path) -> Result<VisionTractRunnable, String> {
    use tract_onnx::prelude::*;

    let lock = RUST_YUNET_MODEL.get_or_init(|| Mutex::new(None));
    {
        let guard = lock
            .lock()
            .map_err(|e| format!("YuNet model lock poisoned: {e}"))?;
        if let Some((ref cached_path, ref plan)) = *guard {
            if cached_path == model_path {
                return Ok(Arc::clone(plan));
            }
        }
    }

    let plan = tract_onnx::onnx()
        .model_for_path(model_path)
        .map_err(|e| format!("Failed to parse YuNet ONNX model: {e}"))?
        .with_input_fact(
            0,
            InferenceFact::dt_shape(f32::datum_type(), tvec![1, 3, 640, 640]),
        )
        .map_err(|e| format!("Failed to bind YuNet input shape: {e}"))?
        .into_optimized()
        .map_err(|e| format!("Failed to optimize YuNet model: {e}"))?
        .into_runnable()
        .map_err(|e| format!("Failed to build runnable YuNet plan: {e}"))?;

    let mut guard = lock
        .lock()
        .map_err(|e| format!("YuNet model lock poisoned: {e}"))?;
    *guard = Some((model_path.to_path_buf(), Arc::clone(&plan)));
    Ok(plan)
}

fn get_or_init_face_rec_model(model_path: &Path) -> Result<VisionTractRunnable, String> {
    use tract_onnx::prelude::*;

    let lock = RUST_FACE_REC_MODEL.get_or_init(|| Mutex::new(None));
    {
        let guard = lock
            .lock()
            .map_err(|e| format!("Face recognizer lock poisoned: {e}"))?;
        if let Some((ref cached_path, ref plan)) = *guard {
            if cached_path == model_path {
                return Ok(Arc::clone(plan));
            }
        }
    }

    let plan = tract_onnx::onnx()
        .model_for_path(model_path)
        .map_err(|e| format!("Failed to parse face recognition ONNX model: {e}"))?
        .with_input_fact(
            0,
            InferenceFact::dt_shape(f32::datum_type(), tvec![1, 3, 112, 112]),
        )
        .map_err(|e| format!("Failed to bind face recognition input shape: {e}"))?
        .into_optimized()
        .map_err(|e| format!("Failed to optimize face recognition model: {e}"))?
        .into_runnable()
        .map_err(|e| format!("Failed to build runnable face recognition plan: {e}"))?;

    let mut guard = lock
        .lock()
        .map_err(|e| format!("Face recognizer lock poisoned: {e}"))?;
    *guard = Some((model_path.to_path_buf(), Arc::clone(&plan)));
    Ok(plan)
}

#[derive(Debug, Clone)]
struct DetectedFaceBox {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    score: f32,
    landmarks: [(f32, f32); 5],
}

fn box_iou(a: &DetectedFaceBox, b: &DetectedFaceBox) -> f32 {
    let ix1 = a.x1.max(b.x1);
    let iy1 = a.y1.max(b.y1);
    let ix2 = a.x2.min(b.x2);
    let iy2 = a.y2.min(b.y2);
    let iw = (ix2 - ix1).max(0.0);
    let ih = (iy2 - iy1).max(0.0);
    let inter = iw * ih;
    let area_a = (a.x2 - a.x1).max(0.0) * (a.y2 - a.y1).max(0.0);
    let area_b = (b.x2 - b.x1).max(0.0) * (b.y2 - b.y1).max(0.0);
    let union = area_a + area_b - inter;
    if union > 1e-6 {
        inter / union
    } else {
        0.0
    }
}

fn nms_face_boxes(
    mut boxes: Vec<DetectedFaceBox>,
    iou_thresh: f32,
    max_keep: usize,
) -> Vec<DetectedFaceBox> {
    boxes.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut kept = Vec::new();
    for cand in boxes {
        if kept.iter().all(|k| box_iou(k, &cand) < iou_thresh) {
            kept.push(cand);
            if kept.len() >= max_keep {
                break;
            }
        }
    }
    kept
}

fn detect_faces_with_yunet(
    plan: &VisionTractRunnable,
    img: &image::DynamicImage,
) -> Result<Vec<DetectedFaceBox>, String> {
    use tract_onnx::prelude::*;

    let (orig_w, orig_h) = img.dimensions();
    if orig_w < 24 || orig_h < 24 {
        return Ok(Vec::new());
    }

    const INPUT_SIZE: usize = 640;
    let scale = (INPUT_SIZE as f32 / orig_w as f32).min(INPUT_SIZE as f32 / orig_h as f32);
    let resized_w = ((orig_w as f32 * scale).round() as u32).clamp(1, INPUT_SIZE as u32);
    let resized_h = ((orig_h as f32 * scale).round() as u32).clamp(1, INPUT_SIZE as u32);
    let rgb = img
        .resize_exact(resized_w, resized_h, image::imageops::FilterType::Triangle)
        .to_rgb8();

    // YuNet expects NCHW [1, 3, 640, 640] BGR float32 in [0, 255] with zero-padding on right/bottom.
    let plane = INPUT_SIZE * INPUT_SIZE;
    let mut data = vec![0.0f32; 3 * plane];
    for y in 0..resized_h as usize {
        for x in 0..resized_w as usize {
            let p = rgb.get_pixel(x as u32, y as u32).0;
            let idx = y * INPUT_SIZE + x;
            data[idx] = p[2] as f32; // B
            data[plane + idx] = p[1] as f32; // G
            data[2 * plane + idx] = p[0] as f32; // R
        }
    }

    let tensor = Tensor::from_shape(&[1, 3, INPUT_SIZE, INPUT_SIZE], &data)
        .map_err(|e| format!("Failed to create YuNet input tensor: {e}"))?;
    let outputs = plan
        .run(tvec!(tensor.into()))
        .map_err(|e| format!("YuNet inference failed: {e}"))?;
    if outputs.len() < 12 {
        return Err(format!("Unexpected YuNet output count: {}", outputs.len()));
    }

    let strides: [usize; 3] = [8, 16, 32];
    let mut candidates = Vec::new();

    for (s_idx, &stride) in strides.iter().enumerate() {
        let cols = INPUT_SIZE / stride;
        let rows = INPUT_SIZE / stride;
        let cls_v = outputs[s_idx]
            .to_plain_array_view::<f32>()
            .map_err(|e| format!("YuNet cls output error: {e}"))?;
        let obj_v = outputs[s_idx + 3]
            .to_plain_array_view::<f32>()
            .map_err(|e| format!("YuNet obj output error: {e}"))?;
        let bbox_v = outputs[s_idx + 6]
            .to_plain_array_view::<f32>()
            .map_err(|e| format!("YuNet bbox output error: {e}"))?;
        let kps_v = outputs[s_idx + 9]
            .to_plain_array_view::<f32>()
            .map_err(|e| format!("YuNet kps output error: {e}"))?;

        let cls_s = cls_v.as_slice().unwrap_or(&[]);
        let obj_s = obj_v.as_slice().unwrap_or(&[]);
        let bbox_s = bbox_v.as_slice().unwrap_or(&[]);
        let kps_s = kps_v.as_slice().unwrap_or(&[]);
        let stride_f = stride as f32;

        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                if idx >= cls_s.len()
                    || idx >= obj_s.len()
                    || idx * 4 + 3 >= bbox_s.len()
                    || idx * 10 + 9 >= kps_s.len()
                {
                    continue;
                }
                let cls = cls_s[idx].clamp(0.0, 1.0);
                let obj = obj_s[idx].clamp(0.0, 1.0);
                let score = (cls * obj).sqrt();
                if score < 0.60 {
                    continue;
                }

                let cx = (c as f32 + bbox_s[idx * 4]) * stride_f;
                let cy = (r as f32 + bbox_s[idx * 4 + 1]) * stride_f;
                let bw = bbox_s[idx * 4 + 2].exp() * stride_f;
                let bh = bbox_s[idx * 4 + 3].exp() * stride_f;

                let x1 = ((cx - bw * 0.5) / scale).clamp(0.0, orig_w as f32);
                let y1 = ((cy - bh * 0.5) / scale).clamp(0.0, orig_h as f32);
                let x2 = ((cx + bw * 0.5) / scale).clamp(0.0, orig_w as f32);
                let y2 = ((cy + bh * 0.5) / scale).clamp(0.0, orig_h as f32);
                if (x2 - x1) < 20.0 || (y2 - y1) < 20.0 {
                    continue;
                }

                let mut landmarks = [(0.0f32, 0.0f32); 5];
                for k in 0..5 {
                    let lx = (c as f32 + kps_s[idx * 10 + 2 * k]) * stride_f / scale;
                    let ly = (r as f32 + kps_s[idx * 10 + 2 * k + 1]) * stride_f / scale;
                    landmarks[k] = (lx.clamp(0.0, orig_w as f32), ly.clamp(0.0, orig_h as f32));
                }

                candidates.push(DetectedFaceBox {
                    x1,
                    y1,
                    x2,
                    y2,
                    score,
                    landmarks,
                });
            }
        }
    }

    Ok(nms_face_boxes(candidates, 0.30, 12))
}

/// Align a detected face to the standard 112x112 ArcFace template via a 5-point 2D similarity transform.
fn align_face_112x112(img: &image::RgbImage, src_landmarks: &[(f32, f32); 5]) -> image::RgbImage {
    const ARCFACE_DST: [(f32, f32); 5] = [
        (38.2946, 51.6963),
        (73.5318, 51.5014),
        (56.0252, 71.7366),
        (41.5493, 92.3655),
        (70.7299, 92.2041),
    ];

    let (mut dx_m, mut dy_m, mut sx_m, mut sy_m) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for i in 0..5 {
        dx_m += ARCFACE_DST[i].0;
        dy_m += ARCFACE_DST[i].1;
        sx_m += src_landmarks[i].0;
        sy_m += src_landmarks[i].1;
    }
    dx_m /= 5.0;
    dy_m /= 5.0;
    sx_m /= 5.0;
    sy_m /= 5.0;

    let (mut denom, mut num_a, mut num_b) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..5 {
        let ux = ARCFACE_DST[i].0 - dx_m;
        let uy = ARCFACE_DST[i].1 - dy_m;
        let vx = src_landmarks[i].0 - sx_m;
        let vy = src_landmarks[i].1 - sy_m;
        denom += ux * ux + uy * uy;
        num_a += ux * vx + uy * vy;
        num_b += ux * vy - uy * vx;
    }
    let (a, b, tx, ty) = if denom > 1e-6 {
        let a = num_a / denom;
        let b = num_b / denom;
        (
            a,
            b,
            sx_m - (a * dx_m - b * dy_m),
            sy_m - (b * dx_m + a * dy_m),
        )
    } else {
        (1.0, 0.0, 0.0, 0.0)
    };

    let (w, h) = img.dimensions();
    let max_x = w.saturating_sub(1) as i32;
    let max_y = h.saturating_sub(1) as i32;
    let mut out = image::RgbImage::new(112, 112);

    for dy in 0..112u32 {
        for dx in 0..112u32 {
            let sx = a * (dx as f32) - b * (dy as f32) + tx;
            let sy = b * (dx as f32) + a * (dy as f32) + ty;
            let x0 = sx.floor() as i32;
            let y0 = sy.floor() as i32;
            let fx = sx - x0 as f32;
            let fy = sy - y0 as f32;

            let sample = |xx: i32, yy: i32| -> [f32; 3] {
                let cx = xx.clamp(0, max_x) as u32;
                let cy = yy.clamp(0, max_y) as u32;
                let p = img.get_pixel(cx, cy).0;
                [p[0] as f32, p[1] as f32, p[2] as f32]
            };

            let p00 = sample(x0, y0);
            let p10 = sample(x0 + 1, y0);
            let p01 = sample(x0, y0 + 1);
            let p11 = sample(x0 + 1, y0 + 1);
            let w00 = (1.0 - fx) * (1.0 - fy);
            let w10 = fx * (1.0 - fy);
            let w01 = (1.0 - fx) * fy;
            let w11 = fx * fy;

            let mut px = [0u8; 3];
            for c in 0..3 {
                let val = p00[c] * w00 + p10[c] * w10 + p01[c] * w01 + p11[c] * w11;
                px[c] = val.round().clamp(0.0, 255.0) as u8;
            }
            out.put_pixel(dx, dy, image::Rgb(px));
        }
    }
    out
}

fn encode_aligned_face_512(
    plan: &VisionTractRunnable,
    aligned_rgb: &image::RgbImage,
) -> Result<Vec<f32>, String> {
    use tract_onnx::prelude::*;

    let plane = 112 * 112;
    let mut data = vec![0.0f32; 3 * plane];
    for y in 0..112usize {
        for x in 0..112usize {
            let p = aligned_rgb.get_pixel(x as u32, y as u32).0;
            let idx = y * 112 + x;
            // InsightFace ArcFace / MobileFaceNet RGB normalization: (x - 127.5) / 127.5
            data[idx] = (p[0] as f32 - 127.5) / 127.5;
            data[plane + idx] = (p[1] as f32 - 127.5) / 127.5;
            data[2 * plane + idx] = (p[2] as f32 - 127.5) / 127.5;
        }
    }
    let tensor = Tensor::from_shape(&[1, 3, 112, 112], &data)
        .map_err(|e| format!("Failed to create face tensor: {e}"))?;
    let outputs = plan
        .run(tvec!(tensor.into()))
        .map_err(|e| format!("Face recognition inference failed: {e}"))?;
    let chosen = outputs
        .first()
        .ok_or_else(|| "Face recognition model produced no output tensors.".to_string())?;
    let view = chosen
        .to_plain_array_view::<f32>()
        .map_err(|e| format!("Unexpected face recognition output dtype: {e}"))?;
    Ok(l2_normalize(view.iter().copied().collect()))
}

pub fn is_face_grouping_enabled(db: &Database) -> Result<bool, String> {
    Ok(db
        .get_setting::<bool>("face_grouping_enabled")?
        .unwrap_or(false))
}

pub fn set_face_grouping_enabled(db: &Database, enabled: bool) -> Result<(), String> {
    db.set_setting("face_grouping_enabled", &enabled)
}

pub fn run_face_grouping_for_files(
    db: &Database,
    ffmpeg_path: &Path,
    file_keys: &[String],
) -> Result<usize, String> {
    if !is_face_grouping_enabled(db)? {
        return Err("Face grouping is opt-in and currently disabled in Settings.".to_string());
    }

    let mode = get_face_engine_mode(db)?;
    let use_ai = mode == FACE_MODE_AI_FAST || mode == FACE_MODE_AI_QUALITY;
    let (yunet_plan, rec_plan): (Option<VisionTractRunnable>, Option<VisionTractRunnable>) =
        if use_ai {
            let dir = face_models_dir(db);
            let det_path = dir.join(YUNET_LOCAL_FILE);
            let rec_path = if mode == FACE_MODE_AI_QUALITY {
                dir.join(FACE_QUALITY_REC_LOCAL)
            } else {
                dir.join(FACE_FAST_REC_LOCAL)
            };
            let min_rec = if mode == FACE_MODE_AI_QUALITY {
                10_000_000
            } else {
                1_000_000
            };
            if !is_file_ready_with_min_bytes(&det_path, 50_000)
                || !is_file_ready_with_min_bytes(&rec_path, min_rec)
            {
                download_face_models(db, Some(&mode))?;
            }
            (
                Some(get_or_init_yunet_model(&det_path)?),
                Some(get_or_init_face_rec_model(&rec_path)?),
            )
        } else {
            (None, None)
        };

    let crops_dir = db.app_data_dir.join("library").join("face_crops");
    let _ = std::fs::create_dir_all(&crops_dir);
    let mut new_observations = 0usize;
    let now = Utc::now().timestamp();

    for fkey in file_keys {
        let frames = extract_sampled_frames(
            db,
            ffmpeg_path,
            fkey,
            &SamplingMode::Percentage { count: 6 },
        )?;
        let frame_paths: Vec<String> = frames.iter().map(|f| f.path.clone()).collect();

        type FaceDetectionRow = (f64, serde_json::Value, Vec<f32>, f64, Option<String>);
        let mut detections: Vec<FaceDetectionRow> = Vec::new();
        if let (Some(ref det_p), Some(ref rec_p)) = (&yunet_plan, &rec_plan) {
            for f in &frames {
                if let Ok(img) = image::open(&f.path) {
                    if let Ok(faces) = detect_faces_with_yunet(det_p, &img) {
                        let rgb = img.to_rgb8();
                        let (iw, ih) = rgb.dimensions();
                        for face in faces {
                            let aligned = align_face_112x112(&rgb, &face.landmarks);
                            let Ok(emb) = encode_aligned_face_512(rec_p, &aligned) else {
                                continue;
                            };
                            if emb.is_empty() {
                                continue;
                            }
                            let x0 = (face.x1.floor() as u32).min(iw.saturating_sub(1));
                            let y0 = (face.y1.floor() as u32).min(ih.saturating_sub(1));
                            let bw = ((face.x2 - face.x1).ceil() as u32)
                                .max(1)
                                .min(iw.saturating_sub(x0));
                            let bh = ((face.y2 - face.y1).ceil() as u32)
                                .max(1)
                                .min(ih.saturating_sub(y0));
                            let crop_path =
                                crops_dir.join(format!("face_{}_{}.jpg", fkey, Uuid::new_v4()));
                            let _ = img.crop_imm(x0, y0, bw, bh).save(&crop_path);
                            detections.push((
                                f.timestamp_secs,
                                serde_json::json!({
                                    "x": x0,
                                    "y": y0,
                                    "w": bw,
                                    "h": bh,
                                    "engine": mode,
                                }),
                                emb,
                                f64::from(face.score),
                                Some(crop_path.to_string_lossy().to_string()),
                            ));
                        }
                    }
                }
            }
        } else {
            // Classical mode: optional OpenCV Haar worker, falling back to pure-Rust skin-tone detector
            let mut used_worker = false;
            if let Some(res) = try_run_ml_worker(
                "detect_faces",
                serde_json::json!({ "frames": frame_paths, "crops_dir": crops_dir }),
            ) {
                let engine_name = res.get("engine").and_then(|v| v.as_str()).unwrap_or("");
                if engine_name != "unavailable" {
                    used_worker = true;
                    if let Some(arr) = res.get("faces").and_then(|v| v.as_array()) {
                        for face in arr {
                            let frame_idx = face
                                .get("frame_index")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0) as usize;
                            let ts = frames
                                .get(frame_idx)
                                .map(|f| f.timestamp_secs)
                                .unwrap_or(0.0);
                            let bbox = face
                                .get("bbox")
                                .cloned()
                                .unwrap_or_else(|| serde_json::json!({}));
                            let conf = face
                                .get("confidence")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.8);
                            let crop = face
                                .get("crop_path")
                                .and_then(|v| v.as_str())
                                .map(str::to_string);
                            let emb: Vec<f32> = face
                                .get("embedding")
                                .and_then(|v| v.as_array())
                                .map(|a| {
                                    a.iter()
                                        .filter_map(|x| x.as_f64().map(|f| f as f32))
                                        .collect()
                                })
                                .unwrap_or_default();
                            if !emb.is_empty() && conf >= 0.60 {
                                detections.push((ts, bbox, l2_normalize(emb), conf, crop));
                            }
                        }
                    }
                }
            }
            if !used_worker {
                for f in &frames {
                    if let Ok(img) = image::open(&f.path) {
                        if let Some((bbox, emb, conf, crop_img)) = detect_rust_face_candidate(&img)
                        {
                            let crop_path =
                                crops_dir.join(format!("face_{}_{}.jpg", fkey, Uuid::new_v4()));
                            let _ = crop_img.save(&crop_path);
                            detections.push((
                                f.timestamp_secs,
                                bbox,
                                emb,
                                conf,
                                Some(crop_path.to_string_lossy().to_string()),
                            ));
                        }
                    }
                }
            }
        }

        let mut matched_group_tags: Vec<(String, f64)> = Vec::new();
        for (ts, bbox, emb, conf, crop_path) in detections {
            let group_id = assign_face_to_group(db, &emb, conf, crop_path.as_deref(), now)?;
            let conn = db.lock_conn()?;
            conn.execute(
                "INSERT INTO face_observations (
                    id, file_key, group_id, timestamp_secs, bbox_json, crop_path,
                    embedding_blob, confidence, is_excluded, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9)",
                params![
                    Uuid::new_v4().to_string(),
                    fkey,
                    group_id,
                    ts,
                    bbox.to_string(),
                    crop_path,
                    f32_slice_to_bytes(&emb),
                    conf,
                    now
                ],
            )
            .map_err(|e| e.to_string())?;
            let existing_label: Option<String> = conn
                .query_row(
                    "SELECT label FROM face_groups WHERE id = ?1",
                    params![&group_id],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten()
                .flatten();
            let face_tag = match existing_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(lbl) if lbl.contains(':') => lbl.to_string(),
                Some(lbl) => format!("person:{lbl}"),
                None => anonymous_face_tag_for_group(&group_id),
            };
            if !matched_group_tags.iter().any(|(t, _)| t == &face_tag) {
                matched_group_tags.push((face_tag, conf));
            }
            new_observations += 1;
        }

        // Automatically attach anonymous (or labeled) face tag(s) to this video's asset
        if !matched_group_tags.is_empty() {
            let asset_id_opt: Option<String> = {
                let conn = db.lock_conn()?;
                conn.query_row(
                    "SELECT asset_id FROM media_files WHERE file_key = ?1",
                    params![fkey],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?
            };
            if let Some(aid) = asset_id_opt {
                for (ftag, conf) in matched_group_tags {
                    let _ = crate::organize::assign_tags_bulk(
                        db,
                        std::slice::from_ref(&aid),
                        std::slice::from_ref(&ftag),
                        "face_group",
                        conf,
                    );
                }
            }
        }
    }

    Ok(new_observations)
}

fn detect_rust_face_candidate(
    img: &image::DynamicImage,
) -> Option<(serde_json::Value, Vec<f32>, f64, image::DynamicImage)> {
    let (w, h) = img.dimensions();
    if w < 32 || h < 32 {
        return None;
    }
    let rgb = img.to_rgb8();
    let mut skin_x = 0u64;
    let mut skin_y = 0u64;
    let mut skin_cnt = 0u64;
    let total = (w as u64) * (h as u64);

    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let p = rgb.get_pixel(x, y).0;
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            // Standard RGB skin-chrominance bounds
            if r > 95 && g > 40 && b > 20 && (r - g).abs() > 15 && r > g && r > b {
                skin_x += x as u64;
                skin_y += y as u64;
                skin_cnt += 1;
            }
        }
    }
    let sampled_total = total / 4;
    let ratio = skin_cnt as f64 / sampled_total.max(1) as f64;
    if !(0.03..=0.55).contains(&ratio) {
        return None;
    }
    let cx = (skin_x / skin_cnt.max(1)) as u32;
    let cy = (skin_y / skin_cnt.max(1)) as u32;
    let box_sz = (w.min(h) / 3).max(24);
    let x0 = cx.saturating_sub(box_sz / 2).min(w.saturating_sub(box_sz));
    let y0 = cy.saturating_sub(box_sz / 2).min(h.saturating_sub(box_sz));
    let crop = img.crop_imm(x0, y0, box_sz, box_sz);

    let small = crop
        .resize_exact(8, 8, image::imageops::FilterType::Triangle)
        .to_luma8();
    let emb: Vec<f32> = small
        .into_raw()
        .into_iter()
        .map(|b| b as f32 / 255.0)
        .collect();
    let conf = (0.55 + ratio).min(0.85);
    Some((
        serde_json::json!({"x": x0, "y": y0, "w": box_sz, "h": box_sz}),
        l2_normalize(emb),
        conf,
        crop,
    ))
}

fn assign_face_to_group(
    db: &Database,
    emb: &[f32],
    conf: f64,
    crop_path: Option<&str>,
    now: i64,
) -> Result<String, String> {
    let conn = db.lock_conn()?;
    // Conservative threshold: uncertain observations go to Unassigned group
    if conf < 0.65 {
        return ensure_unassigned_face_group(&conn, crop_path, now);
    }

    let mut stmt = conn
        .prepare("SELECT id, centroid_blob FROM face_groups WHERE is_unassigned = 0 AND is_excluded = 0 AND centroid_blob IS NOT NULL")
        .map_err(|e| e.to_string())?;
    let groups: Vec<(String, Vec<u8>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    drop(stmt);

    let mut best_gid: Option<String> = None;
    let mut best_centroid: Option<Vec<f32>> = None;
    let mut best_sim = 0.0f32;
    for (gid, blob) in groups {
        let centroid = bytes_to_f32_slice(&blob);
        if centroid.len() == emb.len() {
            let sim = dot(emb, &centroid);
            if sim > best_sim {
                best_sim = sim;
                best_gid = Some(gid);
                best_centroid = Some(centroid);
            }
        }
    }

    // 512-dim ArcFace/MobileFaceNet embeddings separate identities well around 0.45 cosine similarity;
    // 64-dim classical grayscale vectors require a much tighter 0.86 threshold.
    let match_threshold = if emb.len() >= 256 { 0.45f32 } else { 0.86f32 };
    if best_sim >= match_threshold {
        if let (Some(gid), Some(old_c)) = (best_gid, best_centroid) {
            let blended: Vec<f32> = old_c
                .iter()
                .zip(emb.iter())
                .map(|(a, b)| a * 0.85 + b * 0.15)
                .collect();
            let norm_c = l2_normalize(blended);
            let _ = conn.execute(
                "UPDATE face_groups SET centroid_blob = ?1, updated_at = ?2 WHERE id = ?3",
                params![f32_slice_to_bytes(&norm_c), now, gid],
            );
            return Ok(gid);
        }
    }

    // Create new anonymous face group
    let gid = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO face_groups (id, label, is_unassigned, is_excluded, sample_crop_path, centroid_blob, created_at, updated_at)
         VALUES (?1, NULL, 0, 0, ?2, ?3, ?4, ?4)",
        params![gid, crop_path, f32_slice_to_bytes(emb), now],
    )
    .map_err(|e| e.to_string())?;
    Ok(gid)
}

fn ensure_unassigned_face_group(
    conn: &rusqlite::Connection,
    crop_path: Option<&str>,
    now: i64,
) -> Result<String, String> {
    if let Ok(gid) = conn.query_row(
        "SELECT id FROM face_groups WHERE is_unassigned = 1 LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    ) {
        return Ok(gid);
    }
    let gid = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO face_groups (id, label, is_unassigned, is_excluded, sample_crop_path, centroid_blob, created_at, updated_at)
         VALUES (?1, 'Unassigned', 1, 0, ?2, NULL, ?3, ?3)",
        params![gid, crop_path, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(gid)
}

pub fn list_face_groups(db: &Database) -> Result<Vec<FaceGroupRecord>, String> {
    let conn = db.lock_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT fg.id, fg.label, fg.is_unassigned, fg.is_excluded, fg.sample_crop_path,
                    COUNT(fo.id) AS obs_cnt, COUNT(DISTINCT fo.file_key) AS media_cnt
             FROM face_groups fg
             LEFT JOIN face_observations fo ON fo.group_id = fg.id AND fo.is_excluded = 0
             WHERE fg.is_excluded = 0
             GROUP BY fg.id
             ORDER BY fg.is_unassigned ASC, obs_cnt DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(FaceGroupRecord {
                id: r.get(0)?,
                label: r.get(1)?,
                is_unassigned: r.get::<_, i64>(2)? != 0,
                is_excluded: r.get::<_, i64>(3)? != 0,
                sample_crop_path: r.get(4)?,
                observation_count: r.get::<_, i64>(5)?.max(0) as usize,
                media_count: r.get::<_, i64>(6)?.max(0) as usize,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn list_face_observations(
    db: &Database,
    group_id: &str,
) -> Result<Vec<FaceObservationRecord>, String> {
    let conn = db.lock_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT fo.id, fo.file_key, COALESCE(fl.path, ''), fo.group_id, fo.timestamp_secs,
                    fo.bbox_json, fo.crop_path, fo.confidence, fo.is_excluded
             FROM face_observations fo
             LEFT JOIN file_locations fl ON fl.file_key = fo.file_key AND fl.is_current = 1
             WHERE fo.group_id = ?1 AND fo.is_excluded = 0
             ORDER BY fo.timestamp_secs ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![group_id], |r| {
            Ok(FaceObservationRecord {
                id: r.get(0)?,
                file_key: r.get(1)?,
                path: r.get(2)?,
                group_id: r.get(3)?,
                timestamp_secs: r.get(4)?,
                bbox_json: r.get(5)?,
                crop_path: r.get(6)?,
                confidence: r.get(7)?,
                is_excluded: r.get::<_, i64>(8)? != 0,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn anonymous_face_tag_for_group(group_id: &str) -> String {
    let short: String = group_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .collect::<String>()
        .to_ascii_lowercase();
    if short.is_empty() {
        "face:unknown".to_string()
    } else {
        format!("face:p-{short}")
    }
}

pub fn label_face_group(db: &Database, group_id: &str, label: &str) -> Result<(), String> {
    let clean = label.trim();
    let now = Utc::now().timestamp();
    let asset_ids: Vec<String> = {
        let conn = db.lock_conn()?;
        conn.execute(
            "UPDATE face_groups SET label = ?1, is_unassigned = 0, updated_at = ?2 WHERE id = ?3",
            params![clean, now, group_id],
        )
        .map_err(|e| e.to_string())?;

        // Find all assets containing observations in this face group
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT mf.asset_id
                 FROM face_observations fo
                 JOIN media_files mf ON mf.file_key = fo.file_key
                 WHERE fo.group_id = ?1 AND fo.is_excluded = 0",
            )
            .map_err(|e| e.to_string())?;
        let ids: Vec<String> = stmt
            .query_map(params![group_id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();

        // Remove the anonymous `face:p-<short>` tag from those assets now that it has a real label
        let anon_tag = anonymous_face_tag_for_group(group_id);
        for aid in &ids {
            let _ = conn.execute(
                "DELETE FROM media_tags
                 WHERE asset_id = ?1 AND tag_id IN (SELECT id FROM tags WHERE name = ?2)",
                params![aid, anon_tag],
            );
        }
        ids
    };

    if !clean.is_empty() && !asset_ids.is_empty() {
        let named_tag = if clean.contains(':') {
            clean.to_string()
        } else {
            format!("person:{clean}")
        };
        let _ = crate::organize::assign_tags_bulk(db, &asset_ids, &[named_tag], "face_group", 1.0);
    }
    Ok(())
}

pub fn merge_face_groups(
    db: &Database,
    source_group_id: &str,
    target_group_id: &str,
) -> Result<(), String> {
    if source_group_id == target_group_id {
        return Err("Source and target groups must be different.".to_string());
    }
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE face_observations SET group_id = ?1 WHERE group_id = ?2",
        params![target_group_id, source_group_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM face_groups WHERE id = ?1",
        params![source_group_id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn split_face_observation(db: &Database, observation_id: &str) -> Result<String, String> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let (crop, emb): (Option<String>, Vec<u8>) = tx
        .query_row(
            "SELECT crop_path, embedding_blob FROM face_observations WHERE id = ?1",
            params![observation_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| format!("Observation not found: {e}"))?;
    let new_gid = Uuid::new_v4().to_string();
    let now = Utc::now().timestamp();
    tx.execute(
        "INSERT INTO face_groups (id, label, is_unassigned, is_excluded, sample_crop_path, centroid_blob, created_at, updated_at)
         VALUES (?1, NULL, 0, 0, ?2, ?3, ?4, ?4)",
        params![new_gid, crop, emb, now],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE face_observations SET group_id = ?1 WHERE id = ?2",
        params![new_gid, observation_id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(new_gid)
}

pub fn exclude_face_observation(db: &Database, observation_id: &str) -> Result<(), String> {
    let conn = db.lock_conn()?;
    conn.execute(
        "UPDATE face_observations SET is_excluded = 1 WHERE id = ?1",
        params![observation_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Permanently delete all locally stored face crops, embeddings, observations, and groups.
pub fn purge_all_biometric_data(db: &Database) -> Result<usize, String> {
    for crops_dir in [
        db.app_data_dir.join("library").join("face_crops"),
        db.app_data_dir.join("analysis_cache").join("face_crops"),
    ] {
        if crops_dir.exists() {
            let _ = std::fs::remove_dir_all(&crops_dir);
        }
    }
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let deleted = tx
        .execute("DELETE FROM face_observations", [])
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM face_groups", [])
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(deleted)
}

// ============================================================================
// 12. Optional Local Language Model Integration (Ollama / LM Studio / OpenAI-compat)
// ============================================================================

pub fn get_llm_config(db: &Database) -> Result<LlmConfig, String> {
    Ok(db
        .get_setting::<LlmConfig>("llm_config")?
        .unwrap_or_default())
}

pub fn save_llm_config(db: &Database, cfg: &LlmConfig) -> Result<(), String> {
    db.set_setting("llm_config", cfg)
}

pub fn generate_llm_organization_proposal(
    db: &Database,
    instruction: &str,
    file_keys: &[String],
) -> Result<LlmOrganizationProposal, String> {
    let cfg = get_llm_config(db)?;
    if !cfg.enabled {
        return Err("Local LLM integration is disabled. Enable it in Settings first.".to_string());
    }
    let selected: Vec<_> = crate::catalog::load_entries_by_file_keys(db, file_keys)?
        .into_iter()
        .take(40)
        .collect();
    if selected.is_empty() {
        return Err("No catalog items selected for organization proposal.".to_string());
    }

    let context_items: Vec<serde_json::Value> = selected
        .iter()
        .map(|e| {
            serde_json::json!({
                "file_key": e.file_key,
                "filename": e.filename,
                "title": e.title,
                "creator": e.creator,
                "codec": e.video_codec,
                "width": e.width,
                "height": e.height,
                "tags": e.tags.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
            })
        })
        .collect();

    let prompt = format!(
        "You are a local media archival assistant. Respond ONLY with valid JSON matching:\n\
         {{\"summary\": \"...\", \"rename_template\": \"optional template using {{creator}},{{date}},{{title}},{{resolution}},{{index}}.{{extension}}\", \
         \"folder_template\": \"optional e.g. Media/{{creator}}/{{year}}/{{title}}.{{extension}}\", \
         \"suggested_tags\": [{{\"file_key\": \"...\", \"tags\": [\"...\"]}}]}}\n\
         User instruction: {instruction}\n\
         Media items: {}",
        serde_json::to_string(&context_items).unwrap_or_default()
    );

    let raw_text = call_local_llm_endpoint(&cfg, &prompt)?;
    let parsed: serde_json::Value =
        extract_json_object(&raw_text).unwrap_or_else(|| serde_json::json!({}));

    let summary = parsed
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("Proposed organization rules from local LLM")
        .to_string();

    let mut suggested_tags = Vec::new();
    if let Some(arr) = parsed.get("suggested_tags").and_then(|v| v.as_array()) {
        for item in arr {
            if let (Some(fk), Some(tarr)) = (
                item.get("file_key").and_then(|v| v.as_str()),
                item.get("tags").and_then(|v| v.as_array()),
            ) {
                let tags: Vec<String> = tarr
                    .iter()
                    .filter_map(|t| t.as_str().map(str::to_string))
                    .collect();
                if !tags.is_empty() {
                    suggested_tags.push((fk.to_string(), tags));
                }
            }
        }
    }

    // Validate all proposed filesystem rules through the existing preview engine (NEVER execute directly!)
    let rename_preview = parsed
        .get("rename_template")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .and_then(|tmpl| {
            preview_batch_rename(
                db,
                file_keys,
                &RenameOptions {
                    template: tmpl.to_string(),
                    ..Default::default()
                },
            )
            .ok()
        });

    let move_preview = parsed
        .get("folder_template")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .and_then(|tmpl| {
            let base = Path::new(&selected[0].parent_dir);
            preview_batch_move_or_copy(db, file_keys, base, Some(tmpl), false, Some("first")).ok()
        });

    Ok(LlmOrganizationProposal {
        summary,
        suggested_tags,
        rename_preview,
        move_preview,
        raw_model_output: raw_text,
    })
}

fn call_local_llm_endpoint(cfg: &LlmConfig, prompt: &str) -> Result<String, String> {
    let base = cfg.endpoint_url.trim_end_matches('/');
    if cfg.provider == "ollama" {
        let url = format!("{base}/api/generate");
        let resp = ureq::post(&url)
            .timeout(std::time::Duration::from_secs(30))
            .send_json(serde_json::json!({
                "model": cfg.model_name,
                "prompt": prompt,
                "stream": false
            }))
            .map_err(|e| format!("Local Ollama endpoint unreachable ({url}): {e}"))?;
        let val: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
        return Ok(val
            .get("response")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string());
    }

    // LM Studio / OpenAI-compatible `/v1/chat/completions`
    let url = if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };
    let mut req = ureq::post(&url).timeout(std::time::Duration::from_secs(30));
    if let Some(ref key) = cfg.api_key {
        if !key.trim().is_empty() {
            req = req.set("Authorization", &format!("Bearer {key}"));
        }
    }
    let resp = req
        .send_json(serde_json::json!({
            "model": cfg.model_name,
            "messages": [{"role": "user", "content": prompt}],
            "temperature": 0.2
        }))
        .map_err(|e| format!("Local OpenAI-compatible LLM unreachable ({url}): {e}"))?;
    let val: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
    Ok(val["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string())
}

fn extract_json_object(s: &str) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(s) {
        return Some(v);
    }
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    if end > start {
        serde_json::from_str(&s[start..=end]).ok()
    } else {
        None
    }
}

fn l2_normalize(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-8 {
        for x in &mut v {
            *x /= norm;
        }
    }
    v
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

fn f32_slice_to_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

fn bytes_to_f32_slice(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// Drop cached in-process ONNX/OCR/vision/face models when they are not actively
/// running inference (`try_lock` avoids blocking in-flight workers).
/// Returns the number of loaded model singletons that were unloaded.
pub fn unload_idle_ml_models() -> usize {
    let mut unloaded = 0usize;
    if let Some(lock) = RUST_OCR_ENGINE.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = RUST_VISION_MODEL.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = RUST_TEXT_MODEL.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = RUST_TEXT_TOKENIZER.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = RUST_YUNET_MODEL.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = RUST_FACE_REC_MODEL.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    unloaded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unload_idle_ml_models_is_safe_when_empty_or_locked() {
        assert_eq!(unload_idle_ml_models(), 0);
        let lock = RUST_VISION_MODEL.get_or_init(|| Mutex::new(None));
        let _active_guard = lock.lock().unwrap();
        assert_eq!(unload_idle_ml_models(), 0);
    }

    #[test]
    fn strips_html_and_ass_subtitle_markup() {
        let raw =
            r##"<font face="(null)" size="0" color="#001c00">{\an7}1 The New Kid.m4v</font>"##;
        assert_eq!(strip_subtitle_markup(raw), "1 The New Kid.m4v");

        let nested = r#"<i>{\pos(100,200)}Tom &amp; Jerry &lt;HD&gt;</i>"#;
        assert_eq!(strip_subtitle_markup(nested), "Tom & Jerry <HD>");

        let empty = r##"<font color="#fff">{\an8}</font>"##;
        assert_eq!(strip_subtitle_markup(empty), "");
    }

    #[test]
    fn ocr_engine_mode_persists_and_reports_status() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Database::open(tmp.path()).expect("open db");
        assert_eq!(get_ocr_engine_mode(&db).unwrap(), OCR_MODE_AUTO);
        let status = set_ocr_engine_mode(&db, OCR_MODE_HEURISTIC_ONLY).unwrap();
        assert_eq!(status.mode, OCR_MODE_HEURISTIC_ONLY);
        assert_eq!(status.active_engine, OCR_MODE_HEURISTIC_ONLY);
        assert!(!status.rust_models_ready);
    }

    #[test]
    fn vision_engine_mode_persists_and_reports_status() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Database::open(tmp.path()).expect("open db");
        assert_eq!(get_vision_engine_mode(&db).unwrap(), VISION_MODE_AUTO);
        let status = set_vision_engine_mode(&db, VISION_MODE_FAST_RUST).unwrap();
        assert_eq!(status.mode, VISION_MODE_FAST_RUST);
        assert_eq!(status.active_engine, VISION_MODE_FAST_RUST);
        assert!(!status.rust_model_ready);
    }

    #[test]
    fn suggest_tags_learns_from_cooccurrence_visual_and_respects_dismissed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Database::open(tmp.path()).expect("open db");

        // Create 3 catalog entries: 2 tagged references + 1 target
        let f1 = tmp.path().join("tokyo_night_ep01.mp4");
        let f2 = tmp.path().join("tokyo_night_ep02.mp4");
        let f3 = tmp.path().join("tokyo_night_ep03.mp4");
        for p in [&f1, &f2, &f3] {
            std::fs::write(p, b"dummy video bytes").unwrap();
        }
        let (fk1, aid1) = crate::catalog::ensure_path_in_catalog(&db, &f1, None).unwrap();
        let (fk2, aid2) = crate::catalog::ensure_path_in_catalog(&db, &f2, None).unwrap();
        let (fk3, aid3) = crate::catalog::ensure_path_in_catalog(&db, &f3, None).unwrap();

        assign_tags_bulk(
            &db,
            &[aid1.clone(), aid2.clone()],
            &["travel:Japan".to_string(), "mood:Neon".to_string()],
            "manual",
            1.0,
        )
        .unwrap();
        // Give target f3 one tag so co-occurrence also triggers
        assign_tags_bulk(
            &db,
            &[aid3.clone()],
            &["travel:Japan".to_string()],
            "manual",
            1.0,
        )
        .unwrap();

        // Store matching neural visual embeddings for f1, f2, f3
        let now = Utc::now().timestamp();
        let emb = l2_normalize(vec![1.0f32; 768]);
        let blob = f32_slice_to_bytes(&emb);
        {
            let conn = db.lock_conn().unwrap();
            for fk in [&fk1, &fk2, &fk3] {
                conn.execute(
                    "INSERT INTO media_embeddings (id, file_key, timestamp_secs, model_version, dimensions, vector_blob, created_at)
                     VALUES (?1, ?2, 1.0, ?3, 768, ?4, ?5)",
                    params![Uuid::new_v4().to_string(), fk, RUST_NEURAL_VISION_MODEL_VERSION, blob, now],
                )
                .unwrap();
            }
        }

        let suggestions =
            suggest_tags_from_user_history(&db, None, &[fk3.clone()], false, 5).unwrap();
        assert!(
            suggestions.iter().any(|s| s.tag_name == "mood:Neon" && s.score >= 0.80),
            "Expected mood:Neon suggestion from visual + co-occurrence + folder signals, got: {suggestions:?}"
        );
        assert!(
            !suggestions.iter().any(|s| s.tag_name == "travel:Japan"),
            "Should not suggest tags already active on the target"
        );

        // Dismiss mood:Neon and confirm it never reappears
        dismiss_tag_suggestion(&db, &aid3, "mood:Neon").unwrap();
        let after = suggest_tags_from_user_history(&db, None, &[fk3], false, 5).unwrap();
        assert!(
            !after.iter().any(|s| s.tag_name == "mood:Neon"),
            "Dismissed tag should stay suppressed"
        );
    }

    #[test]
    fn face_engine_mode_persists_and_reports_status() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Database::open(tmp.path()).expect("open db");
        assert_eq!(get_face_engine_mode(&db).unwrap(), FACE_MODE_AI_FAST);

        let q = set_face_engine_mode(&db, FACE_MODE_AI_QUALITY).unwrap();
        assert_eq!(q.mode, FACE_MODE_AI_QUALITY);
        assert!(!q.quality_models_ready);

        let c = set_face_engine_mode(&db, FACE_MODE_CLASSICAL).unwrap();
        assert_eq!(c.mode, FACE_MODE_CLASSICAL);
        assert_eq!(c.active_engine, FACE_MODE_CLASSICAL);
    }

    #[test]
    fn face_alignment_and_nms_preserve_geometry() {
        let mut src = image::RgbImage::new(112, 112);
        for y in 0..112u32 {
            for x in 0..112u32 {
                src.put_pixel(x, y, image::Rgb([(x * 2) as u8, (y * 2) as u8, 128]));
            }
        }
        let identity_lm = [
            (38.2946, 51.6963),
            (73.5318, 51.5014),
            (56.0252, 71.7366),
            (41.5493, 92.3655),
            (70.7299, 92.2041),
        ];
        let aligned = align_face_112x112(&src, &identity_lm);
        assert_eq!(aligned.dimensions(), (112, 112));
        assert_eq!(aligned.get_pixel(56, 71).0, src.get_pixel(56, 71).0);

        let b1 = DetectedFaceBox {
            x1: 10.0,
            y1: 10.0,
            x2: 60.0,
            y2: 60.0,
            score: 0.92,
            landmarks: identity_lm,
        };
        let b2 = DetectedFaceBox {
            x1: 12.0,
            y1: 12.0,
            x2: 62.0,
            y2: 62.0,
            score: 0.80,
            landmarks: identity_lm,
        };
        let b3 = DetectedFaceBox {
            x1: 200.0,
            y1: 200.0,
            x2: 260.0,
            y2: 260.0,
            score: 0.85,
            landmarks: identity_lm,
        };
        let kept = nms_face_boxes(vec![b2, b1, b3], 0.30, 10);
        assert_eq!(kept.len(), 2);
        assert!((kept[0].score - 0.92).abs() < 1e-5);
        assert!((kept[1].score - 0.85).abs() < 1e-5);
    }

    #[test]
    fn open_vocab_custom_tags_and_anonymous_face_tag_helpers_work() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Database::open(tmp.path()).expect("open db");

        assert_eq!(
            anonymous_face_tag_for_group("A1B2C3-9999-xxxx"),
            "face:p-a1b2c3"
        );

        let saved = set_visual_tag_custom_vocab(
            &db,
            &[
                " Cyberpunk ".to_string(),
                "cyberpunk".to_string(),
                "Lo-Fi".to_string(),
            ],
        )
        .unwrap();
        assert_eq!(saved, vec!["cyberpunk".to_string(), "lo-fi".to_string()]);
        let vocab = active_visual_tag_vocabulary(&db);
        assert!(vocab.contains(&"anime".to_string()));
        assert!(vocab.contains(&"cyberpunk".to_string()));
        assert!(vocab.contains(&"lo-fi".to_string()));

        // Verify candidate tag promotion & dismissal
        let f1 = tmp.path().join("demo.mp4");
        std::fs::write(&f1, b"demo video").unwrap();
        let (_fk, aid) = crate::catalog::ensure_path_in_catalog(&db, &f1, None).unwrap();
        let tag_a = crate::organize::create_or_get_tag(&db, "cyberpunk", None).unwrap();
        let tag_b = crate::organize::create_or_get_tag(&db, "lo-fi", None).unwrap();
        let now = Utc::now().timestamp();
        {
            let conn = db.lock_conn().unwrap();
            for tid in [&tag_a.id, &tag_b.id] {
                conn.execute(
                    "INSERT INTO media_tags (asset_id, tag_id, source, confidence, status, created_at, updated_at)
                     VALUES (?1, ?2, 'ai_vision', 0.88, 'candidate', ?3, ?3)",
                    params![aid, tid, now],
                )
                .unwrap();
            }
        }
        crate::organize::accept_candidate_tag(&db, &aid, "cyberpunk").unwrap();
        crate::organize::dismiss_candidate_tag(&db, &aid, "lo-fi").unwrap();

        let conn = db.lock_conn().unwrap();
        let st_a: String = conn
            .query_row(
                "SELECT status FROM media_tags WHERE asset_id = ?1 AND tag_id = ?2",
                params![aid, tag_a.id],
                |r| r.get(0),
            )
            .unwrap();
        let st_b: String = conn
            .query_row(
                "SELECT status FROM media_tags WHERE asset_id = ?1 AND tag_id = ?2",
                params![aid, tag_b.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(st_a, "active");
        assert_eq!(st_b, "dismissed");
    }

    #[test]
    fn ai_extraction_cache_hits_and_invalidates_cleanly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Database::open(tmp.path()).expect("open db");
        let f1 = tmp.path().join("cached_clip.mp4");
        std::fs::write(&f1, b"video bytes for cache test").unwrap();
        let (fk, _aid) = crate::catalog::ensure_path_in_catalog(&db, &f1, None).unwrap();
        let (size_bytes, mtime_ns) = file_identity_for_cache(&db, &fk).unwrap();

        // Seed an OCR detection row + cache marker
        let now = Utc::now().timestamp();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO ocr_detections (
                    id, file_key, raw_text, normalized_text, confidence, timestamp_secs,
                    bbox_json, frequency, classification, review_status, created_at
                 ) VALUES (?1, ?2, '@StudioX', 'StudioX', 0.94, 1.5, '{}', 4, 'watermark', 'pending', ?3)",
                params![Uuid::new_v4().to_string(), fk, now],
            )
            .unwrap();
        }
        let ocr_sig = ocr_cache_signature(&db);
        db.upsert_ai_extraction_cache(&fk, "ocr", &ocr_sig, size_bytes, mtime_ns, 1)
            .unwrap();
        assert!(is_file_ai_extraction_cached(&db, &fk, 5));

        // Even with a non-existent ffmpeg path, OCR analysis hits SQLite cache and returns stored rows
        let cached_recs =
            run_ocr_and_watermark_analysis(&db, Path::new("/nonexistent/ffmpeg"), &fk).unwrap();
        assert_eq!(cached_recs.len(), 1);
        assert_eq!(cached_recs[0].normalized_text, "StudioX");
        assert_eq!(cached_recs[0].classification, "watermark");

        // Changing custom visual vocab changes the visual tags cache signature
        let vis_sig_before = visual_tags_cache_signature(&db, 5);
        set_visual_tag_custom_vocab(&db, &["synthwave".to_string()]).unwrap();
        let vis_sig_after = visual_tags_cache_signature(&db, 5);
        assert_ne!(vis_sig_before, vis_sig_after);

        // Changing creator aliases invalidates the OCR cache signature
        save_creator_alias(&db, "StudioX", "StudioX Official").unwrap();
        assert_ne!(ocr_sig, ocr_cache_signature(&db));
        assert!(!is_file_ai_extraction_cached(&db, &fk, 5));
    }
}
