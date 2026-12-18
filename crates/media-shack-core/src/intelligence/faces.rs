use super::downloads::*;
use super::vision::VisionTractRunnable;
use super::{
    bytes_to_f32_slice, dot, f32_slice_to_bytes, l2_normalize, FaceGroupRecord,
    FaceObservationRecord,
};
use crate::analysis::{extract_sampled_frames, SamplingMode};
use crate::db::Database;
use chrono::Utc;
use image::GenericImageView;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use uuid::Uuid;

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

pub(super) static RUST_YUNET_MODEL: OnceLock<Mutex<Option<(PathBuf, VisionTractRunnable)>>> = OnceLock::new();
pub(super) static RUST_FACE_REC_MODEL: OnceLock<Mutex<Option<(PathBuf, VisionTractRunnable)>>> =
    OnceLock::new();

pub fn face_models_dir(db: &Database) -> PathBuf {
    db.app_data_dir.join("models").join("faces")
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
pub(super) struct DetectedFaceBox {
    pub(super) x1: f32,
    pub(super) y1: f32,
    pub(super) x2: f32,
    pub(super) y2: f32,
    pub(super) score: f32,
    pub(super) landmarks: [(f32, f32); 5],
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

pub(super) fn nms_face_boxes(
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

pub(super) fn detect_faces_with_yunet(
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
pub(super) fn align_face_112x112(img: &image::RgbImage, src_landmarks: &[(f32, f32); 5]) -> image::RgbImage {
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
    std::fs::create_dir_all(&crops_dir)
        .map_err(|e| format!("Failed to create face crops directory: {e}"))?;
    let mut new_observations = 0usize;
    let now = Utc::now().timestamp();

    for fkey in file_keys {
        let frames = extract_sampled_frames(
            db,
            ffmpeg_path,
            fkey,
            &SamplingMode::Percentage { count: 6 },
        )?;

        type FaceDetectionRow = (f64, serde_json::Value, Vec<f32>, f64, Option<String>);
        let mut detections: Vec<FaceDetectionRow> = Vec::new();
        if let (Some(ref det_p), Some(ref rec_p)) = (&yunet_plan, &rec_plan) {
            for f in &frames {
                if let Ok(img) = f.load(db) {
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
            // Classical mode: pure-Rust skin-tone detector
            {
                for f in &frames {
                    if let Ok(img) = f.load(db) {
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
            conn.execute(
                "UPDATE face_groups SET centroid_blob = ?1, updated_at = ?2 WHERE id = ?3",
                params![f32_slice_to_bytes(&norm_c), now, gid],
            )
            .map_err(|e| format!("Failed to update face group centroid: {e}"))?;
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
            conn.execute(
                "DELETE FROM media_tags
                 WHERE asset_id = ?1 AND tag_id IN (SELECT id FROM tags WHERE name = ?2)",
                params![aid, anon_tag],
            )
            .map_err(|e| format!("Failed to remove anonymous face tag: {e}"))?;
        }
        ids
    };

    if !clean.is_empty() && !asset_ids.is_empty() {
        let named_tag = if clean.contains(':') {
            clean.to_string()
        } else {
            format!("person:{clean}")
        };
        if let Err(e) = crate::organize::assign_tags_bulk(db, &asset_ids, &[named_tag], "face_group", 1.0) {
            eprintln!("[faces] failed to assign named face tag for group {group_id}: {e}");
        }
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
            if let Err(e) = std::fs::remove_dir_all(&crops_dir) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("[faces] failed to remove face crops dir {}: {e}", crops_dir.display());
                }
            }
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

