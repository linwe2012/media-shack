#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use crate::db::Database;
use crate::models::ProbeResult;
use crate::planner::{is_blocked_input_path, probe_file};
use crate::platform::{capture_file_identity, capture_file_stat_identity, disk_space_for_path};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use uuid::Uuid;

pub const MEDIA_VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "avi", "webm", "mts", "m2ts", "ts", "mpg", "mpeg", "wmv", "flv",
    "3gp", "3g2", "vob", "ogv", "mxf", "dv", "divx", "asf", "rmvb",
];

pub const MEDIA_IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "heic", "heif", "bmp", "tif", "tiff", "gif",
];

pub const MEDIA_AUDIO_EXTS: &[&str] = &[
    "mp3", "aac", "m4a", "flac", "wav", "ogg", "opus", "wma", "alac", "aiff",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(i32)]
pub enum AnalysisLevel {
    Level0Filesystem = 0,
    Level1Ffprobe = 1,
    Level2ThumbnailFingerprint = 2,
    Level3HashesPerceptual = 3,
    Level4OcrSemantic = 4,
    Level5DeepIntegrity = 5,
}

impl AnalysisLevel {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Level0Filesystem,
            1 => Self::Level1Ffprobe,
            2 => Self::Level2ThumbnailFingerprint,
            3 => Self::Level3HashesPerceptual,
            4 => Self::Level4OcrSemantic,
            _ => Self::Level5DeepIntegrity,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeRecord {
    pub volume_id: String,
    pub mount_point: String,
    pub label: Option<String>,
    pub fs_type: Option<String>,
    pub storage_kind: String,
    pub is_online: bool,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub last_seen_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryRoot {
    pub id: String,
    pub path: String,
    pub root_type: String,
    pub volume_id: Option<String>,
    pub label: Option<String>,
    pub recursive: bool,
    pub exclusions: Vec<String>,
    pub include_hidden: bool,
    pub auto_analysis_level: i32,
    pub is_enabled: bool,
    pub last_scan_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogTagBadge {
    pub id: String,
    pub name: String,
    pub namespace: Option<String>,
    pub color: Option<String>,
    pub source: String,
    pub confidence: f64,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub asset_id: String,
    pub file_key: String,
    pub location_id: String,
    pub root_id: Option<String>,
    pub path: String,
    pub filename: String,
    pub parent_dir: String,
    pub extension: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub creator: Option<String>,
    pub recorded_at: Option<String>,
    pub media_type: String,
    pub volume_id: String,
    pub os_file_id: String,
    pub size_bytes: u64,
    pub mtime_ns: i64,
    pub head_hash: String,
    pub blake3_hash: Option<String>,
    pub sha256_hash: Option<String>,
    pub link_count: u64,
    pub analysis_level: i32,
    pub duration_secs: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub bitrate: Option<u64>,
    pub fps: Option<f64>,
    pub pix_fmt: Option<String>,
    pub vr_projection: Option<String>,
    pub thumbnail_path: Option<String>,
    pub integrity_status: String,
    pub is_online: bool,
    pub tags: Vec<CatalogTagBadge>,
    pub duplicate_group_count: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaRelationshipRecord {
    pub id: String,
    pub source_asset_id: String,
    pub target_asset_id: String,
    pub source_file_key: Option<String>,
    pub target_file_key: Option<String>,
    pub relationship_type: String,
    pub details_json: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetDetail {
    pub entry: CatalogEntry,
    pub probe: Option<ProbeResult>,
    pub locations: Vec<FileLocationRecord>,
    pub relationships: Vec<MediaRelationshipRecord>,
    pub ocr_snippets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileLocationRecord {
    pub location_id: String,
    pub file_key: String,
    pub root_id: Option<String>,
    pub path: String,
    pub filename: String,
    pub parent_dir: String,
    pub extension: String,
    pub is_current: bool,
    pub is_online: bool,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CatalogFilter {
    pub file_keys: Option<Vec<String>>,
    pub search_text: Option<String>,
    pub root_id: Option<String>,
    pub directory_prefix: Option<String>,
    pub include_tags: Vec<String>,
    pub exclude_tags: Vec<String>,
    pub tag_match_mode: Option<String>, // "and" | "or"
    pub media_type: Option<String>,
    pub codec: Option<String>,
    pub min_width: Option<u32>,
    pub max_width: Option<u32>,
    pub min_height: Option<u32>,
    pub min_bitrate: Option<u64>,
    pub max_bitrate: Option<u64>,
    pub min_duration: Option<f64>,
    pub max_duration: Option<f64>,
    pub min_size_bytes: Option<u64>,
    pub max_size_bytes: Option<u64>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub mtime_from: Option<i64>,
    pub mtime_to: Option<i64>,
    pub integrity_status: Option<String>,
    pub only_duplicates: bool,
    pub only_untagged: bool,
    pub only_watermarked: bool,
    pub creator: Option<String>,
    pub ocr_query: Option<String>,
    pub vr_only: bool,
    pub online_only: Option<bool>, // Some(true) => online, Some(false) => offline, None => all
    pub sort_by: Option<String>,
    pub sort_dir: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogPage {
    pub items: Vec<CatalogEntry>,
    pub total_count: usize,
    pub total_bytes: u64,
    pub online_count: usize,
    pub offline_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanLibraryReport {
    pub root_id: String,
    pub discovered_files: usize,
    pub added_files: usize,
    pub unchanged_files: usize,
    pub moved_or_renamed_files: usize,
    pub metadata_only_updated: usize,
    pub content_changed_files: usize,
    pub marked_offline: usize,
    pub retired_file_keys: Vec<String>,
    pub retired_location_ids: Vec<String>,
    pub skipped_files: usize,
    pub probed_files: usize,
    pub canceled: bool,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone)]
struct RootEntryCache {
    location_id: String,
    file_key: String,
    os_file_id: String,
    size_bytes: u64,
    mtime_ns: i64,
    analysis_level: i32,
}

struct PendingScannedFile {
    norm_path: String,
    filename: String,
    parent_dir: String,
    extension: String,
    media_type: String,
    path: PathBuf,
    fingerprint: crate::models::SourceFingerprint,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogStats {
    pub total_assets: usize,
    pub total_files: usize,
    pub online_files: usize,
    pub offline_files: usize,
    pub total_bytes: u64,
    pub total_tags: usize,
    pub duplicate_edges: usize,
    pub corrupted_count: usize,
}

pub fn classify_media_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if MEDIA_VIDEO_EXTS.contains(&ext.as_str()) {
        "video"
    } else if MEDIA_IMAGE_EXTS.contains(&ext.as_str()) {
        "image"
    } else if MEDIA_AUDIO_EXTS.contains(&ext.as_str()) {
        "audio"
    } else {
        "other"
    }
}

pub fn is_supported_catalog_media(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    MEDIA_VIDEO_EXTS.contains(&ext.as_str())
        || MEDIA_IMAGE_EXTS.contains(&ext.as_str())
        || MEDIA_AUDIO_EXTS.contains(&ext.as_str())
}

/// Convert long Windows paths to extended-length `\\?\` paths safely for std::fs calls.
pub fn to_long_fs_path(path: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let s = path.to_string_lossy();
        if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
            return path.to_path_buf();
        }
        if path.is_absolute() && s.len() >= 240 {
            if let Some(unc) = s.strip_prefix(r"\\") {
                return PathBuf::from(format!(r"\\?\UNC\{unc}"));
            }
            return PathBuf::from(format!(r"\\?\{s}"));
        }
    }
    path.to_path_buf()
}

pub fn normalize_display_path(path: &Path) -> String {
    let s = path.to_string_lossy().to_string();
    #[cfg(target_os = "windows")]
    {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return rest.to_string();
        }
    }
    s
}

fn normalize_parent_canonical_display_path(path: &Path) -> String {
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if !parent.as_os_str().is_empty() {
            if let Ok(canon_parent) = parent.canonicalize() {
                return normalize_display_path(&canon_parent.join(name));
            }
        }
    }
    normalize_display_path(path)
}

/// Rebind a catalog location after an explicit replacement without rescanning the
/// library. The old physical file record remains as an offline historical location;
/// the replacement gets a fresh file record under the same logical media asset.
pub fn rebind_replaced_catalog_location(
    db: &Database,
    old_path: &Path,
    new_path: &Path,
    fingerprint: &crate::models::SourceFingerprint,
) -> Result<bool, String> {
    let old_norm = normalize_display_path(old_path);
    let new_norm = normalize_parent_canonical_display_path(new_path);
    let filename = new_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| new_norm.clone());
    let parent_dir = Path::new(&new_norm)
        .parent()
        .map(normalize_display_path)
        .unwrap_or_default();
    let extension = new_path
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let now = Utc::now().timestamp();

    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let find_current =
        |candidate: &str| -> Result<Option<(String, String, Option<String>)>, String> {
            tx.query_row(
                "SELECT fl.location_id, fl.file_key, mf.asset_id
             FROM file_locations fl JOIN media_files mf ON mf.file_key = fl.file_key
             WHERE fl.path = ?1 AND fl.is_current = 1 LIMIT 1",
                params![candidate],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
        };
    let mut old = find_current(&old_norm)?;
    if old.is_none() {
        let old_parent_canon = normalize_parent_canonical_display_path(old_path);
        if old_parent_canon != old_norm {
            old = find_current(&old_parent_canon)?;
        }
    }
    let Some((old_location_id, old_file_key, asset_id)) = old else {
        tx.commit().map_err(|e| e.to_string())?;
        return Ok(false);
    };
    let Some(asset_id) = asset_id else {
        tx.commit().map_err(|e| e.to_string())?;
        return Ok(false);
    };

    let root_id: Option<String> = tx
        .query_row(
            "SELECT root_id FROM file_locations WHERE location_id = ?1",
            params![old_location_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    tx.execute(
        "UPDATE file_locations SET is_current = 0, is_online = 0, last_seen_at = ?1 WHERE location_id = ?2",
        params![now, old_location_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE media_files SET is_online = EXISTS(
             SELECT 1 FROM file_locations WHERE file_key = ?1 AND is_current = 1 AND is_online = 1
         ), updated_at = ?2 WHERE file_key = ?1",
        params![old_file_key, now],
    )
    .map_err(|e| e.to_string())?;

    let new_file_key = Uuid::new_v4().to_string();
    let new_location_id = Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO media_files (
            file_key, asset_id, volume_id, os_file_id, size_bytes, mtime_ns, head_hash,
            blake3_hash, link_count, analysis_level, integrity_status, is_online,
            last_seen_at, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 'unverified', 1, ?10, ?10, ?10)",
        params![
            new_file_key,
            asset_id,
            fingerprint.volume_id,
            fingerprint.file_id,
            fingerprint.size_bytes as i64,
            fingerprint.mtime_ns,
            fingerprint.head_hash,
            fingerprint.full_blake3,
            fingerprint.link_count as i64,
            now,
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO file_locations (
            location_id, file_key, root_id, path, filename, parent_dir, extension,
            is_current, is_online, first_seen_at, last_seen_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 1, ?8, ?8)",
        params![
            new_location_id,
            new_file_key,
            root_id,
            new_norm,
            filename,
            parent_dir,
            extension,
            now,
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at)
         VALUES (?1, ?2, 'head_tail', 'fnv64_v1', ?3, ?4)",
        params![
            Uuid::new_v4().to_string(),
            new_file_key,
            fingerprint.head_hash,
            now
        ],
    )
    .map_err(|e| e.to_string())?;
    refresh_fts_row_tx(&tx, &asset_id)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn detect_storage_kind(path: &Path) -> String {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let s = normalize_display_path(path);
        if s.starts_with(r"\\") {
            return "network".to_string();
        }
        if let Ok(vs) = disk_space_for_path(path) {
            let wide: Vec<u16> = std::ffi::OsStr::new(&vs.mount_point)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let dt = unsafe { GetDriveTypeW(wide.as_ptr()) };
            return match dt {
                2 => "removable".to_string(),
                3 => "fixed_disk".to_string(),
                4 => "network".to_string(),
                _ => "unknown".to_string(),
            };
        }
        return "unknown".to_string();
    }
    #[cfg(target_os = "macos")]
    {
        let s = path.to_string_lossy();
        if s.starts_with("/Volumes/") {
            return "removable".to_string();
        }
        "ssd".to_string()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "unknown".to_string()
    }
}

fn is_hidden_entry(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    #[cfg(target_os = "windows")]
    {
        if name.starts_with('.') {
            return true;
        }
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
        if let Ok(m) = std::fs::symlink_metadata(to_long_fs_path(path)) {
            let attrs = m.file_attributes();
            if (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0 {
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        name.starts_with('.')
    }
}

fn matches_exclusions(path: &Path, exclusions: &[String]) -> bool {
    if exclusions.is_empty() {
        return false;
    }
    let full_lower = normalize_display_path(path).to_ascii_lowercase();
    let name_lower = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    for pat in exclusions {
        let p = pat.trim().to_ascii_lowercase();
        if p.is_empty() {
            continue;
        }
        if let Some(ext_pat) = p.strip_prefix("*.") {
            if name_lower.ends_with(&format!(".{ext_pat}")) {
                return true;
            }
        } else if name_lower == p || full_lower.contains(&p) {
            return true;
        }
    }
    false
}

pub fn add_library_root(
    db: &Database,
    raw_path: &Path,
    label: Option<&str>,
    recursive: bool,
    exclusions: Vec<String>,
    include_hidden: bool,
    auto_analysis_level: i32,
) -> Result<LibraryRoot, String> {
    let fs_path = to_long_fs_path(raw_path);
    let meta = std::fs::symlink_metadata(&fs_path)
        .map_err(|e| format!("Cannot access path {}: {e}", raw_path.display()))?;
    if meta.file_type().is_symlink() {
        return Err("Symlink roots are blocked for safety.".to_string());
    }
    let root_type = if meta.is_file() {
        "file".to_string()
    } else if normalize_display_path(raw_path).starts_with(r"\\") {
        "network".to_string()
    } else if raw_path.parent().is_none() {
        "drive".to_string()
    } else {
        "directory".to_string()
    };

    let canon = fs_path.canonicalize().unwrap_or(fs_path);
    let norm_path = normalize_display_path(&canon);
    let now = Utc::now().timestamp();
    let vol_stats = disk_space_for_path(&canon).ok();
    let volume_id = vol_stats.as_ref().map(|v| v.volume_id.clone());

    if let Some(ref vs) = vol_stats {
        upsert_volume_record(
            db,
            &VolumeRecord {
                volume_id: vs.volume_id.clone(),
                mount_point: vs.mount_point.clone(),
                label: None,
                fs_type: None,
                storage_kind: detect_storage_kind(&canon),
                is_online: true,
                total_bytes: vs.total_bytes,
                free_bytes: vs.free_bytes,
                last_seen_at: now,
            },
        )?;
    }

    let conn = db.lock_conn()?;
    let existing_id: Option<String> = conn
        .query_row(
            "SELECT id FROM library_roots WHERE path = ?1",
            params![norm_path],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let id = existing_id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let excl_json = serde_json::to_string(&exclusions).map_err(|e| e.to_string())?;
    let lbl = label.map(str::to_string).or_else(|| {
        canon
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| Some(norm_path.clone()))
    });

    conn.execute(
        "INSERT INTO library_roots (
            id, path, root_type, volume_id, label, recursive, exclusions_json,
            include_hidden, auto_analysis_level, is_enabled, last_scan_at, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, NULL, ?10)
         ON CONFLICT(id) DO UPDATE SET
            root_type = excluded.root_type,
            volume_id = excluded.volume_id,
            label = COALESCE(excluded.label, library_roots.label),
            recursive = excluded.recursive,
            exclusions_json = excluded.exclusions_json,
            include_hidden = excluded.include_hidden,
            auto_analysis_level = excluded.auto_analysis_level,
            is_enabled = 1",
        params![
            id,
            norm_path,
            root_type,
            volume_id,
            lbl,
            recursive as i64,
            excl_json,
            include_hidden as i64,
            auto_analysis_level.clamp(0, 5),
            now
        ],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);

    get_library_root(db, &id)?.ok_or_else(|| "Failed to load library root".to_string())
}

pub fn get_library_root(db: &Database, root_id: &str) -> Result<Option<LibraryRoot>, String> {
    let list = list_library_roots(db)?;
    Ok(list.into_iter().find(|r| r.id == root_id))
}

pub fn list_library_roots(db: &Database) -> Result<Vec<LibraryRoot>, String> {
    let conn = db.lock_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT id, path, root_type, volume_id, label, recursive, exclusions_json,
                    include_hidden, auto_analysis_level, is_enabled, last_scan_at, created_at
             FROM library_roots ORDER BY created_at ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let excl_s: String = r.get(6)?;
            Ok(LibraryRoot {
                id: r.get(0)?,
                path: r.get(1)?,
                root_type: r.get(2)?,
                volume_id: r.get(3)?,
                label: r.get(4)?,
                recursive: r.get::<_, i64>(5)? != 0,
                exclusions: serde_json::from_str(&excl_s).unwrap_or_default(),
                include_hidden: r.get::<_, i64>(7)? != 0,
                auto_analysis_level: r.get(8)?,
                is_enabled: r.get::<_, i64>(9)? != 0,
                last_scan_at: r.get(10)?,
                created_at: r.get(11)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn remove_library_root(
    db: &Database,
    root_id: &str,
    remove_entries: bool,
) -> Result<(), String> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    if remove_entries {
        let file_keys: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT DISTINCT file_key FROM file_locations WHERE root_id = ?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![root_id], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        tx.execute(
            "DELETE FROM file_locations WHERE root_id = ?1",
            params![root_id],
        )
        .map_err(|e| e.to_string())?;
        for fk in file_keys {
            let rem: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM file_locations WHERE file_key = ?1",
                    params![fk],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if rem == 0 {
                tx.execute("DELETE FROM media_files WHERE file_key = ?1", params![fk])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.execute(
            "DELETE FROM media_fts WHERE rowid IN (
                SELECT fts_rowid FROM media_fts_lookup
                WHERE asset_id NOT IN (SELECT DISTINCT asset_id FROM media_files)
             )",
            [],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM media_fts_lookup WHERE asset_id NOT IN (SELECT DISTINCT asset_id FROM media_files)",
            [],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM media_assets WHERE asset_id NOT IN (SELECT DISTINCT asset_id FROM media_files)",
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute("DELETE FROM library_roots WHERE id = ?1", params![root_id])
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn upsert_volume_record(db: &Database, vol: &VolumeRecord) -> Result<(), String> {
    let conn = db.lock_conn()?;
    conn.execute(
        "INSERT INTO volumes (
            volume_id, mount_point, label, fs_type, storage_kind, is_online,
            total_bytes, free_bytes, last_seen_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(volume_id) DO UPDATE SET
            mount_point = excluded.mount_point,
            label = COALESCE(excluded.label, volumes.label),
            fs_type = COALESCE(excluded.fs_type, volumes.fs_type),
            storage_kind = excluded.storage_kind,
            is_online = excluded.is_online,
            total_bytes = excluded.total_bytes,
            free_bytes = excluded.free_bytes,
            last_seen_at = excluded.last_seen_at",
        params![
            vol.volume_id,
            vol.mount_point,
            vol.label,
            vol.fs_type,
            vol.storage_kind,
            vol.is_online as i64,
            vol.total_bytes as i64,
            vol.free_bytes as i64,
            vol.last_seen_at
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_volumes(db: &Database) -> Result<Vec<VolumeRecord>, String> {
    let conn = db.lock_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT volume_id, mount_point, label, fs_type, storage_kind, is_online,
                    total_bytes, free_bytes, last_seen_at
             FROM volumes ORDER BY mount_point ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(VolumeRecord {
                volume_id: r.get(0)?,
                mount_point: r.get(1)?,
                label: r.get(2)?,
                fs_type: r.get(3)?,
                storage_kind: r.get(4)?,
                is_online: r.get::<_, i64>(5)? != 0,
                total_bytes: r.get::<_, i64>(6)?.max(0) as u64,
                free_bytes: r.get::<_, i64>(7)?.max(0) as u64,
                last_seen_at: r.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Reconcile online/offline state of all registered volumes and their cataloged media.
/// Disconnected volumes stay in the catalog and are marked `is_online = 0` rather than deleted.
pub fn refresh_catalog_volumes(db: &Database) -> Result<Vec<VolumeRecord>, String> {
    let roots = list_library_roots(db)?;
    let existing = list_volumes(db)?;
    let now = Utc::now().timestamp();

    let mut checked_vols: HashMap<String, VolumeRecord> = HashMap::new();
    for v in existing {
        let mp = Path::new(&v.mount_point);
        let online = mp.exists()
            && disk_space_for_path(mp)
                .map(|cur| cur.volume_id == v.volume_id)
                .unwrap_or(false);
        let mut updated = v.clone();
        updated.is_online = online;
        if online {
            if let Ok(cur) = disk_space_for_path(mp) {
                updated.total_bytes = cur.total_bytes;
                updated.free_bytes = cur.free_bytes;
                updated.last_seen_at = now;
            }
        }
        checked_vols.insert(updated.volume_id.clone(), updated);
    }

    for r in roots {
        let rp = Path::new(&r.path);
        if rp.exists() {
            if let Ok(cur) = disk_space_for_path(rp) {
                checked_vols.insert(
                    cur.volume_id.clone(),
                    VolumeRecord {
                        volume_id: cur.volume_id,
                        mount_point: cur.mount_point,
                        label: None,
                        fs_type: None,
                        storage_kind: detect_storage_kind(rp),
                        is_online: true,
                        total_bytes: cur.total_bytes,
                        free_bytes: cur.free_bytes,
                        last_seen_at: now,
                    },
                );
            }
        }
    }

    for vol in checked_vols.values() {
        upsert_volume_record(db, vol)?;
        let conn = db.lock_conn()?;
        conn.execute(
            "UPDATE media_files SET is_online = ?1 AND EXISTS(
                SELECT 1 FROM file_locations fl WHERE fl.file_key = media_files.file_key AND fl.is_current = 1
             ) WHERE volume_id = ?2",
            params![vol.is_online as i64, vol.volume_id],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE file_locations SET is_online = ?1
             WHERE is_current = 1 AND file_key IN (SELECT file_key FROM media_files WHERE volume_id = ?2)",
            params![vol.is_online as i64, vol.volume_id],
        )
        .map_err(|e| e.to_string())?;
    }

    list_volumes(db)
}

pub fn mark_volume_offline_state(
    db: &Database,
    volume_id: &str,
    is_online: bool,
) -> Result<(), String> {
    let conn = db.lock_conn()?;
    conn.execute(
        "UPDATE volumes SET is_online = ?1 WHERE volume_id = ?2",
        params![is_online as i64, volume_id],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE media_files SET is_online = ?1 AND EXISTS(
                SELECT 1 FROM file_locations fl WHERE fl.file_key = media_files.file_key AND fl.is_current = 1
             ) WHERE volume_id = ?2",
        params![is_online as i64, volume_id],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE file_locations SET is_online = ?1
         WHERE is_current = 1 AND file_key IN (SELECT file_key FROM media_files WHERE volume_id = ?2)",
        params![is_online as i64, volume_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// A missing path is authoritative only while its original filesystem is
// reachable. Stop on any access error other than NotFound; a mount stub or a
// differently mounted replacement must not count as the original device.
pub(crate) fn missing_on_volume(path: &Path, expected_volume: &str) -> bool {
    let display = normalize_display_path(path);
    if crate::platform::extract_external_mount_root(&display)
        .is_some_and(|(mount, _)| !crate::platform::is_mount_root_online(&mount))
        || !std::fs::symlink_metadata(path)
            .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
    {
        return false;
    }
    for parent in path.ancestors().skip(1) {
        match std::fs::symlink_metadata(parent) {
            Ok(meta) => {
                return meta.is_dir()
                    && std::fs::read_dir(parent).is_ok()
                    && disk_space_for_path(parent)
                        .is_ok_and(|volume| volume.volume_id == expected_volume);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    false
}

/// Scan a registered library root incrementally.
/// Preserves identities across renames/moves/hard-links, distinguishes metadata-only vs content changes,
/// and marks vanished paths offline without deleting catalog metadata.
pub fn scan_library_root(
    db: &Database,
    root_id: &str,
    ffprobe_path: Option<&Path>,
    target_level: Option<i32>,
    cancel_flag: &Arc<AtomicBool>,
    pause_flag: Option<&Arc<AtomicBool>>,
) -> Result<ScanLibraryReport, String> {
    let started = std::time::Instant::now();
    let root = get_library_root(db, root_id)?
        .ok_or_else(|| format!("Library root not found: {root_id}"))?;
    let root_path = to_long_fs_path(Path::new(&root.path));
    if let Some((mount_root, _)) = crate::platform::extract_external_mount_root(&root.path) {
        if !crate::platform::is_mount_root_online(&mount_root) {
            return Err(format!("Folder device or share is unavailable: {}", root.path));
        }
    }
    let meta = match std::fs::symlink_metadata(&root_path) {
        Ok(meta) if meta.is_file() || meta.is_dir() => Some(meta),
        Ok(_) => return Err(format!("Cannot scan this folder location: {}", root.path)),
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                && root.volume_id.as_deref()
                    .is_some_and(|volume| missing_on_volume(&root_path, volume)) =>
        {
            None
        }
        Err(err) => return Err(format!("Cannot access folder {}: {err}", root.path)),
    };
    let scan_volume = meta.as_ref().and_then(|_| disk_space_for_path(&root_path).ok());
    if let (Some(expected), Some(volume)) = (&root.volume_id, &scan_volume) {
        if *expected != volume.volume_id {
            return Err(format!("The original folder device or share is unavailable: {}", root.path));
        }
    }
    if let Some(vs) = &scan_volume {
        let now = Utc::now().timestamp();
        upsert_volume_record(
            db,
            &VolumeRecord {
                volume_id: vs.volume_id.clone(),
                mount_point: vs.mount_point.clone(),
                label: None,
                fs_type: None,
                storage_kind: detect_storage_kind(&root_path),
                is_online: true,
                total_bytes: vs.total_bytes,
                free_bytes: vs.free_bytes,
                last_seen_at: now,
            },
        )?;
        let conn = db.lock_conn()?;
        conn.execute(
            "UPDATE library_roots SET volume_id = ?1 WHERE id = ?2",
            params![vs.volume_id, root_id],
        )
        .map_err(|e| e.to_string())?;
    }

    let analysis_goal = target_level.unwrap_or(root.auto_analysis_level).clamp(0, 5);
    let mut discovered_paths: Vec<PathBuf> = Vec::new();
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    let mut skipped_files = 0usize;

    if meta.as_ref().is_some_and(|meta| meta.is_file()) {
        if is_supported_catalog_media(&root_path) && is_blocked_input_path(&root_path).is_none() {
            discovered_paths.push(root_path.clone());
        }
    } else if meta.is_some() {
        walk_catalog_dir(
            &root_path,
            root.recursive,
            root.include_hidden,
            &root.exclusions,
            cancel_flag,
            pause_flag,
            &mut visited_dirs,
            &mut discovered_paths,
            &mut skipped_files,
        );
    }

    let mut added_files = 0usize;
    let mut unchanged_files = 0usize;
    let mut moved_or_renamed_files = 0usize;
    let mut metadata_only_updated = 0usize;
    let mut content_changed_files = 0usize;
    let mut probed_files = 0usize;

    let now = Utc::now().timestamp();
    let mut seen_current_paths: HashSet<String> = HashSet::with_capacity(discovered_paths.len());
    let mut newly_needing_probe: Vec<(String, PathBuf)> = Vec::new();
    let mut needs_higher_analysis: Vec<(String, PathBuf)> = Vec::new();
    let mut warm_observations: Vec<(String, String, String, u64)> = Vec::new();
    let mut pending_scanned_files = Vec::with_capacity(256);
    let known_root_entries: HashMap<String, RootEntryCache> = {
        let conn = db.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT fl.location_id, fl.path, mf.file_key, mf.os_file_id, mf.size_bytes, mf.mtime_ns, mf.analysis_level
             FROM file_locations fl JOIN media_files mf ON mf.file_key = fl.file_key
             WHERE fl.root_id = ?1 AND fl.is_current = 1",
        ).map_err(|e| e.to_string())?;
        let entries = stmt
            .query_map(params![root_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i32>(6)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .map(|row| {
                row.map(|(location_id, path, key, fid, size, mtime, level)| {
                    (
                        path,
                        RootEntryCache {
                            location_id,
                            file_key: key,
                            os_file_id: fid,
                            size_bytes: size as u64,
                            mtime_ns: mtime,
                            analysis_level: level,
                        },
                    )
                })
            })
            .collect::<Result<HashMap<_, _>, _>>()
            .map_err(|e| e.to_string())?;
        entries
    };

    for abs_path in &discovered_paths {
        if cancel_flag.load(Ordering::Relaxed) {
            break;
        }
        wait_while_paused(pause_flag, cancel_flag);
        if cancel_flag.load(Ordering::Relaxed) {
            break;
        }

        let norm_path = normalize_display_path(abs_path);
        seen_current_paths.insert(norm_path.clone());

        // The common case for a routine rescan: use physical stat metadata to
        // avoid reading even the head/tail fingerprint bytes. A full safe
        // fingerprint remains mandatory for every new or changed entry.
        if let Some(cached) = known_root_entries.get(&norm_path) {
            if let Ok(st) = capture_file_stat_identity(abs_path) {
                if cached.os_file_id == st.file_id
                    && cached.size_bytes == st.size_bytes
                    && cached.mtime_ns == st.mtime_ns
                {
                    warm_observations.push((
                        cached.location_id.clone(),
                        norm_path.clone(),
                        cached.file_key.clone(),
                        st.link_count,
                    ));
                    unchanged_files += 1;
                    if cached.analysis_level < 1 && analysis_goal >= 1 {
                        newly_needing_probe.push((cached.file_key.clone(), abs_path.clone()));
                    } else if cached.analysis_level < analysis_goal && analysis_goal >= 2 {
                        needs_higher_analysis.push((cached.file_key.clone(), abs_path.clone()));
                    }
                    continue;
                }
            }
        }

        let fp = match capture_file_identity(abs_path) {
            Ok(f) => f,
            Err(_) => {
                skipped_files += 1;
                continue;
            }
        };

        let filename = abs_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "media".to_string());
        let parent_dir = abs_path
            .parent()
            .map(normalize_display_path)
            .unwrap_or_default();
        let ext = abs_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let media_type = classify_media_type(abs_path).to_string();

        pending_scanned_files.push(PendingScannedFile {
            norm_path,
            filename,
            parent_dir,
            extension: ext,
            media_type,
            path: abs_path.clone(),
            fingerprint: fp,
        });
        if pending_scanned_files.len() >= 256 {
            upsert_scanned_file_batch(
                db,
                Some(root_id),
                &pending_scanned_files,
                now,
                &mut added_files,
                &mut unchanged_files,
                &mut moved_or_renamed_files,
                &mut metadata_only_updated,
                &mut content_changed_files,
                analysis_goal,
                &mut newly_needing_probe,
            )?;
            pending_scanned_files.clear();
        }
    }
    if !pending_scanned_files.is_empty() {
        upsert_scanned_file_batch(
            db,
            Some(root_id),
            &pending_scanned_files,
            now,
            &mut added_files,
            &mut unchanged_files,
            &mut moved_or_renamed_files,
            &mut metadata_only_updated,
            &mut content_changed_files,
            analysis_goal,
            &mut newly_needing_probe,
        )?;
    }

    if !warm_observations.is_empty() {
        touch_unchanged_root_entries(db, root_id, &warm_observations, now)?;
    }

    // Level 1..5 lazy analysis execution
    let mut higher_targets: Vec<(String, PathBuf)> = newly_needing_probe.clone();
    higher_targets.extend(needs_higher_analysis);
    if analysis_goal >= 1 {
        if let Some(fp_bin) = ffprobe_path {
            for (file_key, path) in &newly_needing_probe {
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                wait_while_paused(pause_flag, cancel_flag);
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                if enrich_file_with_ffprobe(db, fp_bin, file_key, path).is_ok() {
                    probed_files += 1;
                }
            }
        }
    }

    if analysis_goal >= 2 && !cancel_flag.load(Ordering::Relaxed) {
        if let Some(ff_bin) = ffprobe_path.and_then(|fp| {
            let dir = fp.parent()?;
            let name = if cfg!(target_os = "windows") {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            };
            let cand = dir.join(name);
            if cand.is_file() {
                Some(cand)
            } else {
                None
            }
        }) {
            for (file_key, _) in &higher_targets {
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                wait_while_paused(pause_flag, cancel_flag);
                if analysis_goal >= 2 {
                    if let Err(e) = crate::analysis::extract_sampled_frames(
                        db,
                        &ff_bin,
                        file_key,
                        &crate::analysis::SamplingMode::Percentage { count: 8 },
                    ) {
                        eprintln!("[media-shack] extract_sampled_frames failed for {file_key}: {e}");
                    }
                }
                let mut single_pass_hashes: Option<(String, String)> = None;
                let mut prior_b3_baseline: Option<String> = None;
                if analysis_goal >= 3 {
                    if let Err(e) = crate::duplicates::extract_or_load_perceptual_sequence(
                        db, &ff_bin, file_key,
                    ) {
                        eprintln!("[media-shack] extract_or_load_perceptual_sequence failed for {file_key}: {e}");
                    }
                    if let Ok(Some(p)) = get_current_path_for_file(db, file_key) {
                        let path_ref = Path::new(&p);
                        prior_b3_baseline = {
                            let conn = db.lock_conn()?;
                            conn.query_row(
                                "SELECT blake3_hash FROM media_files WHERE file_key = ?1",
                                params![file_key],
                                |r| r.get::<_, Option<String>>(0),
                            )
                            .optional()
                            .ok()
                            .flatten()
                            .flatten()
                        };
                        let id_before = crate::platform::capture_file_identity(path_ref).ok();
                        if let Ok((b3, s2_opt)) =
                            crate::duplicates::compute_file_hashes(path_ref, true)
                        {
                            let id_after = crate::platform::capture_file_identity(path_ref).ok();
                            let unchanged_during_read = match (&id_before, &id_after) {
                                (Some(a), Some(b)) => {
                                    a.file_id == b.file_id
                                        && a.volume_id == b.volume_id
                                        && a.size_bytes == b.size_bytes
                                        && a.mtime_ns == b.mtime_ns
                                }
                                _ => false,
                            };
                            let s2 = s2_opt.clone().unwrap_or_default();
                            let content_diverged = prior_b3_baseline
                                .as_deref()
                                .map(|prev| prev != b3.as_str())
                                .unwrap_or(false);
                            let conn = db.lock_conn()?;
                            let update_res = if content_diverged {
                                conn.execute(
                                    "UPDATE media_files SET blake3_hash = ?1, sha256_hash = ?2, analysis_level = MAX(analysis_level, 3), content_revision = COALESCE(content_revision, 1) + 1, analysis_unverified = 0 WHERE file_key = ?3",
                                    params![&b3, &s2_opt, file_key],
                                )
                            } else {
                                conn.execute(
                                    "UPDATE media_files SET blake3_hash = ?1, sha256_hash = ?2, analysis_level = MAX(analysis_level, 3), analysis_unverified = 0 WHERE file_key = ?3",
                                    params![&b3, &s2_opt, file_key],
                                )
                            };
                            if let Err(e) = update_res {
                                eprintln!("[media-shack] failed updating hashes for {file_key}: {e}");
                            }
                            if unchanged_during_read {
                                single_pass_hashes = Some((b3, s2));
                            }
                        }
                    }
                }
                if analysis_goal >= 4 {
                    if let Err(e) = crate::intelligence::run_ocr_and_watermark_analysis(
                        db, &ff_bin, file_key,
                    ) {
                        eprintln!("[media-shack] run_ocr_and_watermark_analysis failed for {file_key}: {e}");
                    }
                    if let Err(e) =
                        crate::intelligence::index_semantic_embeddings(db, &ff_bin, file_key)
                    {
                        eprintln!("[media-shack] index_semantic_embeddings failed for {file_key}: {e}");
                    }
                }
                if analysis_goal >= 5 {
                    if let Err(e) = crate::integrity::verify_file_integrity_with_hashes(
                        db,
                        Some(&ff_bin),
                        ffprobe_path,
                        file_key,
                        false,
                        single_pass_hashes,
                        prior_b3_baseline,
                    ) {
                        eprintln!("[media-shack] verify_file_integrity_with_hashes failed for {file_key}: {e}");
                    }
                }
            }
        }
    }

    // Reconcile only a complete scan of this root. An offline volume is not
    // evidence of deletion; retain the location and its history in that case.
    let mut marked_offline = 0usize;
    let mut retired_file_keys = Vec::new();
    let mut retired_location_ids = Vec::new();
    if !cancel_flag.load(Ordering::Relaxed) && skipped_files == 0 {
        let root_can_reconcile = if let Some(meta) = &meta {
            std::fs::symlink_metadata(&root_path).is_ok_and(|end| {
                (meta.is_dir() && end.is_dir()) || (meta.is_file() && end.is_file())
            }) && scan_volume.as_ref().is_some_and(|start| {
                disk_space_for_path(&root_path).is_ok_and(|end| start.volume_id == end.volume_id)
            }) && crate::platform::extract_external_mount_root(&root.path)
                .is_none_or(|(mount_root, _)| crate::platform::is_mount_root_online(&mount_root))
        } else {
            root.volume_id.as_deref().is_some_and(|volume| missing_on_volume(&root_path, volume))
        };
        if !root_can_reconcile {
            skipped_files += 1;
        }
    }
    if !cancel_flag.load(Ordering::Relaxed) && skipped_files == 0 {
        let existing_locs: Vec<(String, String, String, String, String)> = {
            let conn = db.lock_conn()?;
            let mut stmt = conn.prepare(
                "SELECT fl.location_id, fl.file_key, fl.path, mf.asset_id, mf.volume_id
                 FROM file_locations fl JOIN media_files mf ON fl.file_key = mf.file_key
                 WHERE fl.root_id = ?1 AND fl.is_current = 1",
            ).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![root_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            drop(stmt);
            drop(conn);
            rows
        };

        let mut seen_by_lower: std::collections::HashMap<String, Vec<&str>> =
            std::collections::HashMap::with_capacity(seen_current_paths.len());
        for seen_p in &seen_current_paths {
            seen_by_lower
                .entry(seen_p.to_lowercase())
                .or_default()
                .push(seen_p.as_str());
        }

        let mut to_retire: Vec<(String, String, String)> = Vec::new();
        for (loc_id, fkey, old_path, asset_id, volume_id) in existing_locs {
            if cancel_flag.load(Ordering::Relaxed) {
                break;
            }
            if seen_current_paths.contains(&old_path) {
                continue;
            }
            let path = to_long_fs_path(Path::new(&old_path));
            let Ok(relative) = Path::new(&old_path).strip_prefix(&root.path) else {
                continue;
            };
            if meta.is_some() && !root.recursive && relative.components().count() > 1 {
                continue;
            }
            if meta.is_some() && Path::new(&old_path).ancestors()
                .take_while(|ancestor| *ancestor != Path::new(&root.path))
                .any(|ancestor| {
                    (!root.include_hidden && is_hidden_entry(ancestor))
                        || matches_exclusions(ancestor, &root.exclusions)
                        || crate::scanner::is_app_staging_or_partial(ancestor)
                })
            {
                continue;
            }
            let stale_case_alias = seen_by_lower
                .get(&old_path.to_lowercase())
                .is_some_and(|candidates| {
                    candidates.iter().any(|seen_p| {
                        crate::platform::paths_refer_to_same_file(
                            Path::new(&old_path),
                            Path::new(seen_p),
                        )
                    })
                });
            if !stale_case_alias && !missing_on_volume(&path, &volume_id) {
                continue;
            }
            to_retire.push((loc_id, fkey, asset_id));
        }

        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut affected_assets = HashSet::new();
        let mut affected_files = HashSet::new();
        for (loc_id, fkey, asset_id) in to_retire {
            tx.execute(
                "UPDATE file_locations SET is_current = 0, is_online = 0 WHERE location_id = ?1",
                params![loc_id],
            ).map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE media_files SET is_online = EXISTS(
                    SELECT 1 FROM file_locations WHERE file_key = ?1 AND is_current = 1 AND is_online = 1
                 ) WHERE file_key = ?1",
                params![fkey],
            ).map_err(|e| e.to_string())?;
            affected_assets.insert(asset_id);
            affected_files.insert(fkey);
            retired_location_ids.push(loc_id);
            marked_offline += 1;
        }
        for id in affected_assets {
            refresh_fts_row_tx(&tx, &id)?;
        }
        for key in affected_files {
            let has_location: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM file_locations WHERE file_key = ?1 AND is_current = 1)",
                params![key],
                |r| r.get(0),
            ).map_err(|e| e.to_string())?;
            if !has_location {
                retired_file_keys.push(key);
            }
        }
        retired_file_keys.sort_unstable();
        crate::duplicates::reanchor_retired_exact_members(&tx, &retired_file_keys, now)?;
        if cancel_flag.load(Ordering::Relaxed) {
            marked_offline = 0; // Transaction rolls back on drop.
            retired_file_keys.clear();
            retired_location_ids.clear();
        } else {
            tx.execute(
                "UPDATE library_roots SET last_scan_at = ?1 WHERE id = ?2",
                params![Utc::now().timestamp(), root_id],
            ).map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
        }
    }

    Ok(ScanLibraryReport {
        root_id: root_id.to_string(),
        discovered_files: discovered_paths.len(),
        added_files,
        unchanged_files,
        moved_or_renamed_files,
        metadata_only_updated,
        content_changed_files,
        marked_offline,
        retired_file_keys,
        retired_location_ids,
        skipped_files,
        probed_files,
        canceled: cancel_flag.load(Ordering::Relaxed),
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn touch_unchanged_root_entries(
    db: &Database,
    root_id: &str,
    observations: &[(String, String, String, u64)],
    now: i64,
) -> Result<(), String> {
    for batch in observations.chunks(1_000) {
        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut location = tx.prepare(
                "UPDATE file_locations SET is_online = 1, last_seen_at = ?1
                 WHERE location_id = ?2 AND root_id = ?3 AND path = ?4 AND file_key = ?5 AND is_current = 1",
            ).map_err(|e| e.to_string())?;
            let mut media = tx.prepare(
                "UPDATE media_files SET is_online = 1, link_count = ?1, last_seen_at = ?2 WHERE file_key = ?3",
            ).map_err(|e| e.to_string())?;
            for (location_id, path, file_key, link_count) in batch {
                let changed = location
                    .execute(params![now, location_id, root_id, path, file_key])
                    .map_err(|e| e.to_string())?;
                if changed == 1 {
                    media
                        .execute(params![*link_count as i64, now, file_key])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn wait_while_paused(pause_flag: Option<&Arc<AtomicBool>>, cancel_flag: &Arc<AtomicBool>) {
    if let Some(pf) = pause_flag {
        while pf.load(Ordering::Relaxed) && !cancel_flag.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_catalog_dir(
    dir: &Path,
    recursive: bool,
    include_hidden: bool,
    exclusions: &[String],
    cancel_flag: &Arc<AtomicBool>,
    pause_flag: Option<&Arc<AtomicBool>>,
    visited_dirs: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
    skipped: &mut usize,
) {
    if cancel_flag.load(Ordering::Relaxed) {
        return;
    }
    wait_while_paused(pause_flag, cancel_flag);
    let Ok(canon) = dir.canonicalize() else {
        *skipped += 1;
        return;
    };
    if !visited_dirs.insert(canon) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        *skipped += 1;
        return;
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        match entry {
            Ok(e) => paths.push(e.path()),
            Err(_) => *skipped += 1,
        }
    }
    paths.sort();

    for p in paths {
        if cancel_flag.load(Ordering::Relaxed) {
            return;
        }
        if !include_hidden && is_hidden_entry(&p) {
            continue;
        }
        if matches_exclusions(&p, exclusions) {
            continue;
        }
        if crate::scanner::is_app_staging_or_partial(&p) {
            continue;
        }
        let long_p = to_long_fs_path(&p);
        let Ok(meta) = std::fs::symlink_metadata(&long_p) else {
            *skipped += 1;
            continue;
        };
        if meta.file_type().is_symlink() {
            *skipped += 1;
            continue;
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                *skipped += 1;
                continue;
            }
        }
        if meta.is_dir() {
            if recursive {
                walk_catalog_dir(
                    &long_p,
                    recursive,
                    include_hidden,
                    exclusions,
                    cancel_flag,
                    pause_flag,
                    visited_dirs,
                    out,
                    skipped,
                );
            }
        } else if meta.is_file()
            && is_supported_catalog_media(&long_p)
            && is_blocked_input_path(&long_p).is_none()
        {
            out.push(long_p);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn upsert_scanned_file(
    db: &Database,
    root_id: Option<&str>,
    norm_path: &str,
    filename: &str,
    parent_dir: &str,
    ext: &str,
    media_type: &str,
    fp: &crate::models::SourceFingerprint,
    now: i64,
    added: &mut usize,
    unchanged: &mut usize,
    moved_or_renamed: &mut usize,
    metadata_only: &mut usize,
    content_changed: &mut usize,
) -> Result<(String, bool), String> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let result = upsert_scanned_file_tx(
        &tx,
        root_id,
        norm_path,
        filename,
        parent_dir,
        ext,
        media_type,
        fp,
        now,
        added,
        unchanged,
        moved_or_renamed,
        metadata_only,
        content_changed,
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn upsert_scanned_file_batch(
    db: &Database,
    root_id: Option<&str>,
    files: &[PendingScannedFile],
    now: i64,
    added: &mut usize,
    unchanged: &mut usize,
    moved_or_renamed: &mut usize,
    metadata_only: &mut usize,
    content_changed: &mut usize,
    analysis_goal: i32,
    newly_needing_probe: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let (mut batch_added, mut batch_unchanged, mut batch_moved, mut batch_metadata, mut batch_changed) =
        (0, 0, 0, 0, 0);
    let mut batch_probes = Vec::new();
    for file in files {
        let (file_key, needs_probe) = upsert_scanned_file_tx(
            &tx,
            root_id,
            &file.norm_path,
            &file.filename,
            &file.parent_dir,
            &file.extension,
            &file.media_type,
            &file.fingerprint,
            now,
            &mut batch_added,
            &mut batch_unchanged,
            &mut batch_moved,
            &mut batch_metadata,
            &mut batch_changed,
        )?;
        if needs_probe && analysis_goal >= 1 {
            batch_probes.push((file_key, file.path.clone()));
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    *added += batch_added;
    *unchanged += batch_unchanged;
    *moved_or_renamed += batch_moved;
    *metadata_only += batch_metadata;
    *content_changed += batch_changed;
    newly_needing_probe.extend(batch_probes);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn upsert_scanned_file_tx(
    tx: &rusqlite::Transaction<'_>,
    root_id: Option<&str>,
    norm_path: &str,
    filename: &str,
    parent_dir: &str,
    ext: &str,
    media_type: &str,
    fp: &crate::models::SourceFingerprint,
    now: i64,
    added: &mut usize,
    unchanged: &mut usize,
    moved_or_renamed: &mut usize,
    metadata_only: &mut usize,
    content_changed: &mut usize,
) -> Result<(String, bool), String> {

    // 1. Check if this exact path is already known
    type ExistingPathRow = (String, String, String, String, i64, i64, String, i32, Option<String>);
    let existing_by_path: Option<ExistingPathRow> = tx
        .query_row(
            "SELECT fl.location_id, mf.file_key, mf.asset_id, mf.os_file_id, mf.size_bytes, mf.mtime_ns, mf.head_hash, mf.analysis_level, mf.blake3_hash
             FROM file_locations fl
             JOIN media_files mf ON mf.file_key = fl.file_key
             WHERE fl.path = ?1 AND fl.is_current = 1",
            params![norm_path],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;

    if let Some((loc_id, fkey, asset_id, old_fid, old_size, old_mtime, old_head, level, old_blake3)) =
        existing_by_path
    {
        if old_fid == fp.file_id && old_size as u64 == fp.size_bytes && old_mtime == fp.mtime_ns {
            // Completely unchanged
            tx.execute(
                "UPDATE file_locations SET is_online = 1, root_id = COALESCE(?1, root_id), last_seen_at = ?2 WHERE location_id = ?3",
                params![root_id, now, loc_id],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE media_files SET is_online = 1, link_count = ?1, last_seen_at = ?2 WHERE file_key = ?3",
                params![fp.link_count as i64, now, fkey],
            )
            .map_err(|e| e.to_string())?;
            *unchanged += 1;
            return Ok((fkey, level < 1));
        }

        if old_fid == fp.file_id && old_size as u64 == fp.size_bytes && old_head == fp.head_hash {
            // Same size/head-tail with changed mtime could be a metadata-only touch or an
            // interior edit. Verify a cached full digest before invalidating analysis.
            let full_hash_matches = old_blake3.as_ref().is_some_and(|expected| {
                crate::platform::capture_file_identity_with_blake3(Path::new(norm_path))
                    .ok()
                    .and_then(|actual| actual.full_blake3)
                    .is_some_and(|actual| actual == *expected)
            });
            if full_hash_matches {
                tx.execute(
                    "UPDATE media_files SET mtime_ns = ?1, link_count = ?2, analysis_unverified = 0,
                            is_online = 1, last_seen_at = ?3, updated_at = ?3 WHERE file_key = ?4",
                    params![fp.mtime_ns, fp.link_count as i64, now, fkey],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "UPDATE file_locations SET is_online = 1, last_seen_at = ?1 WHERE location_id = ?2",
                    params![now, loc_id],
                )
                .map_err(|e| e.to_string())?;
                *metadata_only += 1;
                return Ok((fkey, level < 1));
            }

            // Without a matching full hash, invalidate byte-derived caches and advance the
            // revision. Preserve user curation: tags, grouped/excluded faces, reviewed OCR,
            // and already-reviewed similarity decisions.
            tx.execute("DELETE FROM fingerprints WHERE file_key = ?1", params![fkey])
                .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM analysis_results WHERE file_key = ?1", params![fkey])
                .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM media_embeddings WHERE file_key = ?1", params![fkey])
                .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM ocr_detections WHERE file_key = ?1 AND review_status = 'pending'",
                params![fkey],
            )
                .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM similarity_edges WHERE (file_key_a = ?1 OR file_key_b = ?1) AND review_status = 'pending'",
                params![fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM face_observations WHERE file_key = ?1 AND group_id IS NULL AND is_excluded = 0",
                params![fkey],
            )
                .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE media_files SET mtime_ns = ?1, link_count = ?2, blake3_hash = NULL,
                        sha256_hash = NULL, analysis_level = 0,
                        content_revision = COALESCE(content_revision, 1) + 1,
                        integrity_status = 'unverified', analysis_unverified = 1, is_online = 1,
                        last_seen_at = ?3, updated_at = ?3 WHERE file_key = ?4",
                params![fp.mtime_ns, fp.link_count as i64, now, fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE file_locations SET is_online = 1, last_seen_at = ?1 WHERE location_id = ?2",
                params![now, loc_id],
            )
            .map_err(|e| e.to_string())?;
            *metadata_only += 1;
            return Ok((fkey, true));
        }

        if old_fid == fp.file_id {
            // Confirmed in-place content change: advance content_revision and invalidate byte-derived artifacts
            // while preserving user tags, manual face groups, and metadata sync history.
            tx.execute(
                "DELETE FROM fingerprints WHERE file_key = ?1",
                params![fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM analysis_results WHERE file_key = ?1",
                params![fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM media_embeddings WHERE file_key = ?1",
                params![fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM ocr_detections WHERE file_key = ?1",
                params![fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM similarity_edges WHERE file_key_a = ?1 OR file_key_b = ?1",
                params![fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM face_observations WHERE file_key = ?1",
                params![fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE media_files SET size_bytes = ?1, mtime_ns = ?2, head_hash = ?3,
                        blake3_hash = NULL, sha256_hash = NULL, analysis_level = 0,
                        content_revision = COALESCE(content_revision, 1) + 1,
                        analysis_unverified = 0,
                        integrity_status = 'unverified', is_online = 1, last_seen_at = ?4, updated_at = ?4
                 WHERE file_key = ?5",
                params![fp.size_bytes as i64, fp.mtime_ns, fp.head_hash, now, fkey],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE file_locations SET is_online = 1, last_seen_at = ?1 WHERE location_id = ?2",
                params![now, loc_id],
            )
            .map_err(|e| e.to_string())?;
            *content_changed += 1;
            return Ok((fkey, true));
        }

        if old_size as u64 == fp.size_bytes && old_mtime == fp.mtime_ns && old_head == fp.head_hash {
            tx.execute(
                "UPDATE file_locations SET is_online = 1, root_id = COALESCE(?1, root_id), last_seen_at = ?2 WHERE location_id = ?3",
                params![root_id, now, loc_id],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE media_files SET volume_id = ?1, os_file_id = ?2, link_count = ?3, is_online = 1, last_seen_at = ?4, updated_at = ?4 WHERE file_key = ?5",
                params![fp.volume_id, fp.file_id, fp.link_count as i64, now, fkey],
            )
            .map_err(|e| e.to_string())?;
            *unchanged += 1;
            return Ok((fkey, level < 1));
        }

        // Different os_file_id at same path: replaced by an entirely different file!
        // Mark old location non-current and fall through to identity lookup / insert.
        let _ = asset_id;
        tx.execute(
            "UPDATE file_locations SET is_current = 0, is_online = 0 WHERE location_id = ?1",
            params![loc_id],
        )
        .map_err(|e| e.to_string())?;
    }

    // 2. Match by OS file identity (volume_id + os_file_id) -> detects renames, same-volume moves, and hard links!
    let existing_by_id: Option<(String, String, i64, String, i32)> = tx
        .query_row(
            "SELECT file_key, asset_id, size_bytes, head_hash, analysis_level
             FROM media_files WHERE volume_id = ?1 AND os_file_id = ?2",
            params![fp.volume_id, fp.file_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    if let Some((fkey, asset_id, old_size, old_head, level)) = existing_by_id {
        if old_size as u64 == fp.size_bytes && old_head == fp.head_hash {
            // Check existing current locations for this file_key
            let mut stmt = tx
                .prepare("SELECT location_id, path FROM file_locations WHERE file_key = ?1 AND is_current = 1")
                .map_err(|e| e.to_string())?;
            let old_locs: Vec<(String, String)> = stmt
                .query_map(params![fkey], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            drop(stmt);

            // Do not retire another pathname on the strength of discovery
            // alone. The authoritative sweep of its own root will confirm
            // absence; it might still exist on an inaccessible mount.
            let is_hard_link_extra = old_locs.iter().any(|(_, old_path)| {
                old_path != norm_path
                    && !missing_on_volume(&to_long_fs_path(Path::new(old_path)), &fp.volume_id)
            });

            let new_loc_id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO file_locations (
                    location_id, file_key, root_id, path, filename, parent_dir, extension,
                    is_current, is_online, first_seen_at, last_seen_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 1, ?8, ?8)",
                params![new_loc_id, fkey, root_id, norm_path, filename, parent_dir, ext, now],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE media_files SET is_online = 1, link_count = ?1, mtime_ns = ?2, last_seen_at = ?3, updated_at = ?3 WHERE file_key = ?4",
                params![fp.link_count as i64, fp.mtime_ns, now, fkey],
            )
            .map_err(|e| e.to_string())?;
            refresh_fts_row_tx(tx, &asset_id)?;
            if is_hard_link_extra {
                *unchanged += 1;
            } else {
                *moved_or_renamed += 1;
            }
            return Ok((fkey, level < 1));
        }
    }

    // Matching bytes alone do not identify a move. A new copy can have the
    // same content as an indexed file on a disconnected share.

    // 3. New logical media asset + physical media file + current location
    let asset_id = Uuid::new_v4().to_string();
    let file_key = Uuid::new_v4().to_string();
    let loc_id = Uuid::new_v4().to_string();
    let stem = Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| filename.to_string());

    tx.execute(
        "INSERT INTO media_assets (asset_id, title, media_type, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?4)",
        params![asset_id, stem, media_type, now],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO media_files (
            file_key, asset_id, volume_id, os_file_id, size_bytes, mtime_ns, head_hash,
            link_count, analysis_level, integrity_status, is_online, last_seen_at, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 'unverified', 1, ?9, ?9, ?9)",
        params![
            file_key,
            asset_id,
            fp.volume_id,
            fp.file_id,
            fp.size_bytes as i64,
            fp.mtime_ns,
            fp.head_hash,
            fp.link_count as i64,
            now
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO file_locations (
            location_id, file_key, root_id, path, filename, parent_dir, extension,
            is_current, is_online, first_seen_at, last_seen_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 1, ?8, ?8)",
        params![loc_id, file_key, root_id, norm_path, filename, parent_dir, ext, now],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at)
         VALUES (?1, ?2, 'head_tail', 'fnv64_v1', ?3, ?4)",
        params![Uuid::new_v4().to_string(), file_key, fp.head_hash, now],
    )
    .map_err(|e| e.to_string())?;

    refresh_fts_row_tx(tx, &asset_id)?;
    *added += 1;
    Ok((file_key, true))
}

/// Enrich a cataloged file with Level 1 FFprobe technical metadata and update FTS.
pub fn enrich_file_with_ffprobe(
    db: &Database,
    ffprobe_path: &Path,
    file_key: &str,
    path: &Path,
) -> Result<(), String> {
    let media_type = classify_media_type(path);
    if media_type == "other" {
        return Ok(());
    }
    let probe = probe_file(ffprobe_path, path)?;
    let probe_json = serde_json::to_string(&probe).map_err(|e| e.to_string())?;

    let vstream = probe
        .streams
        .iter()
        .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0);
    let astream = probe.streams.iter().find(|s| s.codec_type == "audio");

    let width = vstream.and_then(|v| v.width);
    let height = vstream.and_then(|v| v.height);
    let video_codec = vstream.map(|v| v.codec_name.clone());
    let audio_codec = astream.map(|a| a.codec_name.clone());
    let pix_fmt = vstream.and_then(|v| v.pix_fmt.clone());
    let bitrate = probe
        .format
        .bit_rate
        .or_else(|| vstream.and_then(|v| v.bit_rate));
    let duration_secs = probe.format.duration_secs;
    let fps = vstream
        .and_then(|v| v.avg_frame_rate.as_deref().or(v.r_frame_rate.as_deref()))
        .and_then(crate::planner::parse_rational);
    let color_info_json = vstream.map(|v| {
        serde_json::json!({
            "color_range": v.color_range,
            "color_space": v.color_space,
            "color_transfer": v.color_transfer,
            "color_primaries": v.color_primaries,
            "bit_depth": v.bit_depth,
            "rotation": v.rotation,
            "side_data_types": v.side_data_types,
        })
        .to_string()
    });
    let vr_projection = detect_vr_projection(&probe, path);
    let creator_hint = probe
        .format
        .tags
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("artist") || k.eq_ignore_ascii_case("author"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|s| !s.is_empty());
    let recorded_at = probe
        .format
        .tags
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("creation_time") || k.eq_ignore_ascii_case("date"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let now = Utc::now().timestamp();
    let asset_id: String = tx
        .query_row(
            "SELECT asset_id FROM media_files WHERE file_key = ?1",
            params![file_key],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;

    tx.execute(
        "UPDATE media_files SET
            analysis_level = MAX(analysis_level, 1),
            duration_secs = ?1,
            width = ?2,
            height = ?3,
            video_codec = ?4,
            audio_codec = ?5,
            bitrate = ?6,
            fps = ?7,
            pix_fmt = ?8,
            color_info_json = ?9,
            vr_projection = ?10,
            probe_json = ?11,
            updated_at = ?12
         WHERE file_key = ?13",
        params![
            duration_secs,
            width.map(|w| w as i64),
            height.map(|h| h as i64),
            video_codec,
            audio_codec,
            bitrate.map(|b| b as i64),
            fps,
            pix_fmt,
            color_info_json,
            vr_projection,
            probe_json,
            now,
            file_key
        ],
    )
    .map_err(|e| e.to_string())?;

    if creator_hint.is_some() || recorded_at.is_some() {
        tx.execute(
            "UPDATE media_assets SET
                creator = COALESCE(creator, ?1),
                recorded_at = COALESCE(recorded_at, ?2),
                updated_at = ?3
             WHERE asset_id = ?4",
            params![creator_hint, recorded_at, now, asset_id],
        )
        .map_err(|e| e.to_string())?;
    }

    refresh_fts_row_tx(&tx, &asset_id)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn detect_vr_projection(probe: &ProbeResult, path: &Path) -> Option<String> {
    let fname = path.to_string_lossy().to_ascii_lowercase();
    for s in &probe.streams {
        for sd in &s.side_data_types {
            let l = sd.to_ascii_lowercase();
            if l.contains("spherical") || l.contains("stereo 3d") || l.contains("stereo3d") {
                if fname.contains("360") {
                    return Some("VR360".to_string());
                }
                return Some("VR180".to_string());
            }
        }
        if let Some(proj) = s
            .tags
            .get("projection")
            .or_else(|| s.tags.get("stereo_mode"))
        {
            let p = proj.to_ascii_lowercase();
            if p.contains("equirect") || p.contains("360") {
                return Some("VR360".to_string());
            }
            if p.contains("180") || p.contains("sbs") || p.contains("tb") {
                return Some("VR180".to_string());
            }
        }
    }
    if fname.contains("vr180") || fname.contains("_180_") || fname.contains("_sbs") {
        return Some("VR180".to_string());
    }
    if fname.contains("vr360") || fname.contains("_360_") || fname.contains("equirect") {
        return Some("VR360".to_string());
    }
    None
}

pub fn refresh_fts_row_tx(tx: &rusqlite::Transaction<'_>, asset_id: &str) -> Result<(), String> {
    tx.execute(
        "INSERT INTO media_fts_lookup (asset_id) VALUES (?1) ON CONFLICT(asset_id) DO NOTHING",
        params![asset_id],
    )
    .map_err(|e| e.to_string())?;
    let fts_rowid: i64 = tx
        .query_row(
            "SELECT fts_rowid FROM media_fts_lookup WHERE asset_id = ?1",
            params![asset_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM media_fts WHERE rowid = ?1",
        params![fts_rowid],
    )
    .map_err(|e| e.to_string())?;
    let row: Option<(String, String, String, String, String)> = tx
        .query_row(
            "SELECT
                COALESCE(fl.filename, ''),
                COALESCE(fl.path, ''),
                COALESCE(ma.title, ''),
                COALESCE(ma.creator, ''),
                COALESCE(mf.video_codec, '')
             FROM media_assets ma
             LEFT JOIN media_files mf ON mf.asset_id = ma.asset_id
             LEFT JOIN file_locations fl ON fl.file_key = mf.file_key AND fl.is_current = 1
             WHERE ma.asset_id = ?1
             ORDER BY
                (COALESCE(fl.is_current, 0) = 1 AND COALESCE(fl.is_online, 0) = 1) DESC,
                (COALESCE(fl.is_current, 0) = 1) DESC,
                COALESCE(mf.is_online, 0) DESC,
                COALESCE(fl.last_seen_at, 0) DESC,
                COALESCE(mf.updated_at, 0) DESC,
                COALESCE(mf.file_key, '') DESC
             LIMIT 1",
            params![asset_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let Some((filename, path, title, creator, codec)) = row else {
        return Ok(());
    };

    let mut stmt = tx
        .prepare(
            "SELECT t.name FROM media_tags mt
             JOIN tags t ON t.id = mt.tag_id
             WHERE mt.asset_id = ?1 AND mt.status = 'active'",
        )
        .map_err(|e| e.to_string())?;
    let tags_vec: Vec<String> = stmt
        .query_map(params![asset_id], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    drop(stmt);
    let tags_text = tags_vec.join(" ");

    let mut ocr_stmt = tx
        .prepare(
            "SELECT DISTINCT o.normalized_text FROM ocr_detections o
             JOIN media_files mf ON mf.file_key = o.file_key
             WHERE mf.asset_id = ?1 AND o.review_status != 'rejected'",
        )
        .map_err(|e| e.to_string())?;
    let ocr_vec: Vec<String> = ocr_stmt
        .query_map(params![asset_id], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    drop(ocr_stmt);
    let ocr_text = ocr_vec.join(" ");

    tx.execute(
        "INSERT INTO media_fts (rowid, asset_id, filename, path, title, creator, tags_text, ocr_text, codec)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![fts_rowid, asset_id, filename, path, title, creator, tags_text, ocr_text, codec],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn refresh_fts_for_asset(db: &Database, asset_id: &str) -> Result<(), String> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    refresh_fts_row_tx(&tx, asset_id)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn ensure_path_in_catalog(
    db: &Database,
    path: &Path,
    ffprobe_path: Option<&Path>,
) -> Result<(String, String), String> {
    let norm_path = normalize_display_path(path);
    {
        let conn = db.lock_conn()?;
        if let Some((fk, aid)) = conn
            .query_row(
                "SELECT fl.file_key, mf.asset_id FROM file_locations fl
                 JOIN media_files mf ON mf.file_key = fl.file_key
                 WHERE fl.path = ?1 AND fl.is_current = 1
                 LIMIT 1",
                params![norm_path],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?
        {
            return Ok((fk, aid));
        }
    }

    let fp = capture_file_identity(path)?;
    let now = Utc::now().timestamp();
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "media".to_string());
    let parent_dir = path
        .parent()
        .map(normalize_display_path)
        .unwrap_or_default();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let media_type = classify_media_type(path).to_string();
    let (mut a, mut u, mut m, mut mo, mut c) = (0, 0, 0, 0, 0);
    let (file_key, needs_probe) = upsert_scanned_file(
        db,
        None,
        &norm_path,
        &filename,
        &parent_dir,
        &ext,
        &media_type,
        &fp,
        now,
        &mut a,
        &mut u,
        &mut m,
        &mut mo,
        &mut c,
    )?;
    if needs_probe {
        if let Some(fp_bin) = ffprobe_path {
            if let Err(e) = enrich_file_with_ffprobe(db, fp_bin, &file_key, path) {
                eprintln!("[media-shack] enrich_file_with_ffprobe failed for {file_key}: {e}");
            }
        }
    }
    let conn = db.lock_conn()?;
    let asset_id: String = conn
        .query_row(
            "SELECT asset_id FROM media_files WHERE file_key = ?1",
            params![file_key],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok((file_key, asset_id))
}

/// Register a newly produced derivative file (transcoded, remuxed, or recovered) into the catalog
/// and link it to its original asset with `media_relationships`.
pub fn register_derived_file(
    db: &Database,
    source_file_key_or_path: &str,
    derived_path: &Path,
    relationship_type: &str,
    details: serde_json::Value,
    inherit_tags: bool,
    ffprobe_path: Option<&Path>,
) -> Result<String, String> {
    let fp = capture_file_identity(derived_path)?;
    let now = Utc::now().timestamp();
    let norm = normalize_display_path(derived_path);
    let filename = derived_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "output".to_string());
    let parent_dir = derived_path
        .parent()
        .map(normalize_display_path)
        .unwrap_or_default();
    let ext = derived_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let media_type = classify_media_type(derived_path).to_string();

    let (source_asset_id, source_file_key) = {
        let conn = db.lock_conn()?;
        let found: Option<(String, String)> = conn
            .query_row(
                "SELECT mf.asset_id, mf.file_key FROM media_files mf
                 LEFT JOIN file_locations fl ON fl.file_key = mf.file_key AND fl.is_current = 1
                 WHERE mf.file_key = ?1 OR fl.path = ?1
                 LIMIT 1",
                params![source_file_key_or_path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match found {
            Some((a, f)) => (Some(a), Some(f)),
            None => (None, None),
        }
    };

    let mut a = 0;
    let mut u = 0;
    let mut m = 0;
    let mut md = 0;
    let mut cc = 0;
    let (derived_fkey, _) = upsert_scanned_file(
        db,
        None,
        &norm,
        &filename,
        &parent_dir,
        &ext,
        &media_type,
        &fp,
        now,
        &mut a,
        &mut u,
        &mut m,
        &mut md,
        &mut cc,
    )?;

    if let Some(fp_bin) = ffprobe_path {
        if let Err(e) = enrich_file_with_ffprobe(db, fp_bin, &derived_fkey, derived_path) {
            eprintln!("[media-shack] enrich_file_with_ffprobe failed for {derived_fkey}: {e}");
        }
    }

    let derived_asset_id: String = {
        let conn = db.lock_conn()?;
        conn.query_row(
            "SELECT asset_id FROM media_files WHERE file_key = ?1",
            params![derived_fkey],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?
    };

    if let Some(src_asset) = source_asset_id {
        let conn = db.lock_conn()?;
        conn.execute(
            "INSERT INTO media_relationships (
                id, source_asset_id, target_asset_id, source_file_key, target_file_key,
                relationship_type, details_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                Uuid::new_v4().to_string(),
                src_asset,
                derived_asset_id,
                source_file_key,
                derived_fkey,
                relationship_type,
                details.to_string(),
                now
            ],
        )
        .map_err(|e| e.to_string())?;

        if inherit_tags {
            conn.execute(
                "INSERT OR IGNORE INTO media_tags (asset_id, tag_id, source, confidence, status, created_at, updated_at)
                 SELECT ?1, tag_id, source, confidence, status, ?2, ?2
                 FROM media_tags WHERE asset_id = ?3 AND status = 'active'",
                params![derived_asset_id, now, src_asset],
            )
            .map_err(|e| e.to_string())?;
        }
        drop(conn);
        if let Err(e) = refresh_fts_for_asset(db, &derived_asset_id) {
            eprintln!("[media-shack] refresh_fts_for_asset failed for {derived_asset_id}: {e}");
        }
    }

    Ok(derived_fkey)
}

const CURRENT_DUPLICATE_EDGES: &str = "FROM similarity_edges se
    WHERE (se.file_key_a = mf.file_key OR se.file_key_b = mf.file_key)
      AND se.review_status != 'dismissed' AND EXISTS (
        SELECT 1 FROM file_locations peer WHERE peer.is_current = 1 AND
            ((se.file_key_a = mf.file_key AND peer.file_key = se.file_key_b) OR
             (se.file_key_b = mf.file_key AND peer.file_key = se.file_key_a))
    )";

pub fn query_catalog(db: &Database, filter: &CatalogFilter) -> Result<CatalogPage, String> {
    query_catalog_rows(db, filter, false)
}

fn query_catalog_rows(
    db: &Database,
    filter: &CatalogFilter,
    one_location_per_key: bool,
) -> Result<CatalogPage, String> {
    let conn = db.lock_conn()?;
    let mut clauses: Vec<String> = vec!["fl.is_current = 1".to_string()];
    let mut sql_params: Vec<rusqlite::types::Value> = Vec::new();

    // File-key lookups represent physical files, not a page of paths.
    // Collapse hard links *before* applying the page size, keeping the
    // existing first-by-name representative. Library browsing still shows
    // every current path, including when filtered by file key.
    if one_location_per_key {
        clauses.push(
            "fl.location_id = (SELECT choice.location_id FROM file_locations choice
                WHERE choice.file_key = mf.file_key AND choice.is_current = 1
                ORDER BY choice.filename, choice.path, choice.location_id LIMIT 1)".to_string(),
        );
    }
    if let Some(ref fkeys) = filter.file_keys {
        if fkeys.is_empty() {
            return Ok(CatalogPage {
                items: Vec::new(),
                total_count: 0,
                total_bytes: 0,
                online_count: 0,
                offline_count: 0,
            });
        }
        let placeholders = vec!["?"; fkeys.len()].join(",");
        clauses.push(format!("mf.file_key IN ({placeholders})"));
        for k in fkeys {
            sql_params.push(k.clone().into());
        }
    }

    if let Some(ref st) = filter.search_text {
        let trimmed = st.trim();
        if !trimmed.is_empty() {
            let like = format!("%{}%", trimmed.to_ascii_lowercase());
            let fts_tokens: Vec<String> = trimmed
                .split(|c: char| {
                    !c.is_alphanumeric() && c != '_' && !('\u{4e00}'..='\u{9fff}').contains(&c)
                })
                .filter(|w| !w.is_empty())
                .map(|w| format!("\"{w}\"*"))
                .collect();
            if fts_tokens.is_empty() {
                clauses.push(
                    "(LOWER(fl.filename) LIKE ? OR LOWER(fl.path) LIKE ? OR LOWER(COALESCE(ma.title,'')) LIKE ? OR LOWER(COALESCE(ma.creator,'')) LIKE ?)".to_string(),
                );
                sql_params.push(like.clone().into());
                sql_params.push(like.clone().into());
                sql_params.push(like.clone().into());
                sql_params.push(like.into());
            } else {
                clauses.push(
                    "(LOWER(fl.filename) LIKE ? OR LOWER(fl.path) LIKE ? OR LOWER(COALESCE(ma.title,'')) LIKE ? OR LOWER(COALESCE(ma.creator,'')) LIKE ? OR ma.asset_id IN (SELECT asset_id FROM media_fts WHERE media_fts MATCH ?))".to_string(),
                );
                sql_params.push(like.clone().into());
                sql_params.push(like.clone().into());
                sql_params.push(like.clone().into());
                sql_params.push(like.into());
                sql_params.push(fts_tokens.join(" ").into());
            }
        }
    }

    if let Some(ref rid) = filter.root_id {
        if !rid.is_empty() {
            clauses.push("fl.root_id = ?".to_string());
            sql_params.push(rid.clone().into());
        }
    }
    if let Some(ref dir) = filter.directory_prefix {
        if !dir.trim().is_empty() {
            clauses.push("LOWER(fl.parent_dir) LIKE ?".to_string());
            sql_params.push(format!("{}%", dir.trim().to_ascii_lowercase()).into());
        }
    }
    if let Some(ref mt) = filter.media_type {
        if !mt.is_empty() && mt != "all" {
            clauses.push("ma.media_type = ?".to_string());
            sql_params.push(mt.clone().into());
        }
    }
    if let Some(ref codec) = filter.codec {
        if !codec.trim().is_empty() {
            clauses.push("LOWER(COALESCE(mf.video_codec,'')) = ?".to_string());
            sql_params.push(codec.trim().to_ascii_lowercase().into());
        }
    }
    if let Some(w) = filter.min_width {
        clauses.push("COALESCE(mf.width, 0) >= ?".to_string());
        sql_params.push((w as i64).into());
    }
    if let Some(w) = filter.max_width {
        clauses.push("COALESCE(mf.width, 0) <= ?".to_string());
        sql_params.push((w as i64).into());
    }
    if let Some(h) = filter.min_height {
        clauses.push("COALESCE(mf.height, 0) >= ?".to_string());
        sql_params.push((h as i64).into());
    }
    if let Some(b) = filter.min_bitrate {
        clauses.push("COALESCE(mf.bitrate, 0) >= ?".to_string());
        sql_params.push((b as i64).into());
    }
    if let Some(b) = filter.max_bitrate {
        clauses.push("COALESCE(mf.bitrate, 0) <= ?".to_string());
        sql_params.push((b as i64).into());
    }
    if let Some(d) = filter.min_duration {
        clauses.push("COALESCE(mf.duration_secs, 0) >= ?".to_string());
        sql_params.push(d.into());
    }
    if let Some(d) = filter.max_duration {
        clauses.push("COALESCE(mf.duration_secs, 0) <= ?".to_string());
        sql_params.push(d.into());
    }
    if let Some(sz) = filter.min_size_bytes {
        clauses.push("mf.size_bytes >= ?".to_string());
        sql_params.push((sz as i64).into());
    }
    if let Some(sz) = filter.max_size_bytes {
        clauses.push("mf.size_bytes <= ?".to_string());
        sql_params.push((sz as i64).into());
    }
    if let Some(ref df) = filter.date_from {
        if !df.is_empty() {
            clauses.push("COALESCE(ma.recorded_at, '') >= ?".to_string());
            sql_params.push(df.clone().into());
        }
    }
    if let Some(ref dt) = filter.date_to {
        if !dt.is_empty() {
            clauses.push("COALESCE(ma.recorded_at, '9999') <= ?".to_string());
            sql_params.push(dt.clone().into());
        }
    }
    if let Some(mf) = filter.mtime_from {
        clauses.push("mf.mtime_ns >= ?".to_string());
        sql_params.push(mf.into());
    }
    if let Some(mt) = filter.mtime_to {
        clauses.push("mf.mtime_ns <= ?".to_string());
        sql_params.push(mt.into());
    }
    if let Some(ref ist) = filter.integrity_status {
        if !ist.is_empty() && ist != "all" {
            clauses.push("mf.integrity_status = ?".to_string());
            sql_params.push(ist.clone().into());
        }
    }
    if let Some(ref cr) = filter.creator {
        if !cr.trim().is_empty() {
            clauses.push("LOWER(COALESCE(ma.creator,'')) LIKE ?".to_string());
            sql_params.push(format!("%{}%", cr.trim().to_ascii_lowercase()).into());
        }
    }
    if let Some(ref oq) = filter.ocr_query {
        if !oq.trim().is_empty() {
            clauses.push(
                "mf.file_key IN (SELECT file_key FROM ocr_detections WHERE LOWER(normalized_text) LIKE ? AND review_status != 'rejected')".to_string(),
            );
            sql_params.push(format!("%{}%", oq.trim().to_ascii_lowercase()).into());
        }
    }
    if filter.vr_only {
        clauses.push("mf.vr_projection IS NOT NULL".to_string());
    }
    if let Some(online) = filter.online_only {
        clauses.push("fl.is_online = ?".to_string());
        sql_params.push((if online { 1i64 } else { 0i64 }).into());
    }
    if filter.only_duplicates {
        clauses.push(format!("EXISTS (SELECT 1 {CURRENT_DUPLICATE_EDGES})"));
    }
    if filter.only_untagged {
        clauses.push(
            "NOT EXISTS (SELECT 1 FROM media_tags mt WHERE mt.asset_id = ma.asset_id AND mt.status = 'active')".to_string(),
        );
    }
    if filter.only_watermarked {
        clauses.push(
            "EXISTS (SELECT 1 FROM ocr_detections o WHERE o.file_key = mf.file_key AND o.classification = 'watermark' AND o.review_status != 'rejected')".to_string(),
        );
    }

    if !filter.include_tags.is_empty() {
        let is_or = filter.tag_match_mode.as_deref() == Some("or");
        if is_or {
            let placeholders = vec!["?"; filter.include_tags.len()].join(",");
            clauses.push(format!(
                "ma.asset_id IN (SELECT mt.asset_id FROM media_tags mt JOIN tags t ON t.id = mt.tag_id WHERE mt.status = 'active' AND LOWER(t.name) IN ({placeholders}))"
            ));
            for t in &filter.include_tags {
                sql_params.push(t.trim().to_ascii_lowercase().into());
            }
        } else {
            for t in &filter.include_tags {
                clauses.push(
                    "ma.asset_id IN (SELECT mt.asset_id FROM media_tags mt JOIN tags t ON t.id = mt.tag_id WHERE mt.status = 'active' AND LOWER(t.name) = ?)".to_string(),
                );
                sql_params.push(t.trim().to_ascii_lowercase().into());
            }
        }
    }

    for t in &filter.exclude_tags {
        clauses.push(
            "ma.asset_id NOT IN (SELECT mt.asset_id FROM media_tags mt JOIN tags t ON t.id = mt.tag_id WHERE mt.status = 'active' AND LOWER(t.name) = ?)".to_string(),
        );
        sql_params.push(t.trim().to_ascii_lowercase().into());
    }

    let where_sql = clauses.join(" AND ");
    let base_from = "FROM file_locations fl
        JOIN media_files mf ON mf.file_key = fl.file_key
        JOIN media_assets ma ON ma.asset_id = mf.asset_id";

    let count_sql = format!(
        "SELECT COUNT(*), COALESCE(SUM(mf.size_bytes), 0),
                COALESCE(SUM(CASE WHEN fl.is_online = 1 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN fl.is_online = 0 THEN 1 ELSE 0 END), 0)
         {base_from} WHERE {where_sql}"
    );
    let (total_count, total_bytes, online_count, offline_count): (usize, u64, usize, usize) = {
        let mut stmt = conn.prepare(&count_sql).map_err(|e| e.to_string())?;
        stmt.query_row(rusqlite::params_from_iter(sql_params.iter()), |r| {
            Ok((
                r.get::<_, i64>(0)? as usize,
                r.get::<_, i64>(1)?.max(0) as u64,
                r.get::<_, i64>(2)?.max(0) as usize,
                r.get::<_, i64>(3)?.max(0) as usize,
            ))
        })
        .map_err(|e| e.to_string())?
    };

    let sort_col = match filter.sort_by.as_deref() {
        Some("size") => "mf.size_bytes",
        Some("duration") => "COALESCE(mf.duration_secs, 0)",
        Some("resolution") => "(COALESCE(mf.width, 0) * COALESCE(mf.height, 0))",
        Some("codec") => "COALESCE(mf.video_codec, '')",
        Some("bitrate") => "COALESCE(mf.bitrate, 0)",
        Some("mtime") => "mf.mtime_ns",
        Some("updated") => "mf.updated_at",
        _ => "fl.filename",
    };
    let sort_dir = match filter.sort_dir.as_deref() {
        Some("desc") | Some("DESC") => "DESC",
        _ => "ASC",
    };

    let limit = filter.limit.unwrap_or(500).min(500_000) as i64;
    let offset = filter.offset.unwrap_or(0) as i64;

    let query_sql = format!(
        "SELECT
            ma.asset_id, mf.file_key, fl.location_id, fl.root_id, fl.path, fl.filename,
            fl.parent_dir, fl.extension, ma.title, ma.description, ma.creator, ma.recorded_at,
            ma.media_type, mf.volume_id, mf.os_file_id, mf.size_bytes, mf.mtime_ns, mf.head_hash,
            mf.blake3_hash, mf.sha256_hash, mf.link_count, mf.analysis_level, mf.duration_secs,
            mf.width, mf.height, mf.video_codec, mf.audio_codec, mf.bitrate, mf.fps, mf.pix_fmt,
            mf.vr_projection, mf.thumbnail_path, mf.integrity_status, fl.is_online, mf.updated_at,
            (SELECT COUNT(*) {CURRENT_DUPLICATE_EDGES}) AS dup_cnt
         {base_from}
         WHERE {where_sql}
         ORDER BY {sort_col} {sort_dir}, fl.filename ASC
         LIMIT ? OFFSET ?"
    );

    let mut q_params = sql_params;
    q_params.push(limit.into());
    q_params.push(offset.into());

    let mut stmt = conn.prepare(&query_sql).map_err(|e| e.to_string())?;
    let mut items: Vec<CatalogEntry> = stmt
        .query_map(rusqlite::params_from_iter(q_params.iter()), |r| {
            Ok(CatalogEntry {
                asset_id: r.get(0)?,
                file_key: r.get(1)?,
                location_id: r.get(2)?,
                root_id: r.get(3)?,
                path: r.get(4)?,
                filename: r.get(5)?,
                parent_dir: r.get(6)?,
                extension: r.get(7)?,
                title: r.get(8)?,
                description: r.get(9)?,
                creator: r.get(10)?,
                recorded_at: r.get(11)?,
                media_type: r.get(12)?,
                volume_id: r.get(13)?,
                os_file_id: r.get(14)?,
                size_bytes: r.get::<_, i64>(15)?.max(0) as u64,
                mtime_ns: r.get(16)?,
                head_hash: r.get(17)?,
                blake3_hash: r.get(18)?,
                sha256_hash: r.get(19)?,
                link_count: r.get::<_, i64>(20)?.max(1) as u64,
                analysis_level: r.get(21)?,
                duration_secs: r.get(22)?,
                width: r.get::<_, Option<i64>>(23)?.map(|v| v as u32),
                height: r.get::<_, Option<i64>>(24)?.map(|v| v as u32),
                video_codec: r.get(25)?,
                audio_codec: r.get(26)?,
                bitrate: r.get::<_, Option<i64>>(27)?.map(|v| v.max(0) as u64),
                fps: r.get(28)?,
                pix_fmt: r.get(29)?,
                vr_projection: r.get(30)?,
                thumbnail_path: r.get(31)?,
                integrity_status: r.get(32)?,
                is_online: r.get::<_, i64>(33)? != 0,
                tags: Vec::new(),
                duplicate_group_count: r.get(35)?,
                updated_at: r.get(34)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    drop(stmt);

    if !items.is_empty() {
        let mut tag_stmt = conn
            .prepare(
                "SELECT t.id, t.name, t.namespace, t.color, mt.source, mt.confidence, mt.status
                 FROM media_tags mt
                 JOIN tags t ON t.id = mt.tag_id
                 WHERE mt.asset_id = ?1 AND mt.status != 'rejected'
                 ORDER BY t.name ASC",
            )
            .map_err(|e| e.to_string())?;
        for item in &mut items {
            let badges: Vec<CatalogTagBadge> = tag_stmt
                .query_map(params![item.asset_id], |r| {
                    Ok(CatalogTagBadge {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        namespace: r.get(2)?,
                        color: r.get(3)?,
                        source: r.get(4)?,
                        confidence: r.get(5)?,
                        status: r.get(6)?,
                    })
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            item.tags = badges;
        }
    }

    Ok(CatalogPage {
        items,
        total_count,
        total_bytes,
        online_count,
        offline_count,
    })
}

pub fn get_current_path_for_file(db: &Database, file_key: &str) -> Result<Option<String>, String> {
    let conn = db.lock_conn()?;
    conn.query_row(
        "SELECT path FROM file_locations WHERE file_key = ?1 AND is_current = 1 LIMIT 1",
        params![file_key],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn load_entries_by_file_keys(
    db: &Database,
    file_keys: &[String],
) -> Result<Vec<CatalogEntry>, String> {
    if file_keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = std::collections::HashSet::new();
    let keys: Vec<_> = file_keys.iter().filter(|key| seen.insert(key.as_str())).cloned().collect();
    let mut all = Vec::with_capacity(keys.len());
    for chunk in keys.chunks(400) {
        let mut p = query_catalog_rows(
            db,
            &CatalogFilter {
                file_keys: Some(chunk.to_vec()),
                limit: Some(chunk.len()),
                ..Default::default()
            },
            true,
        )?;
        all.append(&mut p.items);
    }
    Ok(all)
}

/// Periodic background reconciliation loop (reconciles volume availability and enabled library roots).
pub fn start_catalog_reconciler(
    db: Database,
    ffprobe_provider: Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>,
) {
    std::thread::spawn(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        loop {
            std::thread::sleep(std::time::Duration::from_secs(90));
            if let Err(e) = refresh_catalog_volumes(&db) {
                eprintln!("[media-shack] refresh_catalog_volumes failed: {e}");
            }
            let fp = ffprobe_provider();
            if let Ok(roots) = list_library_roots(&db) {
                for r in roots {
                    if r.is_enabled {
                        if let Err(e) = scan_library_root(
                            &db,
                            &r.id,
                            fp.as_deref(),
                            Some(1),
                            &cancel,
                            None,
                        ) {
                            eprintln!("[media-shack] scan_library_root failed for {}: {e}", r.id);
                        }
                    }
                }
            }
        }
    });
}

pub fn get_asset_detail(db: &Database, file_key: &str) -> Result<AssetDetail, String> {
    let mut items = load_entries_by_file_keys(db, &[file_key.to_string()])?;
    let entry = items
        .pop()
        .ok_or_else(|| format!("Catalog file not found: {file_key}"))?;

    let conn = db.lock_conn()?;
    let probe_s: Option<String> = conn
        .query_row(
            "SELECT probe_json FROM media_files WHERE file_key = ?1",
            params![file_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    let probe = probe_s.and_then(|s| serde_json::from_str(&s).ok());

    let mut loc_stmt = conn
        .prepare(
            "SELECT location_id, file_key, root_id, path, filename, parent_dir, extension,
                    is_current, is_online, first_seen_at, last_seen_at
             FROM file_locations WHERE file_key = ?1 ORDER BY is_current DESC, last_seen_at DESC",
        )
        .map_err(|e| e.to_string())?;
    let locations = loc_stmt
        .query_map(params![file_key], |r| {
            Ok(FileLocationRecord {
                location_id: r.get(0)?,
                file_key: r.get(1)?,
                root_id: r.get(2)?,
                path: r.get(3)?,
                filename: r.get(4)?,
                parent_dir: r.get(5)?,
                extension: r.get(6)?,
                is_current: r.get::<_, i64>(7)? != 0,
                is_online: r.get::<_, i64>(8)? != 0,
                first_seen_at: r.get(9)?,
                last_seen_at: r.get(10)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut rel_stmt = conn
        .prepare(
            "SELECT id, source_asset_id, target_asset_id, source_file_key, target_file_key,
                    relationship_type, details_json, created_at
             FROM media_relationships
             WHERE source_asset_id = ?1 OR target_asset_id = ?1
             ORDER BY created_at DESC",
        )
        .map_err(|e| e.to_string())?;
    let relationships = rel_stmt
        .query_map(params![entry.asset_id], |r| {
            Ok(MediaRelationshipRecord {
                id: r.get(0)?,
                source_asset_id: r.get(1)?,
                target_asset_id: r.get(2)?,
                source_file_key: r.get(3)?,
                target_file_key: r.get(4)?,
                relationship_type: r.get(5)?,
                details_json: r.get(6)?,
                created_at: r.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut ocr_stmt = conn
        .prepare(
            "SELECT DISTINCT normalized_text FROM ocr_detections
             WHERE file_key = ?1 AND review_status != 'rejected'
             ORDER BY frequency DESC LIMIT 20",
        )
        .map_err(|e| e.to_string())?;
    let ocr_snippets = ocr_stmt
        .query_map(params![file_key], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<String>, _>>()
        .map_err(|e| e.to_string())?;

    Ok(AssetDetail {
        entry,
        probe,
        locations,
        relationships,
        ocr_snippets,
    })
}

pub fn get_catalog_stats(db: &Database) -> Result<CatalogStats, String> {
    let conn = db.lock_conn()?;
    let total_assets: usize = conn
        .query_row("SELECT COUNT(*) FROM media_assets", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|e| e.to_string())? as usize;
    let (total_files, online_files, offline_files, total_bytes, corrupted_count): (
        usize,
        usize,
        usize,
        u64,
        usize,
    ) = conn
        .query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN is_online = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN is_online = 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(size_bytes), 0),
                    COALESCE(SUM(CASE WHEN integrity_status = 'corrupted' THEN 1 ELSE 0 END), 0)
             FROM media_files mf
             WHERE EXISTS (SELECT 1 FROM file_locations fl
                           WHERE fl.file_key = mf.file_key AND fl.is_current = 1)",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? as usize,
                    r.get::<_, i64>(1)?.max(0) as usize,
                    r.get::<_, i64>(2)?.max(0) as usize,
                    r.get::<_, i64>(3)?.max(0) as u64,
                    r.get::<_, i64>(4)?.max(0) as usize,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    let total_tags: usize = conn
        .query_row("SELECT COUNT(*) FROM tags", [], |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())? as usize;
    let duplicate_edges: usize = conn
        .query_row(
            "SELECT COUNT(*) FROM similarity_edges se WHERE se.review_status != 'dismissed'
             AND EXISTS (SELECT 1 FROM file_locations WHERE file_key = se.file_key_a AND is_current = 1)
             AND EXISTS (SELECT 1 FROM file_locations WHERE file_key = se.file_key_b AND is_current = 1)",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|e| e.to_string())? as usize;

    Ok(CatalogStats {
        total_assets,
        total_files,
        online_files,
        offline_files,
        total_bytes,
        total_tags,
        duplicate_edges,
        corrupted_count,
    })
}

pub fn update_asset_metadata_fields(
    db: &Database,
    asset_id: &str,
    title: Option<&str>,
    description: Option<&str>,
    creator: Option<&str>,
    recorded_at: Option<&str>,
) -> Result<(), String> {
    let conn = db.lock_conn()?;
    let now = Utc::now().timestamp();
    conn.execute(
        "UPDATE media_assets SET
            title = COALESCE(?1, title),
            description = COALESCE(?2, description),
            creator = COALESCE(?3, creator),
            recorded_at = COALESCE(?4, recorded_at),
            updated_at = ?5
         WHERE asset_id = ?6",
        params![title, description, creator, recorded_at, now, asset_id],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    refresh_fts_for_asset(db, asset_id)
}

/// Read a file's current `(content_revision, analysis_unverified)` state.
pub fn get_file_content_revision(
    db: &Database,
    file_key: &str,
) -> Result<Option<(i64, bool)>, String> {
    let conn = db.lock_conn()?;
    conn.query_row(
        "SELECT COALESCE(content_revision, 1), COALESCE(analysis_unverified, 0) FROM media_files WHERE file_key = ?1",
        params![file_key],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? != 0)),
    )
    .optional()
    .map_err(|e| e.to_string())
}

/// Revision-guarded background analysis write: applies ONLY if `media_files.content_revision` still
/// matches `expected_revision`, preventing stale analysis workers from overwriting replaced content.
pub fn write_analysis_result_if_revision_matches(
    db: &Database,
    file_key: &str,
    expected_revision: i64,
    analysis_type: &str,
    algo_version: &str,
    result_json: &str,
) -> Result<bool, String> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let cur_rev: Option<i64> = tx
        .query_row(
            "SELECT COALESCE(content_revision, 1) FROM media_files WHERE file_key = ?1",
            params![file_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if cur_rev != Some(expected_revision) {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO analysis_results (id, file_key, analysis_type, algo_version, result_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(file_key, analysis_type, algo_version) DO UPDATE SET
            result_json = excluded.result_json,
            created_at = excluded.created_at",
        params![
            Uuid::new_v4().to_string(),
            file_key,
            analysis_type,
            algo_version,
            result_json,
            Utc::now().timestamp()
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real-file catalog and exact-hash stress benchmark. Set
    /// `MEDIA_SHACK_50K_FIXTURE` to a read-only tree containing 50,000 valid video files.
    #[test]
    #[ignore = "manual 50k real-file performance benchmark"]
    fn benchmark_real_50k_catalog_scan_and_exact_duplicates() {
        let fixture = std::env::var_os("MEDIA_SHACK_50K_FIXTURE")
            .expect("set MEDIA_SHACK_50K_FIXTURE to the prepared real-video corpus");
        let fixture = PathBuf::from(fixture);
        assert!(fixture.is_dir(), "benchmark fixture must be a directory");
        let expected_files = std::env::var("MEDIA_SHACK_BENCH_EXPECT_FILES")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(50_000);
        let scratch = temp_catalog_dir("real_50k_benchmark_db");
        assert!(!scratch.starts_with(&fixture), "database must be outside fixture");
        let db = Database::open(&scratch).unwrap();
        let root = add_library_root(&db, &fixture, Some("50k benchmark"), true, vec![], false, 0)
            .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));

        let started = std::time::Instant::now();
        let first = scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        let initial_scan_ms = started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(first.discovered_files, expected_files);
        assert_eq!(first.probed_files, 0, "level 0 must not invoke ffprobe");

        let started = std::time::Instant::now();
        let unchanged = scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        let unchanged_scan_ms = started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(unchanged.discovered_files, expected_files);
        assert_eq!(unchanged.unchanged_files, expected_files);
        assert_eq!(unchanged.probed_files, 0);

        let started = std::time::Instant::now();
        let (cold_groups, cold_bytes) =
            crate::duplicates::detect_exact_duplicates(&db, false, 8, &cancel).unwrap();
        let cold_exact_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = std::time::Instant::now();
        let (warm_groups, warm_bytes) =
            crate::duplicates::detect_exact_duplicates(&db, false, 8, &cancel).unwrap();
        let warm_exact_ms = started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(cold_groups, warm_groups);
        assert_eq!(cold_groups, expected_files / 2, "fixture is expected to contain identical file pairs");
        assert!(cold_bytes > 0, "cold exact analysis should hash candidate file contents");
        assert_eq!(warm_bytes, 0, "repeat exact analysis should reuse persisted hashes");

        eprintln!(
            "REAL_CATALOG_BENCH files={} initial_scan_ms={initial_scan_ms:.1} unchanged_scan_ms={unchanged_scan_ms:.1} exact_cold_ms={cold_exact_ms:.1} exact_cold_groups={cold_groups} exact_cold_bytes={cold_bytes} exact_repeat_ms={warm_exact_ms:.1} exact_repeat_groups={warm_groups} exact_repeat_bytes={warm_bytes}",
            first.discovered_files
        );
        drop(db);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn catalog_rescan_retires_only_the_deleted_copy() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let a = dir.path().join("deleted.mp4");
        let b = other.path().join("survivor.mp4");
        std::fs::write(&a, b"identical synthetic content").unwrap();
        std::fs::copy(&a, &b).unwrap();
        // Catalog roots are canonicalized. Capture both canonical fixture
        // paths while they exist (macOS can spell the temp path /var or /private/var).
        let a = a.canonicalize().unwrap();
        let b = b.canonicalize().unwrap();
        let db = Database::in_memory().unwrap();
        let root = add_library_root(&db, dir.path(), None, true, vec![], false, 0).unwrap();
        let other_root = add_library_root(&db, other.path(), None, true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let scan = |id: &str| scan_library_root(&db, id, None, Some(0), &cancel, None).unwrap();
        scan(&root.id);
        scan(&other_root.id);
        assert_eq!(query_catalog(&db, &CatalogFilter::default()).unwrap().total_count, 2);
        assert_eq!(crate::duplicates::detect_exact_duplicates(&db, false, 2, &cancel).unwrap().0, 1);
        assert_eq!(crate::duplicates::list_duplicate_groups(&db, None).unwrap().len(), 1);
        std::fs::remove_file(&a).unwrap();
        cancel.store(true, Ordering::Relaxed);
        assert!(scan(&root.id).canceled);
        assert_eq!(query_catalog(&db, &CatalogFilter::default()).unwrap().total_count, 2);
        cancel.store(false, Ordering::Relaxed);
        assert_eq!(scan(&root.id).retired_file_keys.len(), 1);
        let page = query_catalog(&db, &CatalogFilter::default()).unwrap();
        assert_eq!(page.total_count, 1, "the deleted path must not remain in the default list");
        assert_eq!(page.items[0].path, normalize_display_path(&b));
        assert!(crate::duplicates::list_duplicate_groups(&db, None).unwrap().is_empty());
        assert!(b.exists());
        assert_eq!(page.items[0].duplicate_group_count, 0);
        assert_eq!(query_catalog(&db, &CatalogFilter { only_duplicates: true, ..Default::default() }).unwrap().total_count, 0);
        refresh_catalog_volumes(&db).unwrap();
        let conn = db.lock_conn().unwrap();
        let history: (i64, i64) = conn.query_row(
            "SELECT is_current, is_online FROM file_locations WHERE path = ?1",
            params![normalize_display_path(&a)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(history, (0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn partial_or_unavailable_catalog_root_retains_its_unseen_file() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path().join("library");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("prior.mp4");
        std::fs::write(&path, b"synthetic").unwrap();
        let db = Database::in_memory().unwrap();
        let root = add_library_root(&db, &dir, None, true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let scan = || scan_library_root(&db, &root.id, None, Some(0), &cancel, None);
        scan().unwrap();
        // A partially readable namespace is not authoritative, even if another
        // missing path would otherwise be safe to retire.
        std::fs::remove_file(&path).unwrap();
        let unreadable = dir.join("unreadable");
        std::fs::create_dir(&unreadable).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read_dir(&unreadable).is_ok() {
            std::os::unix::fs::symlink("unavailable", dir.join("skipped-link")).unwrap();
        }
        let result = scan();
        std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.unwrap().skipped_files > 0);
        std::fs::rename(&dir, scratch.path().join("offline")).unwrap();
        db.lock_conn().unwrap().execute(
            "UPDATE library_roots SET volume_id = 'synthetic-unavailable-device' WHERE id = ?1",
            params![root.id],
        ).unwrap();
        assert!(scan().is_err(), "the reachable parent is not the original device");
        assert_eq!(query_catalog(&db, &CatalogFilter::default()).unwrap().total_count, 1);
    }

    #[test]
    fn catalog_rescan_retires_deleted_nested_and_attached_folders() {
        let scratch = tempfile::tempdir().unwrap();
        let root_path = scratch.path().join("root");
        let nested = root_path.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let keep = root_path.join("keep.mp4");
        std::fs::write(&keep, b"synthetic").unwrap();
        std::fs::write(nested.join("gone.mp4"), b"synthetic copy").unwrap();
        let db = Database::in_memory().unwrap();
        let root = add_library_root(&db, &root_path, None, true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let scan = || scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        let live_count = || query_catalog(&db, &CatalogFilter::default()).unwrap().total_count;
        scan();
        assert_eq!(live_count(), 2);
        std::fs::remove_dir_all(&nested).unwrap();
        assert_eq!(scan().retired_file_keys.len(), 1);
        assert_eq!(live_count(), 1);
        assert!(keep.exists());
        std::fs::remove_dir_all(&root_path).unwrap();
        assert_eq!(scan().retired_file_keys.len(), 1);
        assert_eq!(live_count(), 0);
        assert_eq!(db.lock_conn().unwrap().query_row(
            "SELECT COUNT(*) FROM file_locations WHERE is_current = 0", [], |row| row.get::<_,i64>(0)
        ).unwrap(), 2);
    }

    #[test]
    fn rescan_reanchors_the_two_survivors_of_a_deleted_exact_pivot() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["copy-a.mp4", "copy-b.mp4", "copy-c.mp4"] {
            std::fs::write(dir.path().join(file), b"same synthetic video").unwrap();
        }
        let db = Database::in_memory().unwrap();
        let root = add_library_root(&db, dir.path(), None, true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let scan = || scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        scan();
        crate::duplicates::detect_exact_duplicates(&db, false, 2, &cancel).unwrap();
        let groups = crate::duplicates::list_duplicate_groups(&db, Some("exact")).unwrap();
        let edges = &groups[0].edges;
        assert_eq!(edges.len(), 2);
        let pivot = [&edges[0].file_key_a, &edges[0].file_key_b]
            .into_iter().find(|key| **key == edges[1].file_key_a || **key == edges[1].file_key_b)
            .unwrap();
        let path = get_current_path_for_file(&db, pivot).unwrap().unwrap();
        std::fs::remove_file(path).unwrap();
        scan();
        let groups = crate::duplicates::list_duplicate_groups(&db, Some("exact")).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].members.len(), 2);
        let remaining = query_catalog(&db, &CatalogFilter { only_duplicates: true, ..Default::default() }).unwrap();
        assert_eq!(remaining.total_count, 2);
        assert!(remaining.items.iter().all(|item| item.duplicate_group_count == 1));
        crate::duplicates::dismiss_similarity_edge(&db, &groups[0].edges[0].id).unwrap();
        scan();
        assert!(crate::duplicates::list_duplicate_groups(&db, Some("exact")).unwrap().is_empty());
    }

    #[test]
    fn selected_file_keys_do_not_drop_later_items_when_one_has_several_locations() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("01-original.mp4");
        let alias = dir.path().join("02-alias.mp4");
        let last = dir.path().join("03-independent.mp4");
        std::fs::write(&original, b"hard links").unwrap();
        std::fs::hard_link(&original, &alias).unwrap();
        std::fs::write(&last, b"ordinary file").unwrap();
        let db = Database::in_memory().unwrap();
        let root = add_library_root(&db, dir.path(), None, true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        let rows = query_catalog(&db, &CatalogFilter::default()).unwrap().items;
        assert_eq!(rows.len(), 3, "the Library must still show all physical paths");
        assert_eq!(rows[0].file_key, rows[1].file_key);
        let expected = [rows[0].file_key.clone(), rows[2].file_key.clone()];
        let loaded = load_entries_by_file_keys(&db, &expected).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].location_id, rows[0].location_id);
        assert_eq!(loaded[1].file_key, rows[2].file_key, "a hard link must not consume another selection's slot");
        let repeated = vec![expected[0].clone(); 401];
        assert_eq!(load_entries_by_file_keys(&db, &repeated).unwrap().len(), 1);
        let requested = CatalogFilter { file_keys: Some(expected.to_vec()), ..Default::default() };
        assert_eq!(query_catalog(&db, &requested).unwrap().items.len(), 3);
    }

    #[test]
    fn rescan_reports_only_the_retired_hard_link_location() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.mp4");
        let alias = dir.path().join("alias.mp4");
        std::fs::write(&original, b"synthetic hard links").unwrap();
        std::fs::hard_link(&original, &alias).unwrap();
        let original = original.canonicalize().unwrap();
        let alias = alias.canonicalize().unwrap();
        let db = Database::in_memory().unwrap();
        let root = add_library_root(&db, dir.path(), None, true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let scan = || scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        scan();
        let before = query_catalog(&db, &CatalogFilter::default()).unwrap();
        assert_eq!(before.items.len(), 2);
        assert_eq!(before.items[0].file_key, before.items[1].file_key);
        let removed = before.items.iter().find(|row| row.path == normalize_display_path(&alias)).unwrap();
        std::fs::remove_file(&alias).unwrap();
        let report = scan();
        assert_eq!(report.retired_location_ids, vec![removed.location_id.clone()]);
        assert!(report.retired_file_keys.is_empty());
        let after = query_catalog(&db, &CatalogFilter::default()).unwrap();
        assert_eq!(after.items.len(), 1);
        assert_ne!(after.items[0].location_id, removed.location_id);
        assert_eq!(after.items[0].path, normalize_display_path(&original));
    }

    fn temp_catalog_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ms_catalog_{tag}_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fts_row_lookup_stays_stable_across_refresh_and_root_removal() {
        let dir = temp_catalog_dir("fts_lookup");
        let media_dir = dir.join("media");
        std::fs::create_dir_all(&media_dir).unwrap();
        std::fs::write(media_dir.join("LookupProbe.mp4"), vec![0x31u8; 4096]).unwrap();
        let db = Database::open(&dir).unwrap();
        let root = add_library_root(&db, &media_dir, Some("FTS"), true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        let asset_id: String = db
            .lock_conn()
            .unwrap()
            .query_row("SELECT asset_id FROM media_files LIMIT 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        let rowid: i64 = db
            .lock_conn()
            .unwrap()
            .query_row(
                "SELECT fts_rowid FROM media_fts_lookup WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .unwrap();
        let plan: String = db
            .lock_conn()
            .unwrap()
            .query_row(
                "EXPLAIN QUERY PLAN SELECT fts_rowid FROM media_fts_lookup WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            plan.contains("INDEX"),
            "asset lookup should use its unique index: {plan}"
        );
        refresh_fts_for_asset(&db, &asset_id).unwrap();
        let refreshed_rowid: i64 = db
            .lock_conn()
            .unwrap()
            .query_row(
                "SELECT rowid FROM media_fts WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(refreshed_rowid, rowid);
        remove_library_root(&db, &root.id, true).unwrap();
        let remaining: i64 = db
            .lock_conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM media_fts_lookup WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            remaining, 0,
            "orphan FTS lookup rows should be removed with the last location"
        );
        let remaining_fts: i64 = db
            .lock_conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM media_fts WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            remaining_fts, 0,
            "orphan FTS rows should be removed with the last location"
        );
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fts_rebind_replaced_location_matches_new_filename_and_keeps_rowid() {
        let dir = temp_catalog_dir("fts_rebind");
        let media_dir = dir.join("media");
        std::fs::create_dir_all(&media_dir).unwrap();
        // Canonicalize so old_path/new_path match the canonical paths stored by add_library_root
        // (on macOS, temp_dir() uses /var while canonicalize() resolves to /private/var).
        let media_dir = media_dir.canonicalize().unwrap();
        let old_path = media_dir.join("OriginalClipName.mp4");
        let new_path = media_dir.join("ReplacedClipName.mkv");
        std::fs::write(&old_path, vec![0x41u8; 4096]).unwrap();

        let db = Database::open(&dir).unwrap();
        let root =
            add_library_root(&db, &media_dir, Some("Rebind"), true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();

        let old_norm = normalize_display_path(&old_path);
        let (old_asset_id, old_rowid): (String, i64) = {
            let conn = db.lock_conn().unwrap();
            let asset_id: String = conn
                .query_row(
                    "SELECT mf.asset_id FROM file_locations fl
                     JOIN media_files mf ON mf.file_key = fl.file_key
                     WHERE fl.path = ?1 AND fl.is_current = 1",
                    params![old_norm],
                    |r| r.get(0),
                )
                .unwrap();
            let rowid: i64 = conn
                .query_row(
                    "SELECT fts_rowid FROM media_fts_lookup WHERE asset_id = ?1",
                    params![asset_id],
                    |r| r.get(0),
                )
                .unwrap();
            (asset_id, rowid)
        };

        // Create a distinct physical file and replace the original path via production helper.
        std::fs::write(&new_path, vec![0x52u8; 6144]).unwrap();
        std::fs::remove_file(&old_path).unwrap();
        let new_fp = capture_file_identity(&new_path).unwrap();
        let rebound = rebind_replaced_catalog_location(&db, &old_path, &new_path, &new_fp).unwrap();
        assert!(
            rebound,
            "expected rebind_replaced_catalog_location to match existing asset"
        );

        let new_norm = normalize_display_path(&new_path);
        let (active_asset_id, asset_file_count, new_rowid): (String, i64, i64) = {
            let conn = db.lock_conn().unwrap();
            let aid: String = conn
                .query_row(
                    "SELECT mf.asset_id FROM file_locations fl
                     JOIN media_files mf ON mf.file_key = fl.file_key
                     WHERE fl.path = ?1 AND fl.is_current = 1 AND fl.is_online = 1",
                    params![new_norm],
                    |r| r.get(0),
                )
                .unwrap();
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media_files WHERE asset_id = ?1",
                    params![aid],
                    |r| r.get(0),
                )
                .unwrap();
            let rowid: i64 = conn
                .query_row(
                    "SELECT fts_rowid FROM media_fts_lookup WHERE asset_id = ?1",
                    params![aid],
                    |r| r.get(0),
                )
                .unwrap();
            (aid, count, rowid)
        };

        assert_eq!(
            active_asset_id, old_asset_id,
            "rebind must reuse the same asset_id"
        );
        assert_eq!(
            asset_file_count, 2,
            "old offline and new online media_files rows coexist"
        );
        assert_eq!(
            new_rowid, old_rowid,
            "FTS lookup rowid must stay stable across rebind"
        );

        let (
            fts_new_filename_hits,
            fts_new_path_hits,
            fts_old_filename_or_path_hits,
            fts_old_title_hits,
            fts_old_global_hits,
            indexed_filename,
            indexed_title,
        ): (i64, i64, i64, i64, i64, String, String) = {
            let conn = db.lock_conn().unwrap();
            let new_fn: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media_fts WHERE media_fts MATCH 'filename : ReplacedClipName'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let new_p: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media_fts WHERE media_fts MATCH 'path : ReplacedClipName'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let old_fp: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media_fts WHERE media_fts MATCH 'filename : OriginalClipName OR path : OriginalClipName'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let old_t: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media_fts WHERE media_fts MATCH 'title : OriginalClipName'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let old_global: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media_fts WHERE media_fts MATCH 'OriginalClipName'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let (fname, title): (String, String) = conn
                .query_row(
                    "SELECT filename, title FROM media_fts WHERE asset_id = ?1",
                    params![active_asset_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            (new_fn, new_p, old_fp, old_t, old_global, fname, title)
        };
        assert_eq!(
            indexed_filename, "ReplacedClipName.mkv",
            "media_fts must index the active replacement file, not the old offline row"
        );
        assert_eq!(
            fts_new_filename_hits, 1,
            "FTS filename column must match the new filename"
        );
        assert_eq!(
            fts_new_path_hits, 1,
            "FTS path column must match the new path"
        );
        assert_eq!(
            fts_old_filename_or_path_hits, 0,
            "FTS filename and path columns must not keep matching the old filename"
        );
        // `media_assets` has no title-source flag to distinguish an explicit user title from the
        // initial stem default, so rebind preserves `title` (explaining the global MATCH hit).
        assert_eq!(indexed_title, "OriginalClipName");
        assert_eq!(fts_old_title_hits, 1);
        assert_eq!(fts_old_global_hits, 1);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn fts_rebind_same_name_via_symlinked_parent_stores_canonical_path_and_keeps_match() {
        let dir = temp_catalog_dir("fts_rebind_symlink_parent");
        let real_media = dir.join("real_media");
        let link_media = dir.join("link_media");
        std::fs::create_dir_all(&real_media).unwrap();
        let real_media = real_media.canonicalize().unwrap();
        std::os::unix::fs::symlink(&real_media, &link_media).unwrap();

        let real_clip = real_media.join("SameNameClip.mp4");
        let link_clip = link_media.join("SameNameClip.mp4");
        std::fs::write(&real_clip, vec![0x31u8; 4096]).unwrap();

        let db = Database::open(&dir).unwrap();
        let root =
            add_library_root(&db, &real_media, Some("SymParent"), true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();

        let (orig_asset_id, orig_rowid): (String, i64) = {
            let conn = db.lock_conn().unwrap();
            let aid: String = conn
                .query_row("SELECT asset_id FROM media_files LIMIT 1", [], |r| r.get(0))
                .unwrap();
            let rid: i64 = conn
                .query_row(
                    "SELECT fts_rowid FROM media_fts_lookup WHERE asset_id = ?1",
                    params![aid],
                    |r| r.get(0),
                )
                .unwrap();
            (aid, rid)
        };

        // Replace with a distinct inode at the same filename and rebind via symlinked parent path.
        let tmp = real_media.join("SameNameClip.new.mp4");
        std::fs::write(&tmp, vec![0x44u8; 6144]).unwrap();
        std::fs::rename(&tmp, &real_clip).unwrap();
        let new_fp = capture_file_identity(&link_clip).unwrap();
        assert!(
            rebind_replaced_catalog_location(&db, &link_clip, &link_clip, &new_fp).unwrap(),
            "parent-canonical fallback must match when called through a symlinked parent"
        );

        let expected_norm = normalize_display_path(&real_clip);
        let (stored_path, stored_asset_id, new_rowid, indexed_name, match_hits): (
            String,
            String,
            i64,
            String,
            i64,
        ) = {
            let conn = db.lock_conn().unwrap();
            let (p, aid): (String, String) = conn
                .query_row(
                    "SELECT fl.path, mf.asset_id FROM file_locations fl
                     JOIN media_files mf ON mf.file_key = fl.file_key
                     WHERE fl.is_current = 1 AND fl.is_online = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            let rid: i64 = conn
                .query_row(
                    "SELECT fts_rowid FROM media_fts_lookup WHERE asset_id = ?1",
                    params![aid],
                    |r| r.get(0),
                )
                .unwrap();
            let fname: String = conn
                .query_row(
                    "SELECT filename FROM media_fts WHERE asset_id = ?1",
                    params![aid],
                    |r| r.get(0),
                )
                .unwrap();
            let hits: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media_fts WHERE media_fts MATCH 'SameNameClip'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            (p, aid, rid, fname, hits)
        };
        assert_eq!(
            stored_path, expected_norm,
            "stored location must use canonical parent path"
        );
        assert_eq!(stored_asset_id, orig_asset_id);
        assert_eq!(new_rowid, orig_rowid);
        assert_eq!(indexed_name, "SameNameClip.mp4");
        assert_eq!(match_hits, 1);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_v5_backfills_nonempty_fts_lookup_and_deduplicates_rows() {
        let dir = temp_catalog_dir("mig_v5_backfill");
        let media_dir = dir.join("media");
        std::fs::create_dir_all(&media_dir).unwrap();
        std::fs::write(media_dir.join("PreV5Clip.mp4"), vec![0x61u8; 4096]).unwrap();

        let db = Database::open(&dir).unwrap();
        let root =
            add_library_root(&db, &media_dir, Some("PreV5"), true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();

        let (asset_id, expected_min_rowid): (String, i64) = {
            let conn = db.lock_conn().unwrap();
            let aid: String = conn
                .query_row("SELECT asset_id FROM media_files LIMIT 1", [], |r| r.get(0))
                .unwrap();
            // Simulate a pre-v5 (v4) database with duplicate media_fts rows and a NULL asset_id row.
            conn.execute_batch(
                "DELETE FROM schema_migrations WHERE version = 5;
                 DROP TABLE media_fts_lookup;
                 DELETE FROM media_fts;",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO media_fts (asset_id, filename, path, title, creator, tags_text, ocr_text, codec)
                 VALUES (?1, 'PreV5Clip.mp4', '/tmp/PreV5Clip.mp4', 'PreV5Clip', '', '', '', 'h264')",
                params![aid],
            )
            .unwrap();
            let min_rowid = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO media_fts (asset_id, filename, path, title, creator, tags_text, ocr_text, codec)
                 VALUES (?1, 'PreV5Clip_dup.mp4', '/tmp/PreV5Clip_dup.mp4', 'Duplicate', '', '', '', 'h264')",
                params![aid],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO media_fts (asset_id, filename, path, title, creator, tags_text, ocr_text, codec)
                 VALUES (NULL, 'Orphan.mp4', '/tmp/Orphan.mp4', 'Orphan', '', '', '', 'h264')",
                [],
            )
            .unwrap();
            (aid, min_rowid)
        };
        drop(db);

        // Reopen database to run migration v5 on the nonempty pre-v5 state.
        let reopened = Database::open(&dir).unwrap();
        let (has_v5, lookup_count, lookup_rowid, fts_count, match_count): (
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = {
            let conn = reopened.lock_conn().unwrap();
            let v5: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM schema_migrations WHERE version = 5",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let lc: i64 = conn
                .query_row("SELECT COUNT(*) FROM media_fts_lookup", [], |r| r.get(0))
                .unwrap();
            let lr: i64 = conn
                .query_row(
                    "SELECT fts_rowid FROM media_fts_lookup WHERE asset_id = ?1",
                    params![asset_id],
                    |r| r.get(0),
                )
                .unwrap();
            let fc: i64 = conn
                .query_row("SELECT COUNT(*) FROM media_fts", [], |r| r.get(0))
                .unwrap();
            let mc: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media_fts WHERE media_fts MATCH 'PreV5Clip'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            (v5, lc, lr, fc, mc)
        };
        assert_eq!(has_v5, 1);
        assert_eq!(lookup_count, 1);
        assert_eq!(lookup_rowid, expected_min_rowid);
        assert_eq!(
            fts_count, 1,
            "duplicate and NULL asset_id rows must be pruned"
        );
        assert_eq!(match_count, 1, "backfilled FTS row must remain searchable");

        drop(reopened);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_scanned_file_batch_rolls_back_and_can_be_retried() {
        let dir = temp_catalog_dir("batch_rollback");
        let media_dir = dir.join("media");
        std::fs::create_dir_all(&media_dir).unwrap();
        let path = media_dir.join("retry.mp4");
        std::fs::write(&path, vec![0x73u8; 4096]).unwrap();
        let db = Database::open(&dir).unwrap();
        let fp = capture_file_identity(&path).unwrap();
        let pending = PendingScannedFile {
            norm_path: normalize_display_path(&path),
            filename: "retry.mp4".to_string(),
            parent_dir: normalize_display_path(&media_dir),
            extension: "mp4".to_string(),
            media_type: "video".to_string(),
            path: path.clone(),
            fingerprint: fp,
        };
        db.lock_conn().unwrap().execute_batch(
            "CREATE TRIGGER fail_catalog_insert BEFORE INSERT ON media_assets
             BEGIN SELECT RAISE(ABORT, 'injected batch failure'); END;",
        ).unwrap();
        let mut added = 0;
        let mut unchanged = 0;
        let mut moved = 0;
        let mut metadata = 0;
        let mut changed = 0;
        let mut probes = Vec::new();
        let failed = upsert_scanned_file_batch(
            &db, None, std::slice::from_ref(&pending), Utc::now().timestamp(),
            &mut added, &mut unchanged, &mut moved, &mut metadata, &mut changed, 0, &mut probes,
        );
        assert!(failed.is_err());
        let conn = db.lock_conn().unwrap();
        for table in ["media_assets", "media_files", "file_locations"] {
            let count: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0)).unwrap();
            assert_eq!(count, 0, "failed batch must not leave partial {table} rows");
        }
        drop(conn);
        db.lock_conn().unwrap().execute_batch("DROP TRIGGER fail_catalog_insert;").unwrap();
        upsert_scanned_file_batch(
            &db, None, std::slice::from_ref(&pending), Utc::now().timestamp(),
            &mut added, &mut unchanged, &mut moved, &mut metadata, &mut changed, 0, &mut probes,
        ).unwrap();
        assert_eq!(added, 1, "retry should insert the pending media row");
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_full_hash_confirms_metadata_touch_without_dropping_analysis() {
        let dir = temp_catalog_dir("full_hash_touch");
        let media_dir = dir.join("media");
        std::fs::create_dir_all(&media_dir).unwrap();
        let path = media_dir.join("verified.mp4");
        std::fs::write(&path, vec![0x28u8; 4096]).unwrap();
        let db = Database::open(&dir).unwrap();
        let root = add_library_root(&db, &media_dir, Some("verified"), true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        let file_key: String = db.lock_conn().unwrap().query_row(
            "SELECT file_key FROM media_files LIMIT 1", [], |row| row.get(0)
        ).unwrap();
        let full_hash = crate::platform::capture_file_identity_with_blake3(&path)
            .unwrap().full_blake3.unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute("UPDATE media_files SET blake3_hash = ?1 WHERE file_key = ?2", params![full_hash, file_key]).unwrap();
            conn.execute(
                "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at) VALUES ('verified-stream', ?1, 'stream_hash', 'test', 'keep', 1)",
                params![file_key],
            ).unwrap();
            conn.execute(
                "INSERT INTO analysis_results (id, file_key, analysis_type, algo_version, result_json, created_at) VALUES ('verified-analysis', ?1, 'visual', 'test', '{}', 1)",
                params![file_key],
            ).unwrap();
        }
        let before = get_file_content_revision(&db, &file_key).unwrap().unwrap();
        let touched = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::open(&path).unwrap().set_times(std::fs::FileTimes::new().set_modified(touched)).unwrap();
        let report = scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        assert_eq!(report.metadata_only_updated, 1);
        assert_eq!(get_file_content_revision(&db, &file_key).unwrap().unwrap(), before);
        let conn = db.lock_conn().unwrap();
        let stream_cache: i64 = conn.query_row(
            "SELECT COUNT(*) FROM fingerprints WHERE file_key = ?1 AND fp_type = 'stream_hash'",
            params![file_key], |row| row.get(0),
        ).unwrap();
        let analysis: i64 = conn.query_row(
            "SELECT COUNT(*) FROM analysis_results WHERE file_key = ?1",
            params![file_key], |row| row.get(0),
        ).unwrap();
        assert_eq!(stream_cache, 1, "matching full hash preserves stream cache");
        assert_eq!(analysis, 1, "matching full hash preserves derived analysis");
        drop(conn);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn metadata_touch_marks_unverified_and_content_change_bumps_revision_rejecting_stale_worker() {
        let dir = temp_catalog_dir("rev");
        let db = Database::open(&dir).unwrap();
        let media_dir = dir.join("media");
        std::fs::create_dir_all(&media_dir).unwrap();
        let clip = media_dir.join("BeachSunset.mp4");
        std::fs::write(&clip, vec![0x11u8; 4096]).unwrap();

        let root = add_library_root(&db, &media_dir, Some("Test"), true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let r1 = scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        assert_eq!(r1.added_files, 1);

        let page = query_catalog(
            &db,
            &CatalogFilter {
                search_text: Some("sunset".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            page.items.len(),
            1,
            "substring search must match BeachSunset.mp4"
        );
        let entry = &page.items[0];
        let fkey = entry.file_key.clone();
        let asset_id = entry.asset_id.clone();

        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at) VALUES (?1, ?2, 'stream_hash', 'test', 'stale', 1)",
                params![Uuid::new_v4().to_string(), fkey],
            ).unwrap();
            conn.execute(
                "INSERT INTO analysis_results (id, file_key, analysis_type, algo_version, result_json, created_at) VALUES (?1, ?2, 'visual', 'test', '{}', 1)",
                params![Uuid::new_v4().to_string(), fkey],
            ).unwrap();
            conn.execute(
                "INSERT INTO media_embeddings (id, file_key, model_version, dimensions, vector_blob, created_at) VALUES (?1, ?2, 'test', 1, X'00', 1)",
                params![Uuid::new_v4().to_string(), fkey],
            ).unwrap();
            conn.execute(
                "INSERT INTO similarity_edges (id, file_key_a, file_key_b, match_kind, confidence, review_status, created_at) VALUES (?1, ?2, ?2, 'equivalent_stream', 0.99, 'pending', 1)",
                params![Uuid::new_v4().to_string(), fkey],
            ).unwrap();
            conn.execute(
                "INSERT INTO similarity_edges (id, file_key_a, file_key_b, match_kind, confidence, review_status, created_at) VALUES (?1, ?2, ?2, 'perceptual', 0.8, 'dismissed', 1)",
                params![Uuid::new_v4().to_string(), fkey],
            ).unwrap();
            conn.execute(
                "INSERT INTO face_groups (id, label, is_unassigned, is_excluded, created_at, updated_at) VALUES ('curated-face', 'Family', 0, 0, 1, 1)",
                [],
            ).unwrap();
            conn.execute(
                "INSERT INTO face_observations (id, file_key, group_id, timestamp_secs, bbox_json, embedding_blob, confidence, created_at) VALUES ('curated-observation', ?1, 'curated-face', 0.0, '{}', X'00', 1.0, 1)",
                params![fkey],
            ).unwrap();
            conn.execute(
                "INSERT INTO face_observations (id, file_key, timestamp_secs, bbox_json, embedding_blob, confidence, created_at) VALUES ('machine-observation', ?1, 1.0, '{}', X'00', 0.5, 1)",
                params![fkey],
            ).unwrap();
            conn.execute(
                "INSERT INTO ocr_detections (id, file_key, raw_text, normalized_text, confidence, timestamp_secs, review_status, created_at) VALUES ('accepted-ocr', ?1, 'label', 'label', 1.0, 0.0, 'accepted', 1)",
                params![fkey],
            ).unwrap();
            conn.execute(
                "INSERT INTO ocr_detections (id, file_key, raw_text, normalized_text, confidence, timestamp_secs, review_status, created_at) VALUES ('pending-ocr', ?1, 'watermark', 'watermark', 1.0, 0.0, 'pending', 1)",
                params![fkey],
            ).unwrap();
        }

        // Assign a user tag and seed a similarity edge
        crate::organize::assign_tags_bulk(
            &db,
            std::slice::from_ref(&asset_id),
            &["vacation".to_string()],
            "manual",
            1.0,
        )
        .unwrap();
        let (rev0, unv0) = get_file_content_revision(&db, &fkey).unwrap().unwrap();
        assert_eq!(rev0, 1);
        assert!(!unv0);

        // 1. Metadata-only touch (same size, same head/tail, different mtime) -> marks analysis_unverified = true
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "UPDATE media_files SET mtime_ns = mtime_ns - 5000000000 WHERE file_key = ?1",
                params![&fkey],
            )
            .unwrap();
        }
        let r2 = scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        assert_eq!(r2.metadata_only_updated, 1);
        let (rev_after_touch, unv_after_touch) =
            get_file_content_revision(&db, &fkey).unwrap().unwrap();
        assert_eq!(rev_after_touch, 2, "metadata uncertainty must invalidate old worker revisions");
        assert!(
            unv_after_touch,
            "same-size mtime touch must mark derived analysis unverified"
        );
        {
            let conn = db.lock_conn().unwrap();
            for table in ["fingerprints", "analysis_results", "media_embeddings"] {
                let count: i64 = conn.query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE file_key = ?1"),
                    params![fkey], |row| row.get(0),
                ).unwrap();
                assert_eq!(count, 0, "metadata touch must invalidate stale {table}");
            }
            let edge_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM similarity_edges WHERE file_key_a = ?1 OR file_key_b = ?1",
                params![fkey], |row| row.get(0),
            ).unwrap();
            assert_eq!(edge_count, 1, "pending similarity must clear while reviewed decisions remain");
            let curated_faces: i64 = conn.query_row(
                "SELECT COUNT(*) FROM face_observations WHERE file_key = ?1 AND group_id = 'curated-face'",
                params![fkey], |row| row.get(0),
            ).unwrap();
            assert_eq!(curated_faces, 1, "user-assigned face labels must survive metadata touches");
            let machine_faces: i64 = conn.query_row(
                "SELECT COUNT(*) FROM face_observations WHERE file_key = ?1 AND group_id IS NULL",
                params![fkey], |row| row.get(0),
            ).unwrap();
            assert_eq!(machine_faces, 0, "unreviewed machine face observations should be invalidated");
            let reviewed_ocr: i64 = conn.query_row(
                "SELECT COUNT(*) FROM ocr_detections WHERE file_key = ?1 AND review_status = 'accepted'",
                params![fkey], |row| row.get(0),
            ).unwrap();
            assert_eq!(reviewed_ocr, 1, "reviewed OCR annotations must survive metadata touches");
            let pending_ocr: i64 = conn.query_row(
                "SELECT COUNT(*) FROM ocr_detections WHERE file_key = ?1 AND review_status = 'pending'",
                params![fkey], |row| row.get(0),
            ).unwrap();
            assert_eq!(pending_ocr, 0, "unreviewed OCR results should be invalidated");
        }

        // 2. Confirmed in-place content change (different head bytes) -> bumps content_revision, preserves tags
        std::fs::write(&clip, vec![0x99u8; 4096]).unwrap();
        let r3 = scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        assert_eq!(r3.content_changed_files, 1);
        let (rev_after_edit, unv_after_edit) =
            get_file_content_revision(&db, &fkey).unwrap().unwrap();
        assert_eq!(rev_after_edit, 3);
        assert!(!unv_after_edit);

        // 3. Stale background worker holding old revision 1 MUST be rejected
        let stale_ok =
            write_analysis_result_if_revision_matches(&db, &fkey, 1, "ocr", "v1", "{}").unwrap();
        assert!(
            !stale_ok,
            "stale worker write for superseded revision must be rejected"
        );
        let fresh_ok =
            write_analysis_result_if_revision_matches(&db, &fkey, 3, "ocr", "v1", "{}").unwrap();
        assert!(
            fresh_ok,
            "fresh worker write for current revision must succeed"
        );

        // User tags must survive content invalidation
        let after_tags = query_catalog(
            &db,
            &CatalogFilter {
                file_keys: Some(vec![fkey]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(after_tags.items[0].tags.len(), 1);
        assert_eq!(after_tags.items[0].tags[0].name, "vacation");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
