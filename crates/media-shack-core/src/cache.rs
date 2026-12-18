#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use crate::analysis::{analysis_cache_dir, clear_analysis_cache};
use crate::db::Database;
use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

fn remove_file_if_exists_logged(path: &Path, ctx: &str) -> bool {
    match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
        Err(err) => {
            eprintln!("[media-shack] cache ({ctx}): failed to remove file {}: {err}", path.display());
            false
        }
    }
}

fn remove_dir_all_if_exists_logged(path: &Path, ctx: &str) -> bool {
    match std::fs::remove_dir_all(path) {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
        Err(err) => {
            eprintln!("[media-shack] cache ({ctx}): failed to remove dir {}: {err}", path.display());
            false
        }
    }
}

const CACHE_PREFS_KEY: &str = "cache_preferences";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CachePreferences {
    pub posters: bool,
    pub inline_previews: bool,
    pub storyboards: bool,
    pub analysis_frames: bool,
    pub file_hashes: bool,
    pub encrypt_image_caches: bool,
}

impl Default for CachePreferences {
    fn default() -> Self {
        Self {
            posters: true,
            inline_previews: true,
            storyboards: true,
            analysis_frames: true,
            file_hashes: true,
            encrypt_image_caches: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheCategoryStat {
    pub id: String,
    pub label: String,
    pub description: String,
    pub enabled: Option<bool>,
    pub bytes: u64,
    pub item_count: usize,
    pub item_unit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheOverview {
    pub preferences: CachePreferences,
    pub categories: Vec<CacheCategoryStat>,
    pub total_bytes: u64,
    pub total_items: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheClearResult {
    pub category_id: String,
    pub freed_bytes: u64,
    pub removed_items: usize,
    pub overview: CacheOverview,
}

/// Deterministic, cross-platform 24-hex-char BLAKE3 cache key (96 bits).
pub fn cache_key_hex(parts: &[&str]) -> String {
    let mut h = blake3::Hasher::new();
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            h.update(&[0u8]);
        }
        h.update(part.as_bytes());
    }
    let hex = h.finalize().to_hex();
    hex.as_str()[..24].to_string()
}

pub fn checked_cache_preferences(db: &Database) -> Result<CachePreferences, String> {
    let prefs = db.get_setting::<CachePreferences>(CACHE_PREFS_KEY)?.unwrap_or_default();
    if prefs.encrypt_image_caches && !crate::cache_crypto::has_cache_key(&db.app_data_dir) {
        return Err("Missing preview encryption key. Restore the original .cache-key.".into());
    }
    Ok(prefs)
}

pub fn get_cache_preferences(db: &Database) -> CachePreferences {
    db.get_setting::<CachePreferences>(CACHE_PREFS_KEY)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn save_cache_preferences(
    db: &Database,
    prefs: &CachePreferences,
) -> Result<CachePreferences, String> {
    db.set_setting(CACHE_PREFS_KEY, prefs)?;
    Ok(prefs.clone())
}

pub fn register_cache_entry(
    db: &Database,
    cache_key: &str,
    namespace: &str,
    abs_path: &Path,
    owner_kind: Option<&str>,
    owner_id: Option<&str>,
    bytes: u64,
) {
    let rel_path = abs_path
        .strip_prefix(&db.app_data_dir)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| abs_path.to_string_lossy().to_string());
    let now = Utc::now().timestamp();
    match db.lock_conn() {
        Ok(conn) => {
            if let Err(err) = conn.execute(
                "INSERT INTO cache_entries (cache_key, namespace, rel_path, owner_kind, owner_id, bytes, last_accessed_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
                 ON CONFLICT(cache_key) DO UPDATE SET
                     namespace = excluded.namespace,
                     rel_path = excluded.rel_path,
                     owner_kind = COALESCE(cache_entries.owner_kind, excluded.owner_kind),
                     owner_id = COALESCE(cache_entries.owner_id, excluded.owner_id),
                     bytes = excluded.bytes,
                     last_accessed_at = excluded.last_accessed_at",
                params![cache_key, namespace, rel_path, owner_kind, owner_id, bytes as i64, now],
            ) {
                eprintln!("[media-shack] cache (register_cache_entry): upsert failed for {cache_key}: {err}");
            }
            if let (Some(ok), Some(oid)) = (owner_kind, owner_id) {
                if let Err(err) = conn.execute(
                    "INSERT OR IGNORE INTO cache_entry_owners (cache_key, owner_kind, owner_id, created_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![cache_key, ok, oid, now],
                ) {
                    eprintln!("[media-shack] cache (register_cache_entry): owner link failed for {cache_key}: {err}");
                }
            }
        }
        Err(err) => {
            eprintln!("[media-shack] cache (register_cache_entry): db lock failed for {cache_key}: {err}");
        }
    }
}

/// Look up the most recently accessed cached file for a given `(namespace, owner_kind, owner_id)`
/// directly from SQLite without touching the original media source drive.
pub fn lookup_cached_entry_for_owner(
    db: &Database,
    namespace: &str,
    owner_kind: &str,
    owner_id: &str,
) -> Option<(String, PathBuf, u64)> {
    let candidates: Vec<(String, String)> = {
        let conn = db.lock_conn().ok()?;
        let mut stmt = conn
            .prepare(
                "SELECT ce.cache_key, ce.rel_path
                 FROM cache_entries ce
                 WHERE ce.namespace = ?1
                   AND (
                     (ce.owner_kind = ?2 AND ce.owner_id = ?3)
                     OR EXISTS (
                       SELECT 1 FROM cache_entry_owners o
                       WHERE o.cache_key = ce.cache_key
                         AND o.owner_kind = ?2
                         AND o.owner_id = ?3
                     )
                   )
                 ORDER BY ce.last_accessed_at DESC
                 LIMIT 4",
            )
            .ok()?;
        let rows: Vec<(String, String)> = stmt
            .query_map(params![namespace, owner_kind, owner_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .ok()?
            .flatten()
            .collect();
        rows
    };

    for (cache_key, rel_path) in candidates {
        let abs = {
            let p = PathBuf::from(&rel_path);
            if p.is_absolute() {
                p
            } else {
                db.app_data_dir.join(&p)
            }
        };
        if let Ok(meta) = std::fs::metadata(&abs) {
            if meta.is_file() && meta.len() >= 256 {
                return Some((cache_key, abs, meta.len()));
            }
        }
    }
    None
}

pub fn purge_owner(db: &Database, owner_kind: &str, owner_id: &str) -> usize {
    let rows: Vec<(String, String)> = {
        let Ok(conn) = db.lock_conn() else {
            return 0;
        };
        // Collect keys associated with this owner (via many-to-many table or legacy single-owner columns)
        let mut candidate_keys: Vec<String> = conn
            .prepare(
                "SELECT DISTINCT cache_key FROM cache_entry_owners WHERE owner_kind = ?1 AND owner_id = ?2
                 UNION
                 SELECT cache_key FROM cache_entries WHERE owner_kind = ?1 AND owner_id = ?2",
            )
            .ok()
            .and_then(|mut s| {
                s.query_map(params![owner_kind, owner_id], |r| r.get::<_, String>(0))
                    .ok()
                    .map(|iter| iter.flatten().collect())
            })
            .unwrap_or_default();
        candidate_keys.sort();
        candidate_keys.dedup();

        // Release ONLY this owner's references
        if let Err(err) = conn.execute(
            "DELETE FROM cache_entry_owners WHERE owner_kind = ?1 AND owner_id = ?2",
            params![owner_kind, owner_id],
        ) {
            eprintln!("[media-shack] cache (purge_owner): failed to delete owner refs for {owner_kind}/{owner_id}: {err}");
        }

        let mut unreferenced = Vec::new();
        for key in candidate_keys {
            let remaining_owners: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM cache_entry_owners WHERE cache_key = ?1",
                    params![&key],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if remaining_owners == 0 {
                if let Ok(rel) = conn.query_row(
                    "SELECT rel_path FROM cache_entries WHERE cache_key = ?1",
                    params![&key],
                    |r| r.get::<_, String>(0),
                ) {
                    unreferenced.push((key.clone(), rel));
                }
                if let Err(err) = conn.execute(
                    "DELETE FROM cache_entries WHERE cache_key = ?1",
                    params![&key],
                ) {
                    eprintln!("[media-shack] cache (purge_owner): failed to delete cache_entries row {key}: {err}");
                }
            } else {
                // Update legacy single-owner columns if they pointed to the purged owner
                if let Err(err) = conn.execute(
                    "UPDATE cache_entries SET owner_kind = NULL, owner_id = NULL WHERE cache_key = ?1 AND owner_kind = ?2 AND owner_id = ?3",
                    params![&key, owner_kind, owner_id],
                ) {
                    eprintln!("[media-shack] cache (purge_owner): failed to clear legacy owner on {key}: {err}");
                }
            }
        }
        unreferenced
    };
    let mut removed = 0usize;
    for (_key, rel) in rows {
        let p = Path::new(&rel);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            db.app_data_dir.join(p)
        };
        if full.starts_with(&db.app_data_dir)
            && full.is_file()
            && std::fs::remove_file(&full).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

pub fn evict_namespace_lru(
    db: &Database,
    namespace: &str,
    max_bytes: u64,
    keep_key: Option<&str>,
) -> u64 {
    let entries: Vec<(String, String, u64)> = {
        let Ok(conn) = db.lock_conn() else {
            return 0;
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT cache_key, rel_path, bytes FROM cache_entries
             WHERE namespace = ?1
             ORDER BY last_accessed_at ASC",
        ) else {
            return 0;
        };
        let rows = stmt
            .query_map(params![namespace], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
                ))
            })
            .ok()
            .map(|it| it.flatten().collect::<Vec<_>>())
            .unwrap_or_default();
        rows
    };

    let mut total: u64 = entries.iter().map(|(_, _, b)| *b).sum();
    if total <= max_bytes {
        return 0;
    }
    let mut freed = 0u64;
    let mut deleted_keys = Vec::new();
    for (key, rel, bytes) in entries {
        if total <= max_bytes {
            break;
        }
        if keep_key == Some(key.as_str()) {
            continue;
        }
        let p = Path::new(&rel);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            db.app_data_dir.join(p)
        };
        let removed_ok = if full.starts_with(&db.app_data_dir) && full.is_file() {
            remove_file_if_exists_logged(&full, "evict_namespace_lru")
        } else {
            true
        };
        if removed_ok {
            total = total.saturating_sub(bytes);
            freed = freed.saturating_add(bytes);
            deleted_keys.push(key);
        }
    }
    if !deleted_keys.is_empty() {
        match db.lock_conn() {
            Ok(conn) => {
                for k in &deleted_keys {
                    if let Err(err) = conn.execute("DELETE FROM cache_entries WHERE cache_key = ?1", params![k]) {
                        eprintln!("[media-shack] cache (evict_namespace_lru): failed to delete cache_entries row {k}: {err}");
                    }
                }
            }
            Err(err) => {
                eprintln!("[media-shack] cache (evict_namespace_lru): db lock failed: {err}");
            }
        }
    }
    freed
}

fn clear_namespace_index(db: &Database, namespace: &str) {
    match db.lock_conn() {
        Ok(conn) => {
            if let Err(err) = conn.execute(
                "DELETE FROM cache_entries WHERE namespace = ?1",
                params![namespace],
            ) {
                eprintln!("[media-shack] cache (clear_namespace_index): failed for {namespace}: {err}");
            }
        }
        Err(err) => {
            eprintln!("[media-shack] cache (clear_namespace_index): db lock failed for {namespace}: {err}");
        }
    }
}

fn walk_dir_stats(dir: &Path) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut files = 0usize;
    walk_dir_stats_inner(dir, &mut bytes, &mut files);
    (bytes, files)
}

fn walk_dir_stats_inner(dir: &Path, bytes: &mut u64, files: &mut usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_dir_stats_inner(&path, bytes, files);
        } else if let Ok(meta) = entry.metadata() {
            *bytes = bytes.saturating_add(meta.len());
            *files += 1;
        }
    }
}

fn clear_dir_contents(dir: &Path) -> (u64, usize) {
    if !dir.exists() {
        return (0, 0);
    }
    let (bytes, files) = walk_dir_stats(dir);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let _ = remove_dir_all_if_exists_logged(&p, "clear_dir_contents");
        } else {
            let _ = remove_file_if_exists_logged(&p, "clear_dir_contents");
        }
    }
    (bytes, files)
}

fn legacy_gpui_preview_cache_dir() -> PathBuf {
    std::env::temp_dir().join("media_shack_gpui_preview")
}

fn previews_root(db: &Database) -> PathBuf {
    db.app_data_dir.join("previews")
}

pub fn posters_dir(db: &Database) -> PathBuf {
    previews_root(db).join("posters")
}

pub fn inline_previews_dir(db: &Database) -> PathBuf {
    previews_root(db).join("inline_cache")
}

fn updates_dir(db: &Database) -> PathBuf {
    db.app_data_dir.join("updates")
}

fn is_pinned_updater_file(name: &str, pinned_paths: &[String]) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.contains("rollback")
        || lower.contains("pending")
        || lower.contains("staging")
        || lower.starts_with("staged")
        || lower.starts_with("backup-")
        || lower.starts_with("apply-update")
        || lower.starts_with("apply-portable-update")
        || lower.starts_with("admin-swap")
        || lower.starts_with("mnt-")
        || lower == "self-update.log"
        || lower.ends_with(".lock")
        || lower.ends_with(".part")
        || lower.ends_with(".backup")
        || lower.ends_with(".json")
    {
        return true;
    }
    pinned_paths.iter().any(|p| {
        Path::new(p)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case(name))
            .unwrap_or(false)
    })
}

fn clear_updates_dir_preserving_pinned(db: &Database) -> (u64, usize) {
    let dir = updates_dir(db);
    if !dir.exists() {
        return (0, 0);
    }
    let mut pinned_paths: Vec<String> = Vec::new();
    for key in [
        "pending_update_installer_path",
        "pending_update_path",
        "rollback_installer_path",
        "updater_pinned_file",
    ] {
        if let Ok(Some(val)) = db.get_setting::<String>(key) {
            if !val.trim().is_empty() {
                pinned_paths.push(val);
            }
        }
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (0, 0);
    };
    let mut freed = 0u64;
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if is_pinned_updater_file(&name, &pinned_paths) {
            continue;
        }
        if p.is_dir() {
            let (b, f) = walk_dir_stats(&p);
            if std::fs::remove_dir_all(&p).is_ok() {
                freed = freed.saturating_add(b);
                removed += f;
            }
        } else if let Ok(meta) = entry.metadata() {
            let sz = meta.len();
            if std::fs::remove_file(&p).is_ok() {
                freed = freed.saturating_add(sz);
                removed += 1;
            }
        }
    }
    (freed, removed)
}

fn storyboard_and_sample_stats(db: &Database) -> (u64, usize) {
    let root = previews_root(db);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return (0, 0);
    };
    let mut bytes = 0u64;
    let mut files = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "posters" || name_str == "inline_cache" {
            continue;
        }
        let p = entry.path();
        if p.is_dir() {
            let (b, f) = walk_dir_stats(&p);
            bytes = bytes.saturating_add(b);
            files += f;
        } else if let Ok(m) = entry.metadata() {
            bytes = bytes.saturating_add(m.len());
            files += 1;
        }
    }
    (bytes, files)
}

fn clear_storyboard_and_samples(db: &Database) -> (u64, usize) {
    let root = previews_root(db);
    let (bytes, files) = storyboard_and_sample_stats(db);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "posters" || name_str == "inline_cache" {
            continue;
        }
        let p = entry.path();
        if p.is_dir() {
            let _ = remove_dir_all_if_exists_logged(&p, "clear_storyboard_and_samples");
        } else {
            let _ = remove_file_if_exists_logged(&p, "clear_storyboard_and_samples");
        }
    }
    (bytes, files)
}

pub fn get_cache_overview(db: &Database) -> Result<CacheOverview, String> {
    let prefs = db.get_setting::<CachePreferences>(CACHE_PREFS_KEY)?.unwrap_or_default();

    let (p1_b, p1_f) = walk_dir_stats(&posters_dir(db));
    let (p2_b, p2_f) = walk_dir_stats(&legacy_gpui_preview_cache_dir());
    let poster_bytes = p1_b.saturating_add(p2_b);
    let poster_files = p1_f + p2_f;

    let (inline_bytes, inline_files) = walk_dir_stats(&inline_previews_dir(db));
    let (sb_bytes, sb_files) = storyboard_and_sample_stats(db);
    let (analysis_bytes, analysis_files) = walk_dir_stats(&analysis_cache_dir(db));
    let hash_stats = db.get_hash_cache_stats().unwrap_or_default();
    let (updates_bytes, updates_files) = walk_dir_stats(&updates_dir(db));

    let categories = vec![
        CacheCategoryStat {
            id: "posters".to_string(),
            label: "Video Poster Thumbnails".to_string(),
            description: "Compact JPEG poster frames for inline preview and background warming."
                .to_string(),
            enabled: Some(prefs.posters),
            bytes: poster_bytes,
            item_count: poster_files,
            item_unit: "files".to_string(),
        },
        CacheCategoryStat {
            id: "inline_previews".to_string(),
            label: "Inline Video Previews".to_string(),
            description: "Transcoded 480p web-playable MP4 previews for MKV, WMV, and non-native codecs."
                .to_string(),
            enabled: Some(prefs.inline_previews),
            bytes: inline_bytes,
            item_count: inline_files,
            item_unit: "files".to_string(),
        },
        CacheCategoryStat {
            id: "storyboards".to_string(),
            label: "Comparison & Sample Previews".to_string(),
            description: "Storyboard strips, frame-comparison JPEGs, repair contact sheets, and 15s sample clips."
                .to_string(),
            enabled: Some(prefs.storyboards),
            bytes: sb_bytes,
            item_count: sb_files,
            item_unit: "files".to_string(),
        },
        CacheCategoryStat {
            id: "analysis_frames".to_string(),
            label: "Analysis Frames".to_string(),
            description: "Sampled frames used by library thumbnails, OCR, and semantic search (saved face crops are kept separately)."
                .to_string(),
            enabled: Some(prefs.analysis_frames),
            bytes: analysis_bytes,
            item_count: analysis_files,
            item_unit: "files".to_string(),
        },
        CacheCategoryStat {
            id: "file_hashes".to_string(),
            label: "File & Perceptual Hash Cache".to_string(),
            description: "Cached BLAKE3, SHA-256, and perceptual frame hashes in SQLite for faster duplicate scans."
                .to_string(),
            enabled: Some(prefs.file_hashes),
            bytes: hash_stats.cache_bytes_estimate,
            item_count: hash_stats.entry_count,
            item_unit: "entries".to_string(),
        },
        CacheCategoryStat {
            id: "updates".to_string(),
            label: "Downloaded Updates".to_string(),
            description: "Downloaded desktop release installers stored locally after update checks."
                .to_string(),
            enabled: None,
            bytes: updates_bytes,
            item_count: updates_files,
            item_unit: "files".to_string(),
        },
    ];

    let total_bytes = categories.iter().map(|c| c.bytes).sum();
    let total_items = categories.iter().map(|c| c.item_count).sum();

    Ok(CacheOverview {
        preferences: prefs,
        categories,
        total_bytes,
        total_items,
    })
}

pub fn clear_cache_category(db: &Database, category_id: &str) -> Result<CacheClearResult, String> {
    let (freed_bytes, removed_items) = match category_id {
        "posters" => {
            clear_namespace_index(db, "posters");
            clear_namespace_index(db, "posters_enc");
            let (b1, f1) = clear_dir_contents(&posters_dir(db));
            let (b2, f2) = clear_dir_contents(&legacy_gpui_preview_cache_dir());
            (b1.saturating_add(b2), f1 + f2)
        }
        "inline_previews" => {
            clear_namespace_index(db, "inline_previews");
            clear_dir_contents(&inline_previews_dir(db))
        }
        "storyboards" => {
            clear_namespace_index(db, "storyboards");
            clear_namespace_index(db, "storyboards_enc");
            clear_storyboard_and_samples(db)
        }
        "analysis_frames" => {
            clear_namespace_index(db, "analysis_frames");
            clear_namespace_index(db, "analysis_frames_enc");
            let (_, files) = walk_dir_stats(&analysis_cache_dir(db));
            let freed = clear_analysis_cache(db)?;
            (freed, files)
        }
        "file_hashes" => {
            let removed = db.clear_hash_cache()?;
            (0, removed)
        }
        "updates" => {
            clear_namespace_index(db, "updates");
            clear_updates_dir_preserving_pinned(db)
        }
        other => return Err(format!("Unknown cache category: {other}")),
    };

    let overview = get_cache_overview(db)?;
    Ok(CacheClearResult {
        category_id: category_id.to_string(),
        freed_bytes,
        removed_items,
        overview,
    })
}

pub fn clear_all_caches(db: &Database) -> Result<CacheClearResult, String> {
    let mut total_freed = 0u64;
    let mut total_removed = 0usize;
    for cat in [
        "posters",
        "inline_previews",
        "storyboards",
        "analysis_frames",
        "file_hashes",
        "updates",
    ] {
        let res = clear_cache_category(db, cat)?;
        total_freed = total_freed.saturating_add(res.freed_bytes);
        total_removed += res.removed_items;
    }
    let overview = get_cache_overview(db)?;
    Ok(CacheClearResult {
        category_id: "all".to_string(),
        freed_bytes: total_freed,
        removed_items: total_removed,
        overview,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_db() -> (Database, PathBuf) {
        let dir = std::env::temp_dir().join(format!("media_shack_cache_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        (db, dir)
    }

    #[test]
    fn preferences_default_and_roundtrip() {
        let (db, dir) = temp_db();
        let def = get_cache_preferences(&db);
        assert!(
            def.posters
                && def.inline_previews
                && def.storyboards
                && def.analysis_frames
                && def.file_hashes
                && !def.encrypt_image_caches
        );

        let updated = CachePreferences {
            posters: false,
            inline_previews: true,
            storyboards: false,
            analysis_frames: true,
            file_hashes: false,
            encrypt_image_caches: true,
        };
        save_cache_preferences(&db, &updated).unwrap();
        assert_eq!(get_cache_preferences(&db), updated);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overview_and_category_clear() {
        let (db, dir) = temp_db();
        let p_dir = posters_dir(&db);
        let i_dir = inline_previews_dir(&db);
        let s_dir = previews_root(&db).join("storyboards");
        let u_dir = updates_dir(&db);
        std::fs::create_dir_all(&p_dir).unwrap();
        std::fs::create_dir_all(&i_dir).unwrap();
        std::fs::create_dir_all(&s_dir).unwrap();
        std::fs::create_dir_all(&u_dir).unwrap();

        std::fs::write(p_dir.join("p1.jpg"), vec![1u8; 100]).unwrap();
        std::fs::write(i_dir.join("v1.mp4"), vec![2u8; 250]).unwrap();
        std::fs::write(s_dir.join("s1.jpg"), vec![3u8; 150]).unwrap();
        std::fs::write(u_dir.join("app.dmg"), vec![4u8; 400]).unwrap();
        db.upsert_cached_file_hash("/tmp/a.mp4", 10, 20, "abc", None, None)
            .unwrap();

        let ov = get_cache_overview(&db).unwrap();
        let inline_cat = ov
            .categories
            .iter()
            .find(|c| c.id == "inline_previews")
            .unwrap();
        assert_eq!(inline_cat.bytes, 250);
        assert_eq!(inline_cat.item_count, 1);

        let cleared = clear_cache_category(&db, "inline_previews").unwrap();
        assert_eq!(cleared.freed_bytes, 250);
        assert_eq!(cleared.removed_items, 1);
        assert_eq!(
            cleared
                .overview
                .categories
                .iter()
                .find(|c| c.id == "inline_previews")
                .unwrap()
                .bytes,
            0
        );

        let all = clear_all_caches(&db).unwrap();
        assert!(all.freed_bytes >= 100 + 150 + 400);
        assert_eq!(
            all.overview
                .categories
                .iter()
                .find(|c| c.id == "file_hashes")
                .unwrap()
                .item_count,
            0
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blake3_keys_and_owner_purge_work() {
        let (db, dir) = temp_db();
        let k1 = cache_key_hex(&["/movies/a.mp4", "1024", "v1"]);
        let k2 = cache_key_hex(&["/movies/a.mp4", "1024", "v1"]);
        let k3 = cache_key_hex(&["/movies/b.mp4", "1024", "v1"]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
        assert_eq!(k1.len(), 24);

        let p_dir = posters_dir(&db);
        std::fs::create_dir_all(&p_dir).unwrap();
        let f1 = p_dir.join(format!("poster_{k1}.jpg"));
        let f2 = p_dir.join(format!("poster_{k3}.jpg"));
        std::fs::write(&f1, vec![7u8; 120]).unwrap();
        std::fs::write(&f2, vec![8u8; 200]).unwrap();

        register_cache_entry(&db, &k1, "posters", &f1, Some("job"), Some("job-1"), 120);
        register_cache_entry(&db, &k3, "posters", &f2, Some("job"), Some("job-2"), 200);

        let removed = purge_owner(&db, "job", "job-1");
        assert_eq!(removed, 1);
        assert!(!f1.exists());
        assert!(f2.exists());

        let freed = evict_namespace_lru(&db, "posters", 100, None);
        assert_eq!(freed, 200);
        assert!(!f2.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shared_cache_entry_survives_first_owner_purge_and_deletes_on_last_owner() {
        let (db, dir) = temp_db();
        let p_dir = posters_dir(&db);
        std::fs::create_dir_all(&p_dir).unwrap();
        let k = cache_key_hex(&["/movies/shared.mp4", "4096", "v1"]);
        let file_path = p_dir.join(format!("poster_{k}.jpg"));
        std::fs::write(&file_path, vec![9u8; 256]).unwrap();

        register_cache_entry(
            &db,
            &k,
            "posters",
            &file_path,
            Some("job"),
            Some("job-a"),
            256,
        );
        register_cache_entry(
            &db,
            &k,
            "posters",
            &file_path,
            Some("job"),
            Some("job-b"),
            256,
        );

        // Purging the first owner must preserve the shared cached file for the second owner
        let removed_first = purge_owner(&db, "job", "job-a");
        assert_eq!(removed_first, 0);
        assert!(file_path.exists());

        // Purging the last remaining owner must remove the file
        let removed_second = purge_owner(&db, "job", "job-b");
        assert_eq!(removed_second, 1);
        assert!(!file_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_updates_preserves_pinned_installer_and_rollback_files() {
        let (db, dir) = temp_db();
        let u_dir = updates_dir(&db);
        std::fs::create_dir_all(&u_dir).unwrap();

        let old_installer = u_dir.join("MediaShack-0.3.10.dmg");
        let rollback_file = u_dir.join("MediaShack-rollback.dmg");
        let pinned_file = u_dir.join("MediaShack-0.3.97.dmg");
        let part_file = u_dir.join("MediaShack-0.3.98.dmg.part");
        let staged_dir = u_dir.join("staged-app");
        let backup_app = u_dir.join("backup-12345.app");
        let apply_script = u_dir.join("apply-update-12345.sh");
        let admin_script = u_dir.join("admin-swap-12345.sh");
        std::fs::create_dir_all(&staged_dir).unwrap();
        std::fs::create_dir_all(&backup_app).unwrap();
        std::fs::write(&old_installer, vec![1u8; 300]).unwrap();
        std::fs::write(&rollback_file, vec![2u8; 500]).unwrap();
        std::fs::write(&pinned_file, vec![3u8; 700]).unwrap();
        std::fs::write(&part_file, vec![4u8; 100]).unwrap();
        std::fs::write(&apply_script, b"#!/bin/sh\n").unwrap();
        std::fs::write(&admin_script, b"#!/bin/sh\n").unwrap();
        db.set_setting(
            "pending_update_installer_path",
            &pinned_file.to_string_lossy().to_string(),
        )
        .unwrap();

        let cleared = clear_cache_category(&db, "updates").unwrap();
        assert_eq!(cleared.removed_items, 1);
        assert_eq!(cleared.freed_bytes, 300);
        assert!(!old_installer.exists());
        assert!(rollback_file.exists());
        assert!(pinned_file.exists());
        assert!(part_file.exists());
        assert!(staged_dir.exists());
        assert!(backup_app.exists());
        assert!(apply_script.exists());
        assert!(admin_script.exists());

        // Clear All Caches must also keep all pinned updater files intact
        let _ = clear_all_caches(&db).unwrap();
        assert!(pinned_file.exists());
        assert!(backup_app.exists());
        assert!(apply_script.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
