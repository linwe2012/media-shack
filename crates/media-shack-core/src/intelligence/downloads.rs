use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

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
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create download directory {}: {e}", parent.display()))?;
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

pub(super) fn is_file_ready_with_min_bytes(path: &Path, min_bytes: u64) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= min_bytes)
        .unwrap_or(false)
}

pub(super) fn file_size_or_zero(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}


pub(super) fn download_hf_onnx_file(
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

