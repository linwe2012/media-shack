use crate::analysis::apply_no_window;
use crate::db::Database;
use crate::intelligence::{
    clear_model_download_progress, download_face_models_with_progress,
    download_ppocrv6_models_with_progress, download_url_with_progress,
    download_vision_model_with_progress, get_face_engine_status, get_ocr_engine_status,
    get_vision_engine_status, update_model_download_progress, ModelDownloadProgress,
};
use crate::models::ToolStatus;
use crate::tools::{
    discover_and_probe, discover_optional_tools, managed_exiftool_dir, managed_tools_bin_dir,
    OptionalToolsInfo,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const RESOURCE_ID_FFMPEG: &str = "ffmpeg";
pub const RESOURCE_ID_EXIFTOOL: &str = "exiftool";
pub const RESOURCE_ID_PAR2: &str = "par2";
pub const RESOURCE_ID_OCR: &str = "ocr";
pub const RESOURCE_ID_VISION: &str = "vision";
pub const RESOURCE_ID_FACE: &str = "face";
pub const RESOURCE_ID_REQUIRED: &str = "required";
pub const RESOURCE_ID_ALL_MISSING: &str = "all_missing";

const PAR2_LATEST_API: &str =
    "https://api.github.com/repos/animetosho/par2cmdline-turbo/releases/latest";
const PAR2_FALLBACK_VERSION: &str = "1.5.0";
const EXIFTOOL_INDEX_URL: &str = "https://exiftool.org/";
const EXIFTOOL_FALLBACK_VERSION: &str = "13.65";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceStatusItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: String, // "required" | "optional" | "ai_model"
    pub required: bool,
    pub installed: bool,
    pub version_or_detail: Option<String>,
    pub install_path: Option<String>,
    pub size_hint: String,
    pub source_label: String,
    pub supported_on_platform: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceCatalogStatus {
    pub platform_label: String,
    pub tools_bin_dir: String,
    pub missing_required_count: usize,
    pub missing_optional_count: usize,
    pub items: Vec<ResourceStatusItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceDownloadError {
    pub id: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceDownloadOutcome {
    pub downloaded: Vec<String>,
    pub skipped_already_installed: Vec<String>,
    pub failed: Vec<ResourceDownloadError>,
    pub catalog: ResourceCatalogStatus,
    pub tools: ToolStatus,
    pub optional_tools: OptionalToolsInfo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveKind {
    Zip,
    TarXz,
    TarGz,
}

#[derive(Debug, Clone)]
struct DownloadArchiveSpec {
    label: String,
    url: String,
    archive_kind: ArchiveKind,
    min_bytes: u64,
}

fn current_platform_label() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn discover_tools_for_status(db: &Database) -> ToolStatus {
    let configured_dir: Option<String> = db.get_setting("tools_dir").ok().flatten();
    let explicit_ff: Option<String> = db.get_setting("ffmpeg_path").ok().flatten();
    let explicit_fp: Option<String> = db.get_setting("ffprobe_path").ok().flatten();
    discover_and_probe(
        db,
        configured_dir.as_deref(),
        explicit_ff.as_deref(),
        explicit_fp.as_deref(),
        false,
    )
}

/// Returns live availability status for every required tool, optional helper tool, and AI model pack.
pub fn get_resource_catalog_status(
    db: &Database,
    cached_tools: Option<&ToolStatus>,
) -> ResourceCatalogStatus {
    let owned_tools;
    let tools = match cached_tools {
        Some(t) => t,
        None => {
            owned_tools = discover_tools_for_status(db);
            &owned_tools
        }
    };
    let opt = discover_optional_tools(db);
    let ocr = get_ocr_engine_status(db).ok();
    let vision = get_vision_engine_status(db).ok();
    let face = get_face_engine_status(db).ok();

    let ff_caps = tools.capabilities.as_ref();
    let ff_supported =
        resolve_ffmpeg_fallback_url(std::env::consts::OS, std::env::consts::ARCH).is_some();
    let par2_supported = par2_asset_suffix(std::env::consts::OS, std::env::consts::ARCH).is_some();
    let exiftool_supported = matches!(std::env::consts::OS, "macos" | "windows" | "linux");

    let items = vec![
        ResourceStatusItem {
            id: RESOURCE_ID_FFMPEG.to_string(),
            name: "FFmpeg & ffprobe".to_string(),
            description: "Required core binaries for media inspection, previews, encoding, remuxing, and repair.".to_string(),
            category: "required".to_string(),
            required: true,
            installed: tools.discovered && ff_caps.is_some(),
            version_or_detail: ff_caps.map(|c| c.ffmpeg_version.clone()),
            install_path: ff_caps.map(|c| c.ffmpeg_path.clone()),
            size_hint: if cfg!(target_os = "windows") {
                "~75–205 MB".to_string()
            } else {
                "~55–75 MB".to_string()
            },
            source_label: if cfg!(target_os = "macos") {
                "martin-riedl / FFmpegBin static builds".to_string()
            } else {
                "BtbN / FFmpegBin GPL static builds".to_string()
            },
            supported_on_platform: ff_supported,
        },
        ResourceStatusItem {
            id: RESOURCE_ID_EXIFTOOL.to_string(),
            name: "ExifTool".to_string(),
            description: "Optional metadata utility for extended EXIF, XMP, and container tag synchronization.".to_string(),
            category: "optional".to_string(),
            required: false,
            installed: opt.exiftool_path.is_some(),
            version_or_detail: opt
                .exiftool_path
                .as_ref()
                .map(|_| "Ready".to_string()),
            install_path: opt.exiftool_path.clone(),
            size_hint: "~4–12 MB".to_string(),
            source_label: "ExifTool Official".to_string(),
            supported_on_platform: exiftool_supported,
        },
        ResourceStatusItem {
            id: RESOURCE_ID_PAR2.to_string(),
            name: "PAR2 Parity (par2cmdline-turbo)".to_string(),
            description: "Optional archival parity recovery tool for generating and verifying .par2 volumes.".to_string(),
            category: "optional".to_string(),
            required: false,
            installed: opt.par2_path.is_some(),
            version_or_detail: opt.par2_path.as_ref().map(|_| "Ready".to_string()),
            install_path: opt.par2_path.clone(),
            size_hint: "~1–2 MB".to_string(),
            source_label: "animetosho/par2cmdline-turbo".to_string(),
            supported_on_platform: par2_supported,
        },
        ResourceStatusItem {
            id: RESOURCE_ID_OCR.to_string(),
            name: "AI OCR Models (PP-OCRv6)".to_string(),
            description: "Optional multilingual neural text detection and watermark recognition ONNX pack.".to_string(),
            category: "ai_model".to_string(),
            required: false,
            installed: ocr.as_ref().map(|s| s.rust_models_ready).unwrap_or(false),
            version_or_detail: ocr.as_ref().map(|s| s.active_engine_label.clone()),
            install_path: ocr.as_ref().map(|s| s.rust_models_dir.clone()),
            size_hint: "~18 MB".to_string(),
            source_label: "Hugging Face (PP-OCRv6 ONNX)".to_string(),
            supported_on_platform: true,
        },
        ResourceStatusItem {
            id: RESOURCE_ID_VISION.to_string(),
            name: "Visual Tagging Model (SigLIP 2)".to_string(),
            description: "Optional native Rust visual embedding ONNX model for semantic similarity and tags.".to_string(),
            category: "ai_model".to_string(),
            required: false,
            installed: vision.as_ref().map(|s| s.rust_model_ready).unwrap_or(false),
            version_or_detail: vision.as_ref().map(|s| s.active_engine_label.clone()),
            install_path: vision.as_ref().map(|s| s.rust_model_path.clone()),
            size_hint: "~95 MB".to_string(),
            source_label: "Hugging Face (SigLIP 2 ONNX)".to_string(),
            supported_on_platform: true,
        },
        ResourceStatusItem {
            id: RESOURCE_ID_FACE.to_string(),
            name: "Face Recognition Models (YuNet + MobileFaceNet)".to_string(),
            description: "Optional 5-point neural face detector and recognizer ONNX weights for people grouping.".to_string(),
            category: "ai_model".to_string(),
            required: false,
            installed: face.as_ref().map(|s| s.fast_models_ready).unwrap_or(false),
            version_or_detail: face.as_ref().map(|s| s.active_engine_label.clone()),
            install_path: face.as_ref().map(|s| s.models_dir.clone()),
            size_hint: "~14 MB".to_string(),
            source_label: "OpenCV Zoo / Hugging Face ONNX".to_string(),
            supported_on_platform: true,
        },
    ];

    let missing_required_count = items.iter().filter(|i| i.required && !i.installed).count();
    let missing_optional_count = items.iter().filter(|i| !i.required && !i.installed).count();

    ResourceCatalogStatus {
        platform_label: current_platform_label(),
        tools_bin_dir: managed_tools_bin_dir(&db.app_data_dir)
            .to_string_lossy()
            .to_string(),
        missing_required_count,
        missing_optional_count,
        items,
    }
}

/// Downloads and installs either a single resource (`"ffmpeg"`, `"exiftool"`, `"par2"`, `"ocr"`,
/// `"vision"`, `"face"`) or a batch (`"required"`, `"all_missing"`).
pub fn download_resource_with_progress(
    db: &Database,
    resource_id: &str,
    force: bool,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<ResourceDownloadOutcome, String> {
    let initial = get_resource_catalog_status(db, None);
    let targets: Vec<String> = match resource_id {
        RESOURCE_ID_REQUIRED => {
            if initial
                .items
                .iter()
                .any(|i| i.id == RESOURCE_ID_FFMPEG && (!i.installed || force))
            {
                vec![RESOURCE_ID_FFMPEG.to_string()]
            } else {
                Vec::new()
            }
        }
        RESOURCE_ID_ALL_MISSING => initial
            .items
            .iter()
            .filter(|i| i.supported_on_platform && (force || !i.installed))
            .map(|i| i.id.clone())
            .collect(),
        RESOURCE_ID_FFMPEG | RESOURCE_ID_EXIFTOOL | RESOURCE_ID_PAR2 | RESOURCE_ID_OCR
        | RESOURCE_ID_VISION | RESOURCE_ID_FACE => vec![resource_id.to_string()],
        other => return Err(format!("Unknown resource id '{other}'.")),
    };

    let is_batch = matches!(resource_id, RESOURCE_ID_REQUIRED | RESOURCE_ID_ALL_MISSING);
    let mut downloaded = Vec::new();
    let mut skipped_already_installed = Vec::new();
    let mut failed = Vec::new();

    if is_batch && targets.is_empty() {
        for item in &initial.items {
            if item.installed {
                skipped_already_installed.push(item.id.clone());
            }
        }
    }

    let batch_total = targets.len().max(1);
    for (idx, id) in targets.iter().enumerate() {
        let already = initial
            .items
            .iter()
            .find(|i| i.id == *id)
            .map(|i| i.installed)
            .unwrap_or(false);
        if already && !force {
            skipped_already_installed.push(id.clone());
            continue;
        }

        let mirror_cb = |p: &ModelDownloadProgress| {
            if is_batch {
                let mut agg = p.clone();
                agg.kind = resource_id.to_string();
                agg.file_label = format!("[{}/{}] {}", idx + 1, batch_total, p.file_label);
                update_model_download_progress(agg.clone(), on_progress);
            }
            if let Some(cb) = on_progress {
                cb(p);
            }
        };

        let res = match id.as_str() {
            RESOURCE_ID_FFMPEG => download_ffmpeg_and_ffprobe(db, Some(&mirror_cb)),
            RESOURCE_ID_EXIFTOOL => download_exiftool(db, Some(&mirror_cb)),
            RESOURCE_ID_PAR2 => download_par2(db, Some(&mirror_cb)),
            RESOURCE_ID_OCR => {
                download_ppocrv6_models_with_progress(db, Some(&mirror_cb)).map(|_| ())
            }
            RESOURCE_ID_VISION => {
                download_vision_model_with_progress(db, Some(&mirror_cb)).map(|_| ())
            }
            RESOURCE_ID_FACE => {
                download_face_models_with_progress(db, None, Some(&mirror_cb)).map(|_| ())
            }
            _ => Err(format!("Unsupported resource id '{id}'.")),
        };

        match res {
            Ok(()) => downloaded.push(id.clone()),
            Err(err) => failed.push(ResourceDownloadError {
                id: id.clone(),
                error: err,
            }),
        }
    }

    if is_batch {
        clear_model_download_progress(resource_id, on_progress);
    }

    // If single resource failed directly, surface Err(message) matching existing model download APIs.
    if !is_batch && !failed.is_empty() {
        return Err(failed[0].error.clone());
    }

    let tools = discover_tools_for_status(db);
    let optional_tools = discover_optional_tools(db);
    let catalog = get_resource_catalog_status(db, Some(&tools));
    Ok(ResourceDownloadOutcome {
        downloaded,
        skipped_already_installed,
        failed,
        catalog,
        tools,
        optional_tools,
    })
}

fn fetch_text(url: &str, timeout_secs: u64) -> Result<String, String> {
    let user_agent = format!("media-shack/{}", env!("CARGO_PKG_VERSION"));
    let resp = ureq::get(url)
        .set("User-Agent", &user_agent)
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .call()
        .map_err(|e| format!("Request to {url} failed: {e}"))?;
    resp.into_string()
        .map_err(|e| format!("Failed reading response from {url}: {e}"))
}

fn platform_bin_name(stem: &str) -> String {
    if cfg!(target_os = "windows") {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

fn validate_archive_entry_path(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(format!("Unsafe absolute path in archive: {trimmed}"));
    }
    if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
        return Err(format!("Unsafe drive-prefixed path in archive: {trimmed}"));
    }
    for seg in trimmed.split(['/', '\\']) {
        if seg == ".." {
            return Err(format!("Unsafe parent traversal in archive: {trimmed}"));
        }
    }
    Ok(())
}

fn run_archive_list_check(cmd: &mut Command, label: &str) -> Result<(), String> {
    apply_no_window(cmd);
    let Ok(out) = cmd.output() else {
        return Ok(());
    };
    if !out.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        validate_archive_entry_path(line)?;
    }
    let _ = label;
    Ok(())
}

fn extract_archive_safely(
    archive_path: &Path,
    kind: ArchiveKind,
    staging_dir: &Path,
) -> Result<(), String> {
    std::fs::create_dir_all(staging_dir)
        .map_err(|e| format!("Failed creating staging dir: {e}"))?;

    match kind {
        ArchiveKind::TarXz | ArchiveKind::TarGz => {
            let mut list_cmd = Command::new("tar");
            list_cmd.arg("-tf").arg(archive_path);
            run_archive_list_check(&mut list_cmd, "tar")?;

            let mut cmd = Command::new("tar");
            cmd.arg("-xf").arg(archive_path).arg("-C").arg(staging_dir);
            apply_no_window(&mut cmd);
            let out = cmd
                .output()
                .map_err(|e| format!("Failed launching `tar`: {e}"))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                return Err(format!("`tar` extraction failed: {err}"));
            }
            Ok(())
        }
        ArchiveKind::Zip => {
            #[cfg(not(target_os = "windows"))]
            {
                let mut list_cmd = Command::new("unzip");
                list_cmd.arg("-Z1").arg(archive_path);
                run_archive_list_check(&mut list_cmd, "unzip")?;

                let mut unzip_cmd = Command::new("unzip");
                unzip_cmd
                    .arg("-q")
                    .arg("-o")
                    .arg(archive_path)
                    .arg("-d")
                    .arg(staging_dir);
                apply_no_window(&mut unzip_cmd);
                if let Ok(out) = unzip_cmd.output() {
                    if out.status.success() {
                        return Ok(());
                    }
                }

                let mut tar_list = Command::new("tar");
                tar_list.arg("-tf").arg(archive_path);
                run_archive_list_check(&mut tar_list, "tar")?;

                let mut tar_cmd = Command::new("tar");
                tar_cmd
                    .arg("-xf")
                    .arg(archive_path)
                    .arg("-C")
                    .arg(staging_dir);
                apply_no_window(&mut tar_cmd);
                let out = tar_cmd
                    .output()
                    .map_err(|e| format!("Failed launching unzip/tar: {e}"))?;
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr);
                    return Err(format!("ZIP extraction failed: {err}"));
                }
                Ok(())
            }
            #[cfg(target_os = "windows")]
            {
                let mut tar_list = Command::new("tar");
                tar_list.arg("-tf").arg(archive_path);
                run_archive_list_check(&mut tar_list, "tar")?;

                let mut tar_cmd = Command::new("tar");
                tar_cmd
                    .arg("-xf")
                    .arg(archive_path)
                    .arg("-C")
                    .arg(staging_dir);
                apply_no_window(&mut tar_cmd);
                if let Ok(out) = tar_cmd.output() {
                    if out.status.success() {
                        return Ok(());
                    }
                }

                let src_escaped = archive_path.to_string_lossy().replace('\'', "''");
                let dst_escaped = staging_dir.to_string_lossy().replace('\'', "''");
                let ps_script = format!(
                    "Expand-Archive -LiteralPath '{src_escaped}' -DestinationPath '{dst_escaped}' -Force"
                );
                let mut ps = Command::new("powershell");
                ps.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    &ps_script,
                ]);
                apply_no_window(&mut ps);
                let out = ps
                    .output()
                    .map_err(|e| format!("Failed launching PowerShell Expand-Archive: {e}"))?;
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr);
                    return Err(format!("Expand-Archive failed: {err}"));
                }
                Ok(())
            }
        }
    }
}

fn find_files_recursive(root: &Path, targets: &[&str], out: &mut HashMap<String, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            find_files_recursive(&p, targets, out);
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        for target in targets {
            let matches = if cfg!(target_os = "windows") {
                fname.eq_ignore_ascii_case(target)
            } else {
                fname == *target
            };
            if matches && !out.contains_key(*target) {
                out.insert((*target).to_string(), p.clone());
            }
        }
    }
}

fn install_executable_atomically(src: &Path, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating bin directory: {e}"))?;
    }
    let tmp = dest.with_extension("tmp");
    std::fs::copy(src, &tmp).map_err(|e| format!("Failed copying {}: {e}", dest.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&tmp, perms)
            .map_err(|e| format!("Failed marking {} executable: {e}", dest.display()))?;
    }

    #[cfg(target_os = "macos")]
    {
        let mut xattr = Command::new("xattr");
        xattr.args(["-d", "com.apple.quarantine"]).arg(&tmp);
        apply_no_window(&mut xattr);
        let _ = xattr.output();
    }

    #[cfg(target_os = "windows")]
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }

    std::fs::rename(&tmp, dest)
        .map_err(|e| format!("Failed activating binary {}: {e}", dest.display()))?;
    Ok(())
}

fn verify_binary_runs(bin: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    apply_no_window(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| format!("Failed executing downloaded binary {}: {e}", bin.display()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "Downloaded binary {} failed check ({:?}): {}",
            bin.display(),
            out.status.code(),
            err.trim()
        ));
    }
    let combined = String::from_utf8_lossy(&out.stdout);
    Ok(combined.lines().next().unwrap_or("ok").trim().to_string())
}

fn copy_dir_no_symlinks(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("Failed creating {}: {e}", dst.display()))?;
    let entries =
        std::fs::read_dir(src).map_err(|e| format!("Failed reading {}: {e}", src.display()))?;
    for entry in entries.flatten() {
        let sp = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&sp) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let dp = dst.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_no_symlinks(&sp, &dp)?;
        } else if meta.is_file() {
            std::fs::copy(&sp, &dp).map_err(|e| format!("Failed copying {}: {e}", dp.display()))?;
        }
    }
    Ok(())
}

pub(crate) fn parse_martin_riedl_links(html: &str, mac_arch: &str) -> Option<(String, String)> {
    // Match href/path occurrences like `/download/macos/arm64/<id>/ffmpeg.zip` and `ffprobe.zip`
    let prefix = format!("/download/macos/{mac_arch}/");
    let mut dirs_in_order: Vec<String> = Vec::new();
    let mut has_ffmpeg: HashSet<String> = HashSet::new();
    let mut has_ffprobe: HashSet<String> = HashSet::new();

    for part in html.split(&prefix).skip(1) {
        let Some(end) = part.find(['"', '\'', '<', ' ', '\n', '\r']) else {
            continue;
        };
        let rel = &part[..end];
        let Some((build_id, file)) = rel.split_once('/') else {
            continue;
        };
        if build_id.is_empty() || build_id.contains("..") {
            continue;
        }
        let bid = build_id.to_string();
        if !dirs_in_order.contains(&bid) {
            dirs_in_order.push(bid.clone());
        }
        if file == "ffmpeg.zip" {
            has_ffmpeg.insert(bid);
        } else if file == "ffprobe.zip" {
            has_ffprobe.insert(bid);
        }
    }

    // Prefer non-snapshot stable releases (`_9.1` etc., without `_N-` commit snapshot prefix) first.
    let best_release = dirs_in_order
        .iter()
        .find(|b| !b.contains("_N-") && has_ffmpeg.contains(*b) && has_ffprobe.contains(*b));
    let any_complete = dirs_in_order
        .iter()
        .find(|b| has_ffmpeg.contains(*b) && has_ffprobe.contains(*b));

    let chosen = best_release.or(any_complete)?;
    Some((
        format!("https://ffmpeg.martin-riedl.de/download/macos/{mac_arch}/{chosen}/ffmpeg.zip"),
        format!("https://ffmpeg.martin-riedl.de/download/macos/{mac_arch}/{chosen}/ffprobe.zip"),
    ))
}

fn resolve_ffmpeg_fallback_url(os: &str, arch: &str) -> Option<DownloadArchiveSpec> {
    match (os, arch) {
        ("macos", "aarch64") => Some(DownloadArchiveSpec {
            label: "ffmpeg + ffprobe (macOS arm64)".to_string(),
            url: "https://github.com/Tyrrrz/FFmpegBin/releases/latest/download/ffmpeg-osx-arm64.zip".to_string(),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 5_000_000,
        }),
        ("macos", "x86_64") => Some(DownloadArchiveSpec {
            label: "ffmpeg + ffprobe (macOS x64)".to_string(),
            url: "https://github.com/Tyrrrz/FFmpegBin/releases/latest/download/ffmpeg-osx-x64.zip".to_string(),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 5_000_000,
        }),
        ("windows", "x86_64") => Some(DownloadArchiveSpec {
            label: "ffmpeg + ffprobe (Windows x64)".to_string(),
            url: "https://github.com/Tyrrrz/FFmpegBin/releases/latest/download/ffmpeg-windows-x64.zip".to_string(),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 5_000_000,
        }),
        ("windows", "aarch64") => Some(DownloadArchiveSpec {
            label: "ffmpeg + ffprobe (Windows arm64)".to_string(),
            url: "https://github.com/Tyrrrz/FFmpegBin/releases/latest/download/ffmpeg-windows-arm64.zip".to_string(),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 5_000_000,
        }),
        ("linux", "x86_64") => Some(DownloadArchiveSpec {
            label: "ffmpeg + ffprobe (Linux x64)".to_string(),
            url: "https://github.com/Tyrrrz/FFmpegBin/releases/latest/download/ffmpeg-linux-x64.zip".to_string(),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 5_000_000,
        }),
        ("linux", "aarch64") => Some(DownloadArchiveSpec {
            label: "ffmpeg + ffprobe (Linux arm64)".to_string(),
            url: "https://github.com/Tyrrrz/FFmpegBin/releases/latest/download/ffmpeg-linux-arm64.zip".to_string(),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 5_000_000,
        }),
        _ => None,
    }
}

fn resolve_ffmpeg_primary_specs(os: &str, arch: &str) -> Result<Vec<DownloadArchiveSpec>, String> {
    match (os, arch) {
        ("macos", "aarch64") | ("macos", "x86_64") => {
            let mac_arch = if arch == "aarch64" { "arm64" } else { "amd64" };
            if let Ok(html) = fetch_text("https://ffmpeg.martin-riedl.de/", 15) {
                if let Some((ff_url, fp_url)) = parse_martin_riedl_links(&html, mac_arch) {
                    return Ok(vec![
                        DownloadArchiveSpec {
                            label: format!("ffmpeg (macOS {mac_arch})"),
                            url: ff_url,
                            archive_kind: ArchiveKind::Zip,
                            min_bytes: 5_000_000,
                        },
                        DownloadArchiveSpec {
                            label: format!("ffprobe (macOS {mac_arch})"),
                            url: fp_url,
                            archive_kind: ArchiveKind::Zip,
                            min_bytes: 5_000_000,
                        },
                    ]);
                }
            }
            resolve_ffmpeg_fallback_url(os, arch)
                .map(|s| vec![s])
                .ok_or_else(|| format!("Unsupported platform: {os}/{arch}"))
        }
        ("windows", "x86_64") => Ok(vec![DownloadArchiveSpec {
            label: "FFmpeg GPL (Windows x64)".to_string(),
            url: "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip".to_string(),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 10_000_000,
        }]),
        ("windows", "aarch64") => Ok(vec![DownloadArchiveSpec {
            label: "FFmpeg GPL (Windows arm64)".to_string(),
            url: "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-winarm64-gpl.zip".to_string(),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 10_000_000,
        }]),
        ("linux", "x86_64") => Ok(vec![DownloadArchiveSpec {
            label: "FFmpeg GPL (Linux x64)".to_string(),
            url: "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-linux64-gpl.tar.xz".to_string(),
            archive_kind: ArchiveKind::TarXz,
            min_bytes: 10_000_000,
        }]),
        ("linux", "aarch64") => Ok(vec![DownloadArchiveSpec {
            label: "FFmpeg GPL (Linux arm64)".to_string(),
            url: "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-linuxarm64-gpl.tar.xz".to_string(),
            archive_kind: ArchiveKind::TarXz,
            min_bytes: 10_000_000,
        }]),
        _ => Err(format!(
            "Automatic FFmpeg download is not configured for {os}/{arch}. Please install manually and use Select tools folder."
        )),
    }
}

fn download_and_extract_ffmpeg_specs(
    specs: &[DownloadArchiveSpec],
    bin_dir: &Path,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<(PathBuf, PathBuf), String> {
    let tmp_root = tempfile::tempdir().map_err(|e| format!("Failed creating temp dir: {e}"))?;
    let ff_name = platform_bin_name("ffmpeg");
    let fp_name = platform_bin_name("ffprobe");
    let mut found: HashMap<String, PathBuf> = HashMap::new();
    let total = specs.len().max(1);

    for (idx, spec) in specs.iter().enumerate() {
        let archive_ext = match spec.archive_kind {
            ArchiveKind::Zip => "zip",
            ArchiveKind::TarXz => "tar.xz",
            ArchiveKind::TarGz => "tar.gz",
        };
        let archive_path = tmp_root.path().join(format!("pkg_{idx}.{archive_ext}"));
        let stage_dir = tmp_root.path().join(format!("stage_{idx}"));
        download_url_with_progress(
            RESOURCE_ID_FFMPEG,
            &spec.url,
            &archive_path,
            spec.min_bytes,
            &spec.label,
            idx + 1,
            total,
            600,
            on_progress,
        )?;
        extract_archive_safely(&archive_path, spec.archive_kind, &stage_dir)?;
        find_files_recursive(&stage_dir, &[&ff_name, &fp_name], &mut found);
    }

    let ff_src = found
        .get(&ff_name)
        .ok_or_else(|| format!("Downloaded archive did not contain `{ff_name}`."))?;
    let fp_src = found
        .get(&fp_name)
        .ok_or_else(|| format!("Downloaded archive did not contain `{fp_name}`."))?;

    let ff_dest = bin_dir.join(&ff_name);
    let fp_dest = bin_dir.join(&fp_name);
    install_executable_atomically(ff_src, &ff_dest)?;
    install_executable_atomically(fp_src, &fp_dest)?;

    verify_binary_runs(&ff_dest, &["-version"])?;
    verify_binary_runs(&fp_dest, &["-version"])?;

    Ok((ff_dest, fp_dest))
}

fn download_ffmpeg_and_ffprobe(
    db: &Database,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<(), String> {
    let bin_dir = managed_tools_bin_dir(&db.app_data_dir);
    let primary = resolve_ffmpeg_primary_specs(std::env::consts::OS, std::env::consts::ARCH)?;
    let res = (|| -> Result<(PathBuf, PathBuf), String> {
        match download_and_extract_ffmpeg_specs(&primary, &bin_dir, on_progress) {
            Ok(pair) => Ok(pair),
            Err(primary_err) => {
                if let Some(fb) =
                    resolve_ffmpeg_fallback_url(std::env::consts::OS, std::env::consts::ARCH)
                {
                    let same_url = primary.len() == 1 && primary[0].url == fb.url;
                    if !same_url {
                        return download_and_extract_ffmpeg_specs(&[fb], &bin_dir, on_progress)
                            .map_err(|fb_err| {
                                format!(
                                    "Primary download failed ({primary_err}); fallback also failed ({fb_err})."
                                )
                            });
                    }
                }
                Err(primary_err)
            }
        }
    })();

    clear_model_download_progress(RESOURCE_ID_FFMPEG, on_progress);
    let (ff_dest, fp_dest) = res?;

    db.set_setting("tools_dir", &bin_dir.to_string_lossy())?;
    db.set_setting("ffmpeg_path", &ff_dest.to_string_lossy())?;
    db.set_setting("ffprobe_path", &fp_dest.to_string_lossy())?;
    Ok(())
}

fn par2_asset_suffix(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64") => Some("macos-arm64.zip"),
        ("macos", "x86_64") => Some("macos-amd64.zip"),
        ("windows", "x86_64") => Some("win-x64.zip"),
        ("windows", "aarch64") => Some("win-arm64.zip"),
        ("linux", "x86_64") => Some("linux-amd64.zip"),
        ("linux", "aarch64") => Some("linux-arm64.zip"),
        _ => None,
    }
}

fn resolve_par2_download_spec(os: &str, arch: &str) -> Result<DownloadArchiveSpec, String> {
    let suffix = par2_asset_suffix(os, arch)
        .ok_or_else(|| format!("PAR2 prebuilt archive unavailable for {os}/{arch}."))?;

    if let Ok(json_txt) = fetch_text(PAR2_LATEST_API, 12) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&json_txt) {
            if let Some(assets) = val.get("assets").and_then(|a| a.as_array()) {
                for a in assets {
                    let Some(url) = a.get("browser_download_url").and_then(|u| u.as_str()) else {
                        continue;
                    };
                    if url.ends_with(suffix)
                        || (os == "macos" && url.ends_with("macos-universal.zip"))
                    {
                        return Ok(DownloadArchiveSpec {
                            label: "par2cmdline-turbo".to_string(),
                            url: url.to_string(),
                            archive_kind: ArchiveKind::Zip,
                            min_bytes: 50_000,
                        });
                    }
                }
            }
        }
    }

    Ok(DownloadArchiveSpec {
        label: "par2cmdline-turbo".to_string(),
        url: format!(
            "https://github.com/animetosho/par2cmdline-turbo/releases/download/v{PAR2_FALLBACK_VERSION}/par2cmdline-turbo-{PAR2_FALLBACK_VERSION}-{suffix}"
        ),
        archive_kind: ArchiveKind::Zip,
        min_bytes: 50_000,
    })
}

fn download_par2(
    db: &Database,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<(), String> {
    let spec = resolve_par2_download_spec(std::env::consts::OS, std::env::consts::ARCH)?;
    let bin_dir = managed_tools_bin_dir(&db.app_data_dir);
    let par2_name = platform_bin_name("par2");

    let res = (|| -> Result<PathBuf, String> {
        let tmp_root = tempfile::tempdir().map_err(|e| format!("Failed creating temp dir: {e}"))?;
        let archive_path = tmp_root.path().join("par2.zip");
        let stage_dir = tmp_root.path().join("stage");
        download_url_with_progress(
            RESOURCE_ID_PAR2,
            &spec.url,
            &archive_path,
            spec.min_bytes,
            &spec.label,
            1,
            1,
            180,
            on_progress,
        )?;
        extract_archive_safely(&archive_path, spec.archive_kind, &stage_dir)?;
        let mut found = HashMap::new();
        find_files_recursive(&stage_dir, &[&par2_name], &mut found);
        let src = found
            .get(&par2_name)
            .ok_or_else(|| format!("Downloaded archive did not contain `{par2_name}`."))?;
        let dest = bin_dir.join(&par2_name);
        install_executable_atomically(src, &dest)?;
        let _ = verify_binary_runs(&dest, &["--version"]);
        Ok(dest)
    })();

    clear_model_download_progress(RESOURCE_ID_PAR2, on_progress);
    let dest = res?;
    db.set_setting("par2_path", &dest.to_string_lossy())?;
    Ok(())
}

pub(crate) fn parse_exiftool_archive_names(html: &str) -> (Option<String>, Option<String>) {
    let mut tar_gz = None;
    let mut win_zip = None;
    for marker in ["Image-ExifTool-", "exiftool-"] {
        for segment in html.split(marker).skip(1) {
            let Some(end) = segment.find(['"', '\'', '<', ' ', '/', '?']) else {
                continue;
            };
            let cand = format!("{marker}{}", &segment[..end]);
            if tar_gz.is_none() && cand.starts_with("Image-ExifTool-") && cand.ends_with(".tar.gz")
            {
                tar_gz = Some(cand);
            } else if win_zip.is_none()
                && cand.starts_with("exiftool-")
                && cand.ends_with("_64.zip")
            {
                win_zip = Some(cand);
            }
        }
    }
    (tar_gz, win_zip)
}

fn resolve_exiftool_download_spec(os: &str) -> DownloadArchiveSpec {
    let parsed = fetch_text(EXIFTOOL_INDEX_URL, 12)
        .ok()
        .map(|html| parse_exiftool_archive_names(&html))
        .unwrap_or((None, None));
    if os == "windows" {
        let filename = parsed
            .1
            .unwrap_or_else(|| format!("exiftool-{EXIFTOOL_FALLBACK_VERSION}_64.zip"));
        DownloadArchiveSpec {
            label: format!("ExifTool ({filename})"),
            url: format!("https://sourceforge.net/projects/exiftool/files/{filename}/download"),
            archive_kind: ArchiveKind::Zip,
            min_bytes: 500_000,
        }
    } else {
        let filename = parsed
            .0
            .unwrap_or_else(|| format!("Image-ExifTool-{EXIFTOOL_FALLBACK_VERSION}.tar.gz"));
        DownloadArchiveSpec {
            label: format!("ExifTool ({filename})"),
            url: format!("https://sourceforge.net/projects/exiftool/files/{filename}/download"),
            archive_kind: ArchiveKind::TarGz,
            min_bytes: 500_000,
        }
    }
}

fn download_exiftool(
    db: &Database,
    on_progress: Option<&(dyn Fn(&ModelDownloadProgress) + Send + Sync)>,
) -> Result<(), String> {
    let spec = resolve_exiftool_download_spec(std::env::consts::OS);
    let dest_dir = managed_exiftool_dir(&db.app_data_dir);

    let res = (|| -> Result<PathBuf, String> {
        let tmp_root = tempfile::tempdir().map_err(|e| format!("Failed creating temp dir: {e}"))?;
        let ext = match spec.archive_kind {
            ArchiveKind::Zip => "zip",
            ArchiveKind::TarGz => "tar.gz",
            ArchiveKind::TarXz => "tar.xz",
        };
        let archive_path = tmp_root.path().join(format!("exiftool.{ext}"));
        let stage_dir = tmp_root.path().join("stage");
        download_url_with_progress(
            RESOURCE_ID_EXIFTOOL,
            &spec.url,
            &archive_path,
            spec.min_bytes,
            &spec.label,
            1,
            1,
            180,
            on_progress,
        )?;
        extract_archive_safely(&archive_path, spec.archive_kind, &stage_dir)?;

        let candidates: &[&str] = if cfg!(target_os = "windows") {
            &["exiftool.exe", "exiftool(-k).exe", "ExifTool.exe"]
        } else {
            &["exiftool"]
        };
        let mut found = HashMap::new();
        find_files_recursive(&stage_dir, candidates, &mut found);
        let src_bin = candidates
            .iter()
            .find_map(|c| found.get(*c))
            .ok_or_else(|| {
                "Downloaded ExifTool archive did not contain the exiftool executable.".to_string()
            })?;
        let src_root = src_bin
            .parent()
            .ok_or_else(|| "Missing ExifTool parent folder.".to_string())?;

        std::fs::create_dir_all(&dest_dir)
            .map_err(|e| format!("Failed creating ExifTool directory: {e}"))?;

        let lib_sub = if cfg!(target_os = "windows") {
            "exiftool_files"
        } else {
            "lib"
        };
        let src_lib = src_root.join(lib_sub);
        if src_lib.is_dir() {
            copy_dir_no_symlinks(&src_lib, &dest_dir.join(lib_sub))?;
        }

        let target_name = if cfg!(target_os = "windows") {
            "exiftool.exe"
        } else {
            "exiftool"
        };
        let final_bin = dest_dir.join(target_name);
        install_executable_atomically(src_bin, &final_bin)?;
        verify_binary_runs(&final_bin, &["-ver"])?;
        Ok(final_bin)
    })();

    clear_model_download_progress(RESOURCE_ID_EXIFTOOL, on_progress);
    let final_bin = res?;
    db.set_setting("exiftool_path", &final_bin.to_string_lossy())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_archive_entry_path_rejects_traversal_and_absolute() {
        assert!(validate_archive_entry_path("../ffmpeg").is_err());
        assert!(validate_archive_entry_path("bin/../../etc/passwd").is_err());
        assert!(validate_archive_entry_path("/usr/bin/ffmpeg").is_err());
        assert!(validate_archive_entry_path(r"\\server\share\file").is_err());
        assert!(validate_archive_entry_path(r"C:\Windows\System32\cmd.exe").is_err());
        assert!(validate_archive_entry_path("ffmpeg-master-win64/bin/ffmpeg.exe").is_ok());
        assert!(validate_archive_entry_path("ffmpeg").is_ok());
    }

    #[test]
    fn platform_targets_cover_supported_desktop_arches() {
        for (os, arch) in [
            ("macos", "aarch64"),
            ("macos", "x86_64"),
            ("windows", "x86_64"),
            ("windows", "aarch64"),
            ("linux", "x86_64"),
            ("linux", "aarch64"),
        ] {
            assert!(
                resolve_ffmpeg_fallback_url(os, arch).is_some(),
                "missing ffmpeg fallback for {os}/{arch}"
            );
            assert!(
                par2_asset_suffix(os, arch).is_some(),
                "missing par2 target for {os}/{arch}"
            );
        }
    }

    #[test]
    fn parse_martin_riedl_links_prefers_matching_release_pair() {
        let html = r#"
          <a href="/download/macos/arm64/1796_N-129481/ffmpeg.zip">snap ff</a>
          <a href="/download/macos/arm64/1795_9.1/ffmpeg.zip">rel ff</a>
          <a href="/download/macos/arm64/1795_9.1/ffprobe.zip">rel fp</a>
        "#;
        let pair = parse_martin_riedl_links(html, "arm64").expect("pair");
        assert_eq!(
            pair.0,
            "https://ffmpeg.martin-riedl.de/download/macos/arm64/1795_9.1/ffmpeg.zip"
        );
        assert_eq!(
            pair.1,
            "https://ffmpeg.martin-riedl.de/download/macos/arm64/1795_9.1/ffprobe.zip"
        );
    }

    #[test]
    fn parse_exiftool_links_extracts_both_platforms() {
        let html = r#"
          <a href="https://sourceforge.net/projects/exiftool/files/Image-ExifTool-13.70.tar.gz/download">src</a>
          <a href="https://sourceforge.net/projects/exiftool/files/exiftool-13.70_64.zip/download">win</a>
        "#;
        let (tar_gz, win_zip) = parse_exiftool_archive_names(html);
        assert_eq!(tar_gz.as_deref(), Some("Image-ExifTool-13.70.tar.gz"));
        assert_eq!(win_zip.as_deref(), Some("exiftool-13.70_64.zip"));
    }

    #[test]
    fn managed_tools_bin_dir_discovered_automatically() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = managed_tools_bin_dir(tmp.path());
        std::fs::create_dir_all(&bin_dir).unwrap();
        let ff = bin_dir.join(platform_bin_name("ffmpeg"));
        let fp = bin_dir.join(platform_bin_name("ffprobe"));
        std::fs::write(&ff, b"#!/bin/sh\necho ok\n").unwrap();
        std::fs::write(&fp, b"#!/bin/sh\necho ok\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&ff, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(&fp, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let pair = crate::tools::find_tool_pair_with_context(
            Some(tmp.path()),
            None,
            None,
            None,
            &[],
            None,
            false,
        )
        .unwrap();
        assert_eq!(pair.0, ff);
        assert_eq!(pair.1, fp);
    }
}
