pub mod downloads;
pub mod faces;
pub mod llm;
pub mod ocr;
pub mod vision;

pub use downloads::*;
pub use faces::*;
pub use llm::*;
pub use ocr::*;
pub use vision::*;

use crate::db::Database;
use crate::organize::FileOpPreviewResult;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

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
    #[serde(default)]
    pub preview_errors: Vec<String>,
    #[serde(default)]
    pub analyzed_count: usize,
    #[serde(default)]
    pub omitted_count: usize,
}


pub(super) fn file_identity_for_cache(db: &Database, file_key: &str) -> Option<(u64, i64)> {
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

pub(super) fn l2_normalize(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-8 {
        for x in &mut v {
            *x /= norm;
        }
    }
    v
}

pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

pub(super) fn f32_slice_to_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

pub(super) fn bytes_to_f32_slice(b: &[u8]) -> Vec<f32> {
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
    if let Some(lock) = ocr::RUST_OCR_ENGINE.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = vision::RUST_VISION_MODEL.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = vision::RUST_TEXT_MODEL.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = vision::RUST_TEXT_TOKENIZER.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = faces::RUST_YUNET_MODEL.get() {
        if let Ok(mut guard) = lock.try_lock() {
            if guard.take().is_some() {
                unloaded += 1;
            }
        }
    }
    if let Some(lock) = faces::RUST_FACE_REC_MODEL.get() {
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
    use crate::organize::assign_tags_bulk;
    use chrono::Utc;
    use std::path::Path;
    use std::sync::Mutex;
    use uuid::Uuid;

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
