use super::downloads::*;
use super::ocr::{strip_subtitle_markup, visual_tags_cache_signature};
use super::{
    bytes_to_f32_slice, dot, f32_slice_to_bytes, file_identity_for_cache, l2_normalize,
    SemanticSearchHit, RUST_EMBEDDING_DIMS, RUST_EMBEDDING_MODEL_VERSION,
};
use crate::analysis::{extract_sampled_frames, SamplingMode};
use crate::catalog::{query_catalog, CatalogFilter};
use crate::db::Database;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use uuid::Uuid;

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

pub(super) type VisionTractRunnable = Arc<tract_onnx::prelude::TypedRunnableModel>;

pub(super) static RUST_VISION_MODEL: OnceLock<Mutex<Option<(PathBuf, VisionTractRunnable)>>> = OnceLock::new();
pub(super) static RUST_TEXT_MODEL: OnceLock<Mutex<Option<(PathBuf, VisionTractRunnable)>>> = OnceLock::new();
type CachedTextTokenizer = Mutex<Option<(PathBuf, Arc<tokenizers::Tokenizer>)>>;

pub(super) static RUST_TEXT_TOKENIZER: OnceLock<CachedTextTokenizer> = OnceLock::new();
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
    db: &Database,
    model_path: &Path,
    frames: &[crate::analysis::SampledFrame],
) -> Result<NeuralFrameEmbeddings, String> {
    let plan = get_or_init_rust_vision_model(model_path)?;
    let mut out = Vec::new();
    let mut dims = 0usize;
    // Sample up to 4 representative frames per video for fast CPU neural embedding
    let step = (frames.len() / 4).max(1);
    for f in frames.iter().step_by(step).take(4) {
        if let Ok(img) = f.load(db) {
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
            match compute_rust_neural_frame_embeddings(db, &model_path, &frames) {
                Ok(res) => neural_result = Some(res),
                Err(err) => {
                    if mode == VISION_MODE_RUST_AI {
                        return Err(err);
                    }
                }
            }
        }
    }

    // 2. Fallback: built-in 64-dim pure-Rust visual vector
    let (model_version, dims, vectors): (String, usize, Vec<(f64, Vec<f32>)>) =
        if let Some(res) = neural_result {
            res
        } else {
            compute_rust_frame_embeddings(db, &frames)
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
    suggest_tags_with_checkpoints(
        db, ffmpeg_path, target_file_keys, auto_index_visual, limit_per_file, |_, _, _| Ok(()),
    )
}

pub(crate) fn suggest_tags_with_checkpoints(
    db: &Database,
    ffmpeg_path: Option<&Path>,
    target_file_keys: &[String],
    auto_index_visual: bool,
    limit_per_file: usize,
    mut checkpoint: impl FnMut(&str, usize, usize) -> Result<(), String>,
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

            // Each requested target can contribute. Reference sampling below
            // remains bounded and optional; it is not user-selected work.
            let missing: Vec<_> = target_file_keys.iter()
                .filter(|k| !indexed_keys.contains(*k))
                .collect();
            for (index, fk) in missing.iter().enumerate() {
                checkpoint("Indexing videos", index, missing.len())?;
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
            let refs: Vec<_> = tagged_ref_keys.into_iter()
                .filter(|k| !indexed_keys.contains(k) && !target_file_keys.contains(k))
                .take(40)
                .collect();
            for (index, fk) in refs.iter().enumerate() {
                checkpoint("Checking references", index, refs.len())?;
                let _ = index_semantic_embeddings(db, ff, fk);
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

    for (index, target_fk) in target_file_keys.iter().enumerate() {
        checkpoint("Scoring tags", index, target_file_keys.len())?;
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
    db: &Database,
    frames: &[crate::analysis::SampledFrame],
) -> (String, usize, Vec<(f64, Vec<f32>)>) {
    let mut out = Vec::new();
    for f in frames {
        if let Ok(img) = f.load(db) {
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

    let _ = dims;
    let query_vec = if model_version != RUST_EMBEDDING_MODEL_VERSION {
        return Err(format!(
            "Stored embedding model '{model_version}' is not supported for text search; re-index with native Rust embeddings."
        ));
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

