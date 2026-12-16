#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use crate::catalog::{
    normalize_display_path, query_catalog, refresh_fts_for_asset, to_long_fs_path, CatalogEntry,
    CatalogFilter, CatalogPage,
};
use crate::db::{Database, FileOpJournalRecord};
use crate::models::{
    JobStatus, MoveByTagItem, MoveByTagResult, TabFaceGroupView, TabOrganizeOverview,
};
use crate::planner::{build_track_plan, sanitize_path_segment};
use crate::platform::{
    capture_file_identity, capture_file_identity_with_blake3, disk_space_for_path,
    move_to_recoverable_trash_verified, publish_staged_file, PublishOutcome,
};

fn refresh_fts_logged(db: &Database, asset_id: &str) {
    if let Err(err) = refresh_fts_for_asset(db, asset_id) {
        eprintln!("[media-shack] organize: refresh_fts_for_asset({asset_id}) failed: {err}");
    }
}

#[allow(clippy::too_many_arguments)]
fn update_journal_phase_logged(
    db: &Database,
    op_id: &str,
    item_idx: usize,
    phase: &str,
    staging_path: Option<&str>,
    dst_file_id: Option<&str>,
    blake3_hash: Option<&str>,
    error_message: Option<&str>,
) {
    if let Err(err) = db.update_file_op_journal_phase(
        op_id,
        item_idx,
        phase,
        staging_path,
        dst_file_id,
        blake3_hash,
        error_message,
    ) {
        eprintln!(
            "[media-shack] organize: update_file_op_journal_phase({op_id}[{item_idx}] -> {phase}) failed: {err}"
        );
    }
}
use chrono::Utc;
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagRecord {
    pub id: String,
    pub name: String,
    pub namespace: Option<String>,
    pub leaf_name: String,
    pub color: Option<String>,
    pub aliases: Vec<String>,
    pub usage_count: usize,
    pub manual_count: usize,
    pub ai_count: usize,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionRecord {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub filter: CatalogFilter,
    pub is_builtin: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RenameOptions {
    pub template: String,
    pub find_text: Option<String>,
    pub replace_text: Option<String>,
    pub use_regex: bool,
    pub case_mode: Option<String>, // "preserve" | "lower" | "upper" | "title"
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub remove_text: Option<String>,
    pub normalize_unicode: bool,
    pub start_index: Option<usize>,
    pub index_pad: Option<usize>,
    pub multi_value_policy: Option<String>, // "first" | "join"
    pub dest_dir_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileOpPreviewItem {
    pub file_key: String,
    pub asset_id: String,
    pub old_path: String,
    pub new_path: String,
    pub op_kind: String, // "rename" | "move" | "copy" | "move_rename"
    pub cross_volume: bool,
    pub collision: bool,
    pub validation_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileOpPreviewResult {
    #[serde(default)]
    pub plan_id: Option<String>,
    pub items: Vec<FileOpPreviewItem>,
    pub valid_count: usize,
    pub error_count: usize,
    pub collision_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntry {
    pub file_key: String,
    pub op_kind: String,
    pub from_path: String,
    pub to_path: String,
    pub blake3_hash: Option<String>,
    pub cross_volume: bool,
    #[serde(default)]
    pub src_volume_id: Option<String>,
    #[serde(default)]
    pub src_file_id: Option<String>,
    #[serde(default)]
    pub dst_file_id: Option<String>,
    #[serde(default)]
    pub dst_volume_id: Option<String>,
    #[serde(default)]
    pub undo_move_pending: bool,
    #[serde(default)]
    pub status_note: Option<String>,
    #[serde(default)]
    pub undone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationHistoryRecord {
    pub id: String,
    pub op_type: String,
    pub summary: String,
    pub entries: Vec<JournalEntry>,
    pub state: String,
    pub created_at: i64,
    pub undone_at: Option<i64>,
}

/// A history row must not ship every file path and hash across IPC or
/// deserialize the entire journal to find a single operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationHistorySummary {
    pub id: String,
    pub op_type: String,
    pub summary: String,
    pub entry_count: usize,
    pub pending_count: usize,
    pub state: String,
    pub created_at: i64,
    pub undone_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchOpExecResult {
    pub operation_id: String,
    pub succeeded: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

pub fn parse_tag_parts(raw: &str) -> (String, Option<String>, String) {
    let trimmed = raw.trim();
    if let Some((ns, leaf)) = trimmed.split_once(':') {
        let ns_clean = ns.trim().to_string();
        let leaf_clean = leaf.trim().to_string();
        if !ns_clean.is_empty() && !leaf_clean.is_empty() {
            return (
                format!("{ns_clean}:{leaf_clean}"),
                Some(ns_clean),
                leaf_clean,
            );
        }
    }
    (trimmed.to_string(), None, trimmed.to_string())
}

pub fn normalize_tag_name(name: &str) -> String {
    parse_tag_parts(name).0
}

pub fn ensure_tag(db: &Database, name: &str) -> Result<String, String> {
    Ok(create_or_get_tag(db, name, None)?.id)
}

pub fn create_or_get_tag(
    db: &Database,
    name: &str,
    color: Option<&str>,
) -> Result<TagRecord, String> {
    let id = {
        let conn = db.lock_conn()?;
        create_or_get_tag_id_locked(&conn, name, color)?
    };
    list_tags(db)?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| "Failed to read created tag".to_string())
}

pub(crate) fn create_or_get_tag_id_locked(
    conn: &rusqlite::Connection,
    name: &str,
    color: Option<&str>,
) -> Result<String, String> {
    let (norm_name, namespace, leaf_name) = parse_tag_parts(name);
    if norm_name.is_empty() {
        return Err("Tag name cannot be empty.".to_string());
    }
    let now = Utc::now().timestamp();

    // Check exact tag or alias match
    let existing_id: Option<String> = conn
        .query_row(
            "SELECT id FROM tags WHERE LOWER(name) = LOWER(?1)",
            params![norm_name],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let id = if let Some(eid) = existing_id {
        if let Some(c) = color {
            conn.execute("UPDATE tags SET color = ?1 WHERE id = ?2", params![c, eid])
                .map_err(|e| e.to_string())?;
        }
        eid
    } else {
        // Also resolve alias if a tag already owns this alias
        let mut stmt = conn
            .prepare("SELECT id, aliases_json FROM tags")
            .map_err(|e| e.to_string())?;
        let mut alias_hit: Option<String> = None;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let row = row.map_err(|e| e.to_string())?;
            let aliases: Vec<String> = serde_json::from_str(&row.1).unwrap_or_default();
            if aliases.iter().any(|a| a.eq_ignore_ascii_case(&norm_name)) {
                alias_hit = Some(row.0);
                break;
            }
        }
        drop(stmt);

        if let Some(hit) = alias_hit {
            hit
        } else {
            let nid = Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO tags (id, name, namespace, leaf_name, color, aliases_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, '[]', ?6)",
                params![nid, norm_name, namespace, leaf_name, color, now],
            )
            .map_err(|e| e.to_string())?;
            nid
        }
    };
    Ok(id)
}

pub fn list_tags(db: &Database) -> Result<Vec<TagRecord>, String> {
    let conn = db.lock_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT t.id, t.name, t.namespace, t.leaf_name, t.color, t.aliases_json, t.created_at,
                    COALESCE(SUM(CASE WHEN mt.status = 'active' THEN 1 ELSE 0 END), 0) AS active_cnt,
                    COALESCE(SUM(CASE WHEN mt.status = 'active' AND mt.source = 'manual' THEN 1 ELSE 0 END), 0) AS manual_cnt,
                    COALESCE(SUM(CASE WHEN mt.status = 'active' AND mt.source = 'ai_suggested' THEN 1 ELSE 0 END), 0) AS ai_cnt
             FROM tags t
             LEFT JOIN media_tags mt ON mt.tag_id = t.id
             GROUP BY t.id
             ORDER BY active_cnt DESC, t.name ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let aliases_s: String = r.get(5)?;
            Ok(TagRecord {
                id: r.get(0)?,
                name: r.get(1)?,
                namespace: r.get(2)?,
                leaf_name: r.get(3)?,
                color: r.get(4)?,
                aliases: serde_json::from_str(&aliases_s).unwrap_or_default(),
                created_at: r.get(6)?,
                usage_count: r.get::<_, i64>(7)?.max(0) as usize,
                manual_count: r.get::<_, i64>(8)?.max(0) as usize,
                ai_count: r.get::<_, i64>(9)?.max(0) as usize,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn suggest_tags(db: &Database, prefix: &str) -> Result<Vec<TagRecord>, String> {
    let p = prefix.trim().to_ascii_lowercase();
    let all = list_tags(db)?;
    if p.is_empty() {
        return Ok(all.into_iter().take(25).collect());
    }
    Ok(all
        .into_iter()
        .filter(|t| {
            t.name.to_ascii_lowercase().contains(&p)
                || t.aliases
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(&p))
        })
        .take(25)
        .collect())
}

pub fn add_tag_alias(db: &Database, tag_id: &str, alias: &str) -> Result<(), String> {
    let clean = alias.trim();
    if clean.is_empty() {
        return Err("Alias cannot be empty.".to_string());
    }
    let conn = db.lock_conn()?;
    let raw: String = conn
        .query_row(
            "SELECT aliases_json FROM tags WHERE id = ?1",
            params![tag_id],
            |r| r.get(0),
        )
        .map_err(|e| format!("Tag not found: {e}"))?;
    let mut aliases: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
    if !aliases.iter().any(|a| a.eq_ignore_ascii_case(clean)) {
        aliases.push(clean.to_string());
    }
    let updated = serde_json::to_string(&aliases).map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE tags SET aliases_json = ?1 WHERE id = ?2",
        params![updated, tag_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn merge_tags(
    db: &Database,
    source_tag_id: &str,
    target_tag_id: &str,
) -> Result<usize, String> {
    if source_tag_id == target_tag_id {
        return Err("Source and target tags must be different.".to_string());
    }
    let affected_assets: Vec<String>;
    {
        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let src_name: String = tx
            .query_row(
                "SELECT name FROM tags WHERE id = ?1",
                params![source_tag_id],
                |r| r.get(0),
            )
            .map_err(|e| format!("Source tag not found: {e}"))?;
        let tgt_aliases_s: String = tx
            .query_row(
                "SELECT aliases_json FROM tags WHERE id = ?1",
                params![target_tag_id],
                |r| r.get(0),
            )
            .map_err(|e| format!("Target tag not found: {e}"))?;

        let mut stmt = tx
            .prepare("SELECT asset_id FROM media_tags WHERE tag_id = ?1")
            .map_err(|e| e.to_string())?;
        affected_assets = stmt
            .query_map(params![source_tag_id], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        drop(stmt);

        tx.execute(
            "INSERT OR IGNORE INTO media_tags (asset_id, tag_id, source, confidence, status, created_at, updated_at)
             SELECT asset_id, ?1, source, confidence, status, created_at, updated_at
             FROM media_tags WHERE tag_id = ?2",
            params![target_tag_id, source_tag_id],
        )
        .map_err(|e| e.to_string())?;

        let mut aliases: Vec<String> = serde_json::from_str(&tgt_aliases_s).unwrap_or_default();
        if !aliases.iter().any(|a| a.eq_ignore_ascii_case(&src_name)) {
            aliases.push(src_name);
        }
        let aliases_json = serde_json::to_string(&aliases).map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE tags SET aliases_json = ?1 WHERE id = ?2",
            params![aliases_json, target_tag_id],
        )
        .map_err(|e| e.to_string())?;

        tx.execute("DELETE FROM tags WHERE id = ?1", params![source_tag_id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
    }

    for aid in &affected_assets {
        refresh_fts_logged(db, aid);
    }
    Ok(affected_assets.len())
}

/// Assign tag to multiple assets.
/// Enforces manual override precedence: automated (`ai_suggested` / `imported`) assignments
/// never overwrite an existing `manual` tag or resurrect a user-`rejected` tag.
/// Returns false when an earlier manual correction or rejection takes precedence.
pub(crate) fn assign_tag_tx(
    tx: &rusqlite::Transaction<'_>,
    aid: &str,
    tid: &str,
    source: &str,
    confidence: f64,
    now: i64,
) -> Result<bool, String> {
    let existing: Option<(String, String)> = tx
        .query_row(
            "SELECT source, status FROM media_tags WHERE asset_id = ?1 AND tag_id = ?2",
            params![aid, tid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    if let Some((cur_src, cur_status)) = existing {
        if source != "manual" && (cur_src == "manual" || cur_status == "rejected") {
            // Manual user corrections take precedence over later automated analysis
            return Ok(false);
        }
    }

    tx.execute(
                    "INSERT INTO media_tags (asset_id, tag_id, source, confidence, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 'active', ?5, ?5)
                     ON CONFLICT(asset_id, tag_id) DO UPDATE SET
                        source = excluded.source,
                        confidence = excluded.confidence,
                        status = 'active',
                        updated_at = excluded.updated_at",
                    params![aid, tid, source, confidence, now],
                )
                .map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn assign_tags_bulk(
    db: &Database,
    asset_ids: &[String],
    tag_names: &[String],
    source: &str,
    confidence: f64,
) -> Result<usize, String> {
    let mut tag_ids = Vec::new();
    for name in tag_names {
        if name.trim().is_empty() {
            continue;
        }
        let tr = create_or_get_tag(db, name, None)?;
        tag_ids.push(tr.id);
    }
    if tag_ids.is_empty() || asset_ids.is_empty() {
        return Ok(0);
    }

    let now = Utc::now().timestamp();
    let mut assigned = 0usize;
    {
        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for aid in asset_ids {
            for tid in &tag_ids {
                if assign_tag_tx(&tx, aid, tid, source, confidence, now)? {
                    assigned += 1;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }

    for aid in asset_ids {
        refresh_fts_logged(db, aid);
    }
    Ok(assigned)
}

pub fn remove_tags_bulk(
    db: &Database,
    asset_ids: &[String],
    tag_ids: &[String],
    mark_rejected: bool,
) -> Result<usize, String> {
    if asset_ids.is_empty() || tag_ids.is_empty() {
        return Ok(0);
    }
    let now = Utc::now().timestamp();
    let mut removed = 0usize;
    {
        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for aid in asset_ids {
            for tid in tag_ids {
                let changed = if mark_rejected {
                    tx.execute(
                        "UPDATE media_tags SET status = 'rejected', source = 'manual', updated_at = ?1
                         WHERE asset_id = ?2 AND tag_id = ?3",
                        params![now, aid, tid],
                    )
                    .map_err(|e| e.to_string())?
                } else {
                    tx.execute(
                        "DELETE FROM media_tags WHERE asset_id = ?1 AND tag_id = ?2",
                        params![aid, tid],
                    )
                    .map_err(|e| e.to_string())?
                };
                removed += changed;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    for aid in asset_ids {
        refresh_fts_logged(db, aid);
    }
    Ok(removed)
}

pub fn seed_builtin_collections(db: &Database) -> Result<(), String> {
    let builtins: Vec<(&str, &str, CatalogFilter)> = vec![
        (
            "All VR180 / VR360 Videos",
            "Stereoscopic and spherical VR footage",
            CatalogFilter {
                vr_only: true,
                ..Default::default()
            },
        ),
        (
            "Videos Larger Than 5 GB",
            "Large media candidates for archival compression",
            CatalogFilter {
                media_type: Some("video".to_string()),
                min_size_bytes: Some(5 * 1024 * 1024 * 1024),
                ..Default::default()
            },
        ),
        (
            "H.264 Awaiting Archival",
            "H.264 videos ready to queue for HEVC/AV1 archival",
            CatalogFilter {
                media_type: Some("video".to_string()),
                codec: Some("h264".to_string()),
                ..Default::default()
            },
        ),
        (
            "Videos With Watermarks",
            "Media containing detected persistent watermarks",
            CatalogFilter {
                only_watermarked: true,
                ..Default::default()
            },
        ),
        (
            "Untagged Media",
            "Cataloged items without active tags",
            CatalogFilter {
                only_untagged: true,
                ..Default::default()
            },
        ),
        (
            "Suspected Duplicates",
            "Files belonging to exact, equivalent, or perceptual duplicate groups",
            CatalogFilter {
                only_duplicates: true,
                ..Default::default()
            },
        ),
        (
            "Corrupted / Needs Repair",
            "Media with failed structural or decoding integrity checks",
            CatalogFilter {
                integrity_status: Some("corrupted".to_string()),
                ..Default::default()
            },
        ),
    ];

    let conn = db.lock_conn()?;
    let now = Utc::now().timestamp();
    for (name, desc, filter) in builtins {
        let qjson = serde_json::to_string(&filter).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO collections (id, name, description, query_json, is_builtin, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?5)",
            params![Uuid::new_v4().to_string(), name, desc, qjson, now],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn save_collection(
    db: &Database,
    id: Option<&str>,
    name: &str,
    description: Option<&str>,
    filter: &CatalogFilter,
) -> Result<CollectionRecord, String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("Collection name cannot be empty.".to_string());
    }
    let cid = id
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let now = Utc::now().timestamp();
    let qjson = serde_json::to_string(filter).map_err(|e| e.to_string())?;
    let conn = db.lock_conn()?;
    conn.execute(
        "INSERT INTO collections (id, name, description, query_json, is_builtin, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 0, ?5, ?5)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            description = excluded.description,
            query_json = excluded.query_json,
            updated_at = excluded.updated_at",
        params![cid, clean, description, qjson, now],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    list_collections(db)?
        .into_iter()
        .find(|c| c.id == cid)
        .ok_or_else(|| "Failed to load saved collection".to_string())
}

pub fn list_collections(db: &Database) -> Result<Vec<CollectionRecord>, String> {
    seed_builtin_collections(db)?;
    let conn = db.lock_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT id, name, description, query_json, is_builtin, created_at, updated_at
             FROM collections ORDER BY is_builtin DESC, name ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let qjson: String = r.get(3)?;
            Ok(CollectionRecord {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                filter: serde_json::from_str(&qjson).unwrap_or_default(),
                is_builtin: r.get::<_, i64>(4)? != 0,
                created_at: r.get(5)?,
                updated_at: r.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn delete_collection(db: &Database, id: &str) -> Result<(), String> {
    let conn = db.lock_conn()?;
    conn.execute(
        "DELETE FROM collections WHERE id = ?1 AND is_builtin = 0",
        params![id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn evaluate_collection(db: &Database, collection_id: &str) -> Result<CatalogPage, String> {
    let col = list_collections(db)?
        .into_iter()
        .find(|c| c.id == collection_id)
        .ok_or_else(|| "Collection not found".to_string())?;
    query_catalog(db, &col.filter)
}

fn load_entries_for_file_keys(
    db: &Database,
    file_keys: &[String],
) -> Result<Vec<CatalogEntry>, String> {
    let loaded = crate::catalog::load_entries_by_file_keys(db, file_keys)?;
    let mut map: HashMap<String, CatalogEntry> = loaded
        .into_iter()
        .map(|e| (e.file_key.clone(), e))
        .collect();
    let mut ordered = Vec::new();
    for fk in file_keys {
        if let Some(entry) = map.remove(fk) {
            ordered.push(entry);
        }
    }
    Ok(ordered)
}

fn render_template_for_entry(
    template: &str,
    entry: &CatalogEntry,
    index_val: usize,
    pad_width: usize,
    multi_policy: &str,
    sanitize_segments: bool,
) -> String {
    let orig_stem = Path::new(&entry.filename)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| entry.filename.clone());
    let title = entry
        .title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| orig_stem.clone());
    let creator = entry
        .creator
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            entry
                .tags
                .iter()
                .find(|t| t.namespace.as_deref() == Some("creator"))
                .map(|t| {
                    t.name
                        .split_once(':')
                        .map(|(_, l)| l.to_string())
                        .unwrap_or_else(|| t.name.clone())
                })
        })
        .unwrap_or_else(|| "Unknown".to_string());

    let date = entry
        .recorded_at
        .as_deref()
        .and_then(|s| s.get(0..10))
        .map(|s| s.replace(':', "-"))
        .unwrap_or_else(|| {
            chrono::DateTime::from_timestamp(entry.mtime_ns / 1_000_000_000, 0)
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "0000-00-00".to_string())
        });
    let year = date.get(0..4).unwrap_or("0000").to_string();
    let parent = Path::new(&entry.parent_dir)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "root".to_string());
    let resolution = match (entry.width, entry.height) {
        (Some(w), Some(h)) => format!("{w}x{h}"),
        _ => "unknown".to_string(),
    };
    let codec = entry
        .video_codec
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let duration = entry
        .duration_secs
        .map(|d| format!("{}s", d.round() as u64))
        .unwrap_or_else(|| "0s".to_string());
    let idx_str = if pad_width > 0 {
        format!("{:0width$}", index_val, width = pad_width)
    } else {
        index_val.to_string()
    };

    let active_tag_names: Vec<String> = entry
        .tags
        .iter()
        .filter(|t| t.status == "active")
        .map(|t| t.name.clone())
        .collect();
    let tags_val = if active_tag_names.is_empty() {
        "untagged".to_string()
    } else if multi_policy == "join" {
        active_tag_names.join("_")
    } else {
        active_tag_names[0].clone()
    };

    let clean = |val: String| -> String {
        if sanitize_segments {
            sanitize_path_segment(&val)
        } else {
            val
        }
    };

    let mut out = template.to_string();
    let pairs = [
        ("{filename}", clean(orig_stem)),
        ("{title}", clean(title)),
        ("{creator}", clean(creator)),
        ("{date}", clean(date)),
        ("{year}", clean(year)),
        ("{parent}", clean(parent)),
        ("{resolution}", clean(resolution)),
        ("{codec}", clean(codec)),
        ("{duration}", clean(duration)),
        ("{index}", idx_str),
        ("{tags}", clean(tags_val)),
        ("{extension}", entry.extension.clone()),
    ];
    for (k, v) in pairs {
        out = out.replace(k, &v);
    }
    out
}

fn apply_rename_transforms(stem: &str, opts: &RenameOptions) -> Result<String, String> {
    let mut s = stem.to_string();
    if let Some(ref rem) = opts.remove_text {
        if !rem.is_empty() {
            s = s.replace(rem, "");
        }
    }
    if let Some(ref find) = opts.find_text {
        if !find.is_empty() {
            let rep = opts.replace_text.as_deref().unwrap_or("");
            if opts.use_regex {
                let re = Regex::new(find).map_err(|e| format!("Invalid regex: {e}"))?;
                s = re.replace_all(&s, rep).to_string();
            } else {
                s = s.replace(find, rep);
            }
        }
    }
    if let Some(ref pfx) = opts.prefix {
        s = format!("{pfx}{s}");
    }
    if let Some(ref sfx) = opts.suffix {
        s = format!("{s}{sfx}");
    }
    match opts.case_mode.as_deref() {
        Some("lower") => s = s.to_lowercase(),
        Some("upper") => s = s.to_uppercase(),
        Some("title") => {
            s = s
                .split_whitespace()
                .map(|w| {
                    let mut chars = w.chars();
                    match chars.next() {
                        Some(first) => {
                            first.to_uppercase().collect::<String>()
                                + &chars.as_str().to_lowercase()
                        }
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
        }
        _ => {}
    }
    if opts.normalize_unicode {
        // Normalize common compatibility whitespace/punctuation cleanly
        s = s
            .replace('\u{3000}', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    Ok(s)
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    RESERVED.contains(&stem.trim().to_ascii_uppercase().as_str())
}

fn validate_target_path(path: &Path) -> Option<String> {
    validate_target_path_for_os(path, cfg!(target_os = "windows"))
}

fn validate_target_path_for_os(path: &Path, is_windows: bool) -> Option<String> {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Some("Path traversal ('..') is not allowed.".to_string());
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.trim().is_empty() || name == "." || name == ".." {
        return Some("Resulting filename is empty.".to_string());
    }
    if name.contains('\0') {
        return Some("Filename contains invalid NUL character.".to_string());
    }
    if is_windows {
        if name.ends_with(' ') || name.ends_with('.') {
            return Some("Filename cannot end with a space or dot on Windows.".to_string());
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if is_windows_reserved_stem(stem) {
            return Some(format!(
                "Reserved Windows device name: {}",
                stem.trim().to_ascii_uppercase()
            ));
        }
        if name
            .chars()
            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        {
            return Some("Filename contains invalid Windows characters.".to_string());
        }
        if normalize_display_path(path).len() > 255 {
            return Some("Path exceeds 255 characters.".to_string());
        }
    } else {
        if name.contains('/') {
            return Some("Filename cannot contain '/'.".to_string());
        }
        if name.len() > 255 {
            return Some("Filename exceeds 255 bytes.".to_string());
        }
    }
    None
}

pub fn preview_batch_rename(
    db: &Database,
    file_keys: &[String],
    opts: &RenameOptions,
) -> Result<FileOpPreviewResult, String> {
    let entries = load_entries_for_file_keys(db, file_keys)?;
    let start_idx = opts.start_index.unwrap_or(1);
    let pad = opts.index_pad.unwrap_or(3);
    let multi = opts.multi_value_policy.as_deref().unwrap_or("first");
    let tmpl = if opts.template.trim().is_empty() {
        "{filename}.{extension}".to_string()
    } else {
        opts.template.clone()
    };

    let source_set: HashSet<String> = entries
        .iter()
        .map(|e| e.path.to_ascii_lowercase())
        .collect();
    let mut seen_targets: HashMap<String, usize> = HashMap::new();
    let mut items = Vec::with_capacity(entries.len());

    for (i, entry) in entries.iter().enumerate() {
        let rendered = render_template_for_entry(&tmpl, entry, start_idx + i, pad, multi, true);
        let p_rendered = Path::new(&rendered);
        let raw_stem = p_rendered
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(rendered.clone());
        let raw_ext = p_rendered
            .extension()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| entry.extension.clone());

        let transformed_stem = apply_rename_transforms(&raw_stem, opts)?;
        let reserved_err = if cfg!(target_os = "windows") && is_windows_reserved_stem(&transformed_stem) {
            Some(format!(
                "Reserved Windows device name: {}",
                transformed_stem.trim().to_ascii_uppercase()
            ))
        } else {
            None
        };
        let safe_stem = sanitize_path_segment(&transformed_stem);
        let new_filename = if raw_ext.is_empty() {
            safe_stem
        } else {
            format!("{safe_stem}.{raw_ext}")
        };
        let new_path = Path::new(&entry.parent_dir).join(&new_filename);
        let new_path_str = normalize_display_path(&new_path);
        let lower = new_path_str.to_ascii_lowercase();
        *seen_targets.entry(lower.clone()).or_insert(0) += 1;

        let mut validation_error = reserved_err.or_else(|| validate_target_path(&new_path));
        let mut collision = false;
        if new_path_str != entry.path {
            let exists_on_disk = to_long_fs_path(&new_path).exists();
            // Case-only rename on Windows (`a.mp4` -> `A.mp4`) or cycle (`A->B, B->A`) is safe if part of source_set
            if exists_on_disk && !source_set.contains(&lower) {
                collision = true;
                if validation_error.is_none() {
                    validation_error = Some("Destination file already exists on disk.".to_string());
                }
            }
        }

        items.push(FileOpPreviewItem {
            file_key: entry.file_key.clone(),
            asset_id: entry.asset_id.clone(),
            old_path: entry.path.clone(),
            new_path: new_path_str,
            op_kind: "rename".to_string(),
            cross_volume: false,
            collision,
            validation_error,
        });
    }

    for it in &mut items {
        let lower = it.new_path.to_ascii_lowercase();
        if seen_targets.get(&lower).copied().unwrap_or(0) > 1 {
            it.collision = true;
            if it.validation_error.is_none() {
                it.validation_error =
                    Some("Multiple items resolve to the same target filename.".to_string());
            }
        }
    }

    let valid_count = items
        .iter()
        .filter(|i| i.validation_error.is_none())
        .count();
    let collision_count = items.iter().filter(|i| i.collision).count();
    let error_count = items.len() - valid_count;
    let plan_id = save_batch_op_plan(db, "library_batch_op", None, &items).ok();
    Ok(FileOpPreviewResult {
        plan_id,
        items,
        valid_count,
        error_count,
        collision_count,
    })
}

pub fn preview_batch_move_or_copy(
    db: &Database,
    file_keys: &[String],
    dest_root: &Path,
    folder_template: Option<&str>,
    is_copy: bool,
    multi_value_policy: Option<&str>,
) -> Result<FileOpPreviewResult, String> {
    let entries = load_entries_for_file_keys(db, file_keys)?;
    let multi = multi_value_policy.unwrap_or("first");
    let dest_vol = disk_space_for_path(dest_root).ok().map(|v| v.volume_id);
    let mut seen_targets: HashMap<String, usize> = HashMap::new();
    let mut items = Vec::with_capacity(entries.len());

    for (i, entry) in entries.iter().enumerate() {
        let rel_str = match folder_template {
            Some(t) if !t.trim().is_empty() => {
                render_template_for_entry(t, entry, i + 1, 3, multi, false)
            }
            _ => entry.filename.clone(),
        };
        let mut target = dest_root.to_path_buf();
        for comp in Path::new(&rel_str).components() {
            if let std::path::Component::Normal(os) = comp {
                target.push(sanitize_path_segment(&os.to_string_lossy()));
            }
        }
        let target_str = normalize_display_path(&target);
        let lower = target_str.to_ascii_lowercase();
        *seen_targets.entry(lower.clone()).or_insert(0) += 1;

        let cross_volume = dest_vol
            .as_deref()
            .map(|dv| dv != entry.volume_id)
            .unwrap_or(true);
        let mut validation_error = validate_target_path(&target);
        let mut collision = false;
        if target_str != entry.path && path_exists_case_aware(&target) {
            collision = true;
            if validation_error.is_none() {
                validation_error = Some("Destination path already exists.".to_string());
            }
        }
        let op_kind = if is_copy {
            "copy".to_string()
        } else if folder_template.is_some() {
            "move_rename".to_string()
        } else {
            "move".to_string()
        };

        items.push(FileOpPreviewItem {
            file_key: entry.file_key.clone(),
            asset_id: entry.asset_id.clone(),
            old_path: entry.path.clone(),
            new_path: target_str,
            op_kind,
            cross_volume,
            collision,
            validation_error,
        });
    }

    for it in &mut items {
        let lower = it.new_path.to_ascii_lowercase();
        if seen_targets.get(&lower).copied().unwrap_or(0) > 1 {
            it.collision = true;
            if it.validation_error.is_none() {
                it.validation_error =
                    Some("Collision: multiple files target the same destination.".to_string());
            }
        }
    }

    let valid_count = items
        .iter()
        .filter(|i| i.validation_error.is_none())
        .count();
    let collision_count = items.iter().filter(|i| i.collision).count();
    let error_count = items.len() - valid_count;
    let plan_id = save_batch_op_plan(db, "library_batch_op", None, &items).ok();
    Ok(FileOpPreviewResult {
        plan_id,
        items,
        valid_count,
        error_count,
        collision_count,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PlannedBatchItemBound {
    pub item: FileOpPreviewItem,
    pub src_volume_id: String,
    pub src_file_id: String,
    pub src_size: u64,
    pub src_head_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReviewedBatchOpPlan {
    pub summary: Option<String>,
    pub bound_items: Vec<PlannedBatchItemBound>,
}

fn path_exists_case_aware(target: &Path) -> bool {
    let long_p = to_long_fs_path(target);
    if long_p.exists() {
        return true;
    }
    let Some(parent) = target.parent() else {
        return false;
    };
    let Some(name) = target.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !parent.exists() {
        return false;
    }
    let target_lower = name.to_ascii_lowercase();
    if let Ok(rd) = std::fs::read_dir(to_long_fs_path(parent)) {
        for ent in rd.flatten() {
            if ent.file_name().to_string_lossy().to_ascii_lowercase() == target_lower {
                return true;
            }
        }
    }
    false
}

fn save_batch_op_plan(
    db: &Database,
    kind: &str,
    queue_id: Option<&str>,
    items: &[FileOpPreviewItem],
) -> Result<String, String> {
    let mut bound_items = Vec::with_capacity(items.len());
    for it in items {
        let (vol, fid, sz, hh) = match capture_file_identity(Path::new(&it.old_path)) {
            Ok(fp) => (fp.volume_id, fp.file_id, fp.size_bytes, fp.head_hash),
            Err(_) => (String::new(), String::new(), 0, String::new()),
        };
        bound_items.push(PlannedBatchItemBound {
            item: it.clone(),
            src_volume_id: vol,
            src_file_id: fid,
            src_size: sz,
            src_head_hash: hh,
        });
    }
    let plan_id = Uuid::new_v4().to_string();
    let payload = ReviewedBatchOpPlan {
        summary: None,
        bound_items,
    };
    let json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    db.save_reviewed_plan(&plan_id, kind, queue_id, &json)?;
    Ok(plan_id)
}

fn blake3_file(path: &Path) -> Result<String, String> {
    let mut f = File::open(to_long_fs_path(path)).map_err(|e| format!("Open failed: {e}"))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("Read failed: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn copy_and_verify_blake3(
    src: &Path,
    dst: &Path,
    expected_fp: Option<&crate::models::SourceFingerprint>,
) -> Result<String, String> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(to_long_fs_path(parent))
            .map_err(|e| format!("Create directory failed: {e}"))?;
    }
    // Never follow symlinks on source and recheck identity before copying
    let pre_fp = capture_file_identity(src)?;
    if let Some(exp) = expected_fp {
        if !exp.file_id.is_empty()
            && (pre_fp.file_id != exp.file_id
                || pre_fp.volume_id != exp.volume_id
                || pre_fp.size_bytes != exp.size_bytes
                || pre_fp.head_hash != exp.head_hash)
        {
            return Err("Source file identity changed before copy.".to_string());
        }
    }

    let tmp = dst.with_file_name(format!(".mediashack-tmp-{}", Uuid::new_v4()));
    let mut src_opts = std::fs::OpenOptions::new();
    src_opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        src_opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut src_f = src_opts
        .open(to_long_fs_path(src))
        .map_err(|e| format!("Open source failed: {e}"))?;

    // Private exclusive staging file creation (O_CREAT | O_EXCL)
    let mut tmp_opts = std::fs::OpenOptions::new();
    tmp_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        tmp_opts.mode(0o600);
    }
    let mut tmp_f = tmp_opts
        .open(to_long_fs_path(&tmp))
        .map_err(|e| format!("Create private staging temp failed: {e}"))?;

    let mut src_hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = src_f
            .read(&mut buf)
            .map_err(|e| format!("Read failed: {e}"))?;
        if n == 0 {
            break;
        }
        src_hasher.update(&buf[..n]);
        tmp_f
            .write_all(&buf[..n])
            .map_err(|e| format!("Write failed: {e}"))?;
    }
    tmp_f.sync_all().map_err(|e| format!("Sync failed: {e}"))?;
    drop(tmp_f);

    let remove_tmp = |msg: String| -> String {
        match std::fs::remove_file(to_long_fs_path(&tmp)) {
            Ok(()) => msg,
            Err(clean_err) if clean_err.kind() == std::io::ErrorKind::NotFound => msg,
            Err(clean_err) => {
                format!("{msg} (failed to remove temp file {}: {clean_err})", tmp.display())
            }
        }
    };

    let src_hash = src_hasher.finalize().to_hex().to_string();
    let dst_hash = blake3_file(&tmp)?;
    if src_hash != dst_hash {
        return Err(remove_tmp(
            "Copy verification failed: BLAKE3 mismatch.".to_string(),
        ));
    }
    if path_exists_case_aware(dst) {
        return Err(remove_tmp(
            "Destination already exists before commit (existing file preserved).".to_string(),
        ));
    }

    match publish_staged_file(&tmp, dst, true) {
        PublishOutcome::Published => Ok(src_hash),
        PublishOutcome::DestinationExists => Err(remove_tmp(
            "Destination created concurrently before commit (existing file preserved).".to_string(),
        )),
        PublishOutcome::Error(e) => Err(remove_tmp(format!(
            "Commit no-replace rename failed: {e}"
        ))),
    }
}

fn check_active_job_using_file(
    db: &Database,
    src_path: &Path,
    src_fp: Option<&crate::models::SourceFingerprint>,
) -> Result<(), String> {
    let all_jobs = db.list_all_jobs()?;
    let norm = normalize_display_path(src_path);
    for j in all_jobs {
        let active = matches!(
            j.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        if !active {
            continue;
        }
        let same = match (src_fp, &j.source_fingerprint) {
            (Some(fp), Some(jfp)) => {
                !fp.file_id.is_empty() && fp.file_id == jfp.file_id && fp.volume_id == jfp.volume_id
            }
            _ => normalize_display_path(Path::new(&j.source_path)) == norm,
        };
        if same {
            return Err(format!(
                "Deferred: file is currently held by active job '{}'.",
                j.source_rel_path
            ));
        }
    }
    Ok(())
}

fn sync_jobs_after_file_move(
    db: &Database,
    old_path: &str,
    new_path: &Path,
    new_fp: Option<&crate::models::SourceFingerprint>,
) -> Result<(), String> {
    let all_jobs = db.list_all_jobs()?;
    let old_norm = normalize_display_path(Path::new(old_path));
    let new_str = normalize_display_path(new_path);
    let new_name = new_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "media".to_string());
    let new_parent = new_path.parent().map(normalize_display_path);
    let now = Utc::now().timestamp();

    for mut j in all_jobs {
        // Keep historical Completed records untouched as accurate audit of paths used at time
        if j.status == JobStatus::Completed {
            continue;
        }
        let same = match (new_fp, &j.source_fingerprint) {
            (Some(fp), Some(jfp)) => {
                !fp.file_id.is_empty() && fp.file_id == jfp.file_id && fp.volume_id == jfp.volume_id
            }
            _ => false,
        } || normalize_display_path(Path::new(&j.source_path)) == old_norm
            || j.source_path == old_path;

        if !same {
            continue;
        }

        j.source_path = new_str.clone();
        j.source_rel_path = new_name.clone();
        if let Some(ref p) = new_parent {
            j.source_root = Some(p.clone());
        }
        if let Some(fp) = new_fp {
            j.source_fingerprint = Some(fp.clone());
        }
        // Revoke stale cleanup consent when path changes
        j.consent_id = None;
        if let Some(ref probe) = j.probe {
            let plan = build_track_plan(new_path, probe, &j.recipe, &j.compat_overrides);
            let was_listed = j.status == JobStatus::Listed
                || (j.status == JobStatus::NeedsAttention
                    && matches!(
                        j.error_stage.as_deref(),
                        Some("probe" | "planning" | "preflight") | None
                    ));
            if matches!(
                j.status,
                JobStatus::Listed | JobStatus::Ready | JobStatus::NeedsAttention
            ) {
                j.status = if plan.is_ready {
                    if was_listed {
                        JobStatus::Listed
                    } else {
                        JobStatus::Ready
                    }
                } else {
                    JobStatus::NeedsAttention
                };
            }
            j.plan = Some(plan);
        }
        j.updated_at = now;
        db.upsert_job(&j)?;
    }

    crate::cleanup::update_protected_entries_after_move(db, old_path, &new_str, new_fp)?;
    Ok(())
}

/// Execute a stored reviewed Batch Organize plan (`plan_id`) enforcing identity & freshness checks.
pub fn execute_batch_plan_by_id(
    db: &Database,
    plan_id: &str,
    op_summary: &str,
) -> Result<BatchOpExecResult, String> {
    let (_qid, payload_json) = db.take_reviewed_plan(plan_id, "library_batch_op")?;
    let plan: ReviewedBatchOpPlan = serde_json::from_str(&payload_json)
        .map_err(|e| format!("Invalid reviewed organize plan: {e}"))?;
    execute_batch_file_operations_bound(db, &plan.bound_items, op_summary)
}

/// Execute validated batch rename, move, or copy with per-item phase journaling (`file_op_journal`),
/// atomic no-replace primitives, verified cross-volume copy-then-remove, and queue/catalog sync.
pub fn execute_batch_file_operations(
    db: &Database,
    items: &[FileOpPreviewItem],
    op_summary: &str,
) -> Result<BatchOpExecResult, String> {
    let mut bound = Vec::with_capacity(items.len());
    for it in items {
        let (vol, fid, sz, hh) = match capture_file_identity(Path::new(&it.old_path)) {
            Ok(fp) => (fp.volume_id, fp.file_id, fp.size_bytes, fp.head_hash),
            Err(_) => (String::new(), String::new(), 0, String::new()),
        };
        bound.push(PlannedBatchItemBound {
            item: it.clone(),
            src_volume_id: vol,
            src_file_id: fid,
            src_size: sz,
            src_head_hash: hh,
        });
    }
    execute_batch_file_operations_bound(db, &bound, op_summary)
}

fn execute_batch_file_operations_bound(
    db: &Database,
    bound_items: &[PlannedBatchItemBound],
    op_summary: &str,
) -> Result<BatchOpExecResult, String> {
    let op_id = Uuid::new_v4().to_string();
    let mut errors: Vec<String> = bound_items
        .iter()
        .filter_map(|b| b.item.validation_error.as_ref().map(|e| format!("{}: {e}", b.item.old_path)))
        .collect();
    let active_bounds: Vec<(usize, &PlannedBatchItemBound)> = bound_items
        .iter()
        .enumerate()
        .filter(|(_, b)| b.item.validation_error.is_none() && b.item.old_path != b.item.new_path)
        .collect();

    // Persist complete per-item plan journal BEFORE any filesystem mutation; abort if journaling fails.
    if !active_bounds.is_empty() {
        let journal_rows: Vec<FileOpJournalRecord> = active_bounds
            .iter()
            .map(|(idx, b)| FileOpJournalRecord {
                op_id: op_id.clone(),
                item_idx: *idx,
                item_id: b.item.file_key.clone(),
                op_kind: b.item.op_kind.clone(),
                phase: "planned".to_string(),
                from_path: b.item.old_path.clone(),
                staging_path: None,
                to_path: b.item.new_path.clone(),
                src_volume_id: Some(b.src_volume_id.clone()).filter(|s| !s.is_empty()),
                src_file_id: Some(b.src_file_id.clone()).filter(|s| !s.is_empty()),
                src_size: Some(b.src_size),
                src_head_hash: Some(b.src_head_hash.clone()).filter(|s| !s.is_empty()),
                dst_file_id: None,
                blake3_hash: None,
                cross_volume: b.item.cross_volume,
                error_message: None,
            })
            .collect();
        db.insert_file_op_journal_batch(&journal_rows)?;
    }

    let mut journal: Vec<JournalEntry> = Vec::new();
    let mut succeeded = 0usize;

    // Separate same-volume moves (staged via private temp names to break cycles) vs cross-volume moves vs copies
    let mut staged_same_vol: Vec<(usize, &PlannedBatchItemBound, PathBuf)> = Vec::new();
    let mut copy_items: Vec<(usize, &PlannedBatchItemBound)> = Vec::new();

    let source_lower_set: HashSet<String> = active_bounds
        .iter()
        .map(|(_, b)| b.item.old_path.to_ascii_lowercase())
        .collect();

    for &(idx, b) in &active_bounds {
        let it = &b.item;
        if it.op_kind == "copy" {
            copy_items.push((idx, b));
            continue;
        }
        let src = Path::new(&it.old_path);
        let dst = Path::new(&it.new_path);

        let src_fp = match capture_file_identity(src) {
            Ok(fp) => fp,
            Err(e) => {
                let msg = format!("Missing or unreadable source {}: {e}", it.old_path);
                update_journal_phase_logged(db,
                    &op_id,
                    idx,
                    "failed",
                    None,
                    None,
                    None,
                    Some(&msg),
                );
                errors.push(msg);
                continue;
            }
        };
        if b.src_size > 0
            && (src_fp.size_bytes != b.src_size || src_fp.head_hash != b.src_head_hash)
        {
            let msg = format!(
                "Source file changed since preview ({}); left untouched.",
                it.old_path
            );
            update_journal_phase_logged(db,
                &op_id,
                idx,
                "failed",
                None,
                None,
                None,
                Some(&msg),
            );
            errors.push(msg);
            continue;
        }
        if let Err(msg) = check_active_job_using_file(db, src, Some(&src_fp)) {
            update_journal_phase_logged(db,
                &op_id,
                idx,
                "failed",
                None,
                None,
                None,
                Some(&msg),
            );
            errors.push(msg);
            continue;
        }

        // Confirm whether move is actually cross-volume using volume IDs
        let src_vol = disk_space_for_path(src).ok().map(|v| v.volume_id);
        let dst_vol = disk_space_for_path(dst).ok().map(|v| v.volume_id);
        let is_confirmed_cross_vol = match (src_vol, dst_vol) {
            (Some(sv), Some(dv)) => sv != dv,
            _ => it.cross_volume,
        };

        if is_confirmed_cross_vol {
            match copy_and_verify_blake3(src, dst, Some(&src_fp)) {
                Ok(hash) => {
                    let dst_fp = capture_file_identity(dst).ok();
                    let dst_fid = dst_fp.as_ref().map(|f| f.file_id.clone());
                    update_journal_phase_logged(db,
                        &op_id,
                        idx,
                        "copied_verified",
                        None,
                        dst_fid.as_deref(),
                        Some(&hash),
                        None,
                    );

                    // Recheck source identity & protected status before source removal
                    let re_fp = capture_file_identity(src);
                    let prot =
                        crate::cleanup::is_file_protected(db, Some(src), re_fp.as_ref().ok());
                    let remove_res = match (re_fp, prot) {
                        (_, Ok(true)) => {
                            Err("Source is Protected ★; Copied; original retained.".to_string())
                        }
                        (_, Err(e)) => Err(format!(
                            "Protection check error ({e}); Copied; original retained."
                        )),
                        (Ok(cur), Ok(false))
                            if cur.file_id == src_fp.file_id
                                && cur.head_hash == src_fp.head_hash =>
                        {
                            std::fs::remove_file(to_long_fs_path(src)).map_err(|e| {
                                format!("Failed removing source: {e}; Copied; original retained.")
                            })
                        }
                        _ => Err(
                            "Source identity changed after copy; Copied; original retained."
                                .to_string(),
                        ),
                    };

                    if let Err(reason) = remove_res {
                        update_journal_phase_logged(db,
                            &op_id,
                            idx,
                            "copied_original_retained",
                            None,
                            dst_fid.as_deref(),
                            Some(&hash),
                            Some(&reason),
                        );
                        journal.push(JournalEntry {
                            file_key: it.file_key.clone(),
                            op_kind: "copy".to_string(),
                            from_path: it.old_path.clone(),
                            to_path: it.new_path.clone(),
                            blake3_hash: Some(hash),
                            cross_volume: true,
                            src_volume_id: Some(src_fp.volume_id.clone()),
                            src_file_id: Some(src_fp.file_id.clone()),
                            dst_file_id: dst_fid,
                            dst_volume_id: dst_fp.as_ref().map(|fp| fp.volume_id.clone()),
                            undo_move_pending: false,
                            status_note: Some("Copied; original retained".to_string()),
                            undone: false,
                        });
                        errors.push(format!("{}: {reason}", it.new_path));
                        continue;
                    }

                    let sync_error = sync_jobs_after_file_move(db, &it.old_path, dst, dst_fp.as_ref()).err();
                    let catalog_error = update_catalog_location_after_move(db, &it.file_key, &it.old_path, dst).err();
                    let metadata_error = sync_error.or(catalog_error).map(|e| format!("File moved, but library references need repair: {e}"));
                    if let Some(ref e) = metadata_error { errors.push(format!("{}: {e}", it.new_path)); }
                    update_journal_phase_logged(db,
                        &op_id,
                        idx,
                        if metadata_error.is_some() { "metadata_sync_failed" } else { "committed" },
                        None,
                        dst_fid.as_deref(),
                        Some(&hash),
                        metadata_error.as_deref(),
                    );
                    journal.push(JournalEntry {
                        file_key: it.file_key.clone(),
                        op_kind: it.op_kind.clone(),
                        from_path: it.old_path.clone(),
                        to_path: it.new_path.clone(),
                        blake3_hash: Some(hash),
                        cross_volume: true,
                        src_volume_id: Some(src_fp.volume_id.clone()),
                        src_file_id: Some(src_fp.file_id.clone()),
                        dst_file_id: dst_fid,
                        dst_volume_id: dst_fp.as_ref().map(|fp| fp.volume_id.clone()),
                        undo_move_pending: false,
                        status_note: metadata_error,
                        undone: false,
                    });
                    succeeded += 1;
                }
                Err(e) => {
                    let msg = format!("{}: {e}", it.old_path);
                    update_journal_phase_logged(db,
                        &op_id,
                        idx,
                        "failed",
                        None,
                        None,
                        None,
                        Some(&msg),
                    );
                    errors.push(msg);
                }
            }
        } else {
            // Check case-aware destination conflict before staging unless target is one of the batch sources
            let dst_lower = it.new_path.to_ascii_lowercase();
            if path_exists_case_aware(dst) && !source_lower_set.contains(&dst_lower) {
                let msg = format!(
                    "Destination already exists ({}); source kept intact.",
                    it.new_path
                );
                update_journal_phase_logged(db,
                    &op_id,
                    idx,
                    "failed",
                    None,
                    None,
                    None,
                    Some(&msg),
                );
                errors.push(msg);
                continue;
            }
            let tmp = src.with_file_name(format!(".mediashack-cycle-{}", Uuid::new_v4()));
            let tmp_str = tmp.to_string_lossy().to_string();
            // Record intermediate staging name BEFORE moving!
            db.update_file_op_journal_phase(
                &op_id,
                idx,
                "staged",
                Some(&tmp_str),
                None,
                None,
                None,
            )?;
            match publish_staged_file(src, &tmp, true) {
                PublishOutcome::Published => staged_same_vol.push((idx, b, tmp)),
                PublishOutcome::DestinationExists | PublishOutcome::Error(_) => {
                    let msg = format!("No-replace stage failed for {}", it.old_path);
                    update_journal_phase_logged(db,
                        &op_id,
                        idx,
                        "failed",
                        None,
                        None,
                        None,
                        Some(&msg),
                    );
                    errors.push(msg);
                }
            }
        }
    }

    for (idx, b, tmp) in staged_same_vol {
        let it = &b.item;
        let dst = Path::new(&it.new_path);
        let old_p = Path::new(&it.old_path);
        match publish_staged_file(&tmp, dst, true) {
            PublishOutcome::Published => {
                let dst_fp = capture_file_identity(dst).ok();
                let dst_fid = dst_fp.as_ref().map(|f| f.file_id.clone());
                let content_hash = capture_file_identity_with_blake3(dst)
                    .ok()
                    .and_then(|fp| fp.full_blake3);
                let sync_error = sync_jobs_after_file_move(db, &it.old_path, dst, dst_fp.as_ref()).err();
                let catalog_error = update_catalog_location_after_move(db, &it.file_key, &it.old_path, dst).err();
                let metadata_error = sync_error.or(catalog_error).map(|e| format!("File moved, but library references need repair: {e}"));
                if let Some(ref e) = metadata_error { errors.push(format!("{}: {e}", it.new_path)); }
                update_journal_phase_logged(db,
                    &op_id,
                    idx,
                    if metadata_error.is_some() { "metadata_sync_failed" } else { "committed" },
                    None,
                    dst_fid.as_deref(),
                    None,
                    metadata_error.as_deref(),
                );
                journal.push(JournalEntry {
                    file_key: it.file_key.clone(),
                    op_kind: it.op_kind.clone(),
                    from_path: it.old_path.clone(),
                    to_path: it.new_path.clone(),
                    blake3_hash: content_hash,
                    cross_volume: false,
                    src_volume_id: Some(b.src_volume_id.clone()).filter(|s| !s.is_empty()),
                    src_file_id: Some(b.src_file_id.clone()).filter(|s| !s.is_empty()),
                    dst_file_id: dst_fid,
                    dst_volume_id: dst_fp.as_ref().map(|fp| fp.volume_id.clone()),
                    undo_move_pending: false,
                    status_note: metadata_error,
                    undone: false,
                });
                succeeded += 1;
            }
            PublishOutcome::DestinationExists => {
                let restored = matches!(publish_staged_file(&tmp, old_p, true), PublishOutcome::Published);
                let (phase, staging, msg) = if restored {
                    (
                        "rolled_back",
                        None,
                        format!(
                            "Destination appeared concurrently at {}; original restored.",
                            it.new_path
                        ),
                    )
                } else {
                    (
                        "stranded_staged",
                        Some(tmp.to_string_lossy().to_string()),
                        format!(
                            "Destination appeared concurrently at {} and rollback to {} failed; original file is preserved at {}",
                            it.new_path,
                            it.old_path,
                            tmp.display()
                        ),
                    )
                };
                update_journal_phase_logged(db,
                    &op_id,
                    idx,
                    phase,
                    staging.as_deref(),
                    None,
                    None,
                    Some(&msg),
                );
                errors.push(msg);
            }
            PublishOutcome::Error(e) => {
                let restored = matches!(publish_staged_file(&tmp, old_p, true), PublishOutcome::Published);
                let (phase, staging, msg) = if restored {
                    (
                        "rolled_back",
                        None,
                        format!("Commit no-replace rename failed for {}: {e}", it.new_path),
                    )
                } else {
                    (
                        "stranded_staged",
                        Some(tmp.to_string_lossy().to_string()),
                        format!(
                            "Commit no-replace rename failed for {} ({e}) and rollback to {} failed; original file is preserved at {}",
                            it.new_path,
                            it.old_path,
                            tmp.display()
                        ),
                    )
                };
                update_journal_phase_logged(db,
                    &op_id,
                    idx,
                    phase,
                    staging.as_deref(),
                    None,
                    None,
                    Some(&msg),
                );
                errors.push(msg);
            }
        }
    }

    for (idx, b) in copy_items {
        let it = &b.item;
        let src = Path::new(&it.old_path);
        let dst = Path::new(&it.new_path);
        let src_fp = match capture_file_identity(src) {
            Ok(fp) if b.src_size == 0 || (fp.size_bytes == b.src_size && fp.head_hash == b.src_head_hash) => fp,
            Ok(_) => {
                let msg = format!("Source file changed since preview ({}); copy skipped.", it.old_path);
                update_journal_phase_logged(db,&op_id, idx, "failed", None, None, None, Some(&msg));
                errors.push(msg);
                continue;
            }
            Err(e) => {
                let msg = format!("Missing or unreadable source {}: {e}", it.old_path);
                update_journal_phase_logged(db,&op_id, idx, "failed", None, None, None, Some(&msg));
                errors.push(msg);
                continue;
            }
        };
        match copy_and_verify_blake3(src, dst, Some(&src_fp)) {
            Ok(hash) => {
                let dst_fp = capture_file_identity(dst).ok();
                let dst_fid = dst_fp.as_ref().map(|f| f.file_id.clone());
                update_journal_phase_logged(db,
                    &op_id,
                    idx,
                    "committed",
                    None,
                    dst_fid.as_deref(),
                    Some(&hash),
                    None,
                );
                journal.push(JournalEntry {
                    file_key: it.file_key.clone(),
                    op_kind: "copy".to_string(),
                    from_path: it.old_path.clone(),
                    to_path: it.new_path.clone(),
                    blake3_hash: Some(hash),
                    cross_volume: it.cross_volume,
                    src_volume_id: Some(src_fp.volume_id.clone()),
                    src_file_id: Some(src_fp.file_id.clone()),
                    dst_file_id: dst_fid,
                    dst_volume_id: dst_fp.as_ref().map(|fp| fp.volume_id.clone()),
                    undo_move_pending: false,
                    status_note: None,
                    undone: false,
                });
                succeeded += 1;
            }
            Err(e) => {
                let msg = format!("Copy {} failed: {e}", it.old_path);
                update_journal_phase_logged(db,
                    &op_id,
                    idx,
                    "failed",
                    None,
                    None,
                    None,
                    Some(&msg),
                );
                errors.push(msg);
            }
        }
    }

    let state = if errors.is_empty() {
        "committed"
    } else if succeeded > 0 {
        "partial"
    } else {
        "failed"
    };
    let conn = db.lock_conn()?;
    let entries_json = serde_json::to_string(&journal).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO operation_history (id, op_type, summary, entries_json, state, created_at, undone_at)
         VALUES (?1, 'batch_file_op', ?2, ?3, ?4, ?5, NULL)",
        params![op_id, op_summary, entries_json, state, Utc::now().timestamp()],
    )
    .map_err(|e| e.to_string())?;

    Ok(BatchOpExecResult {
        operation_id: op_id,
        succeeded,
        failed: errors.len(),
        errors,
    })
}

fn update_catalog_location_after_move(
    db: &Database,
    file_key: &str,
    old_path: &str,
    new_path: &Path,
) -> Result<(), String> {
    let norm_new = normalize_display_path(new_path);
    let filename = new_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "media".to_string());
    let parent_dir = new_path
        .parent()
        .map(normalize_display_path)
        .unwrap_or_default();
    let ext = new_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let now = Utc::now().timestamp();
    let fp = capture_file_identity(new_path).ok();

    let asset_id: String = {
        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let root_id: Option<String> = tx
            .query_row(
                "SELECT root_id FROM file_locations WHERE file_key = ?1 AND (path = ?2 OR is_current = 1) ORDER BY CASE WHEN path = ?2 THEN 0 ELSE 1 END LIMIT 1",
                params![file_key, old_path],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();

        tx.execute(
            "UPDATE file_locations SET is_current = 0, is_online = 0 WHERE file_key = ?1 AND (path = ?2 OR is_current = 1)",
            params![file_key, old_path],
        )
        .map_err(|e| e.to_string())?;

        tx.execute(
            "INSERT INTO file_locations (
                location_id, file_key, root_id, path, filename, parent_dir, extension,
                is_current, is_online, first_seen_at, last_seen_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 1, ?8, ?8)",
            params![
                Uuid::new_v4().to_string(),
                file_key,
                root_id,
                norm_new,
                filename,
                parent_dir,
                ext,
                now
            ],
        )
        .map_err(|e| e.to_string())?;

        if let Some(ref f) = fp {
            tx.execute(
                "UPDATE media_files SET volume_id = ?1, os_file_id = ?2, updated_at = ?3 WHERE file_key = ?4",
                params![f.volume_id, f.file_id, now, file_key],
            )
            .map_err(|e| e.to_string())?;
        }

        let aid: String = tx
            .query_row(
                "SELECT asset_id FROM media_files WHERE file_key = ?1",
                params![file_key],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        aid
    };

    refresh_fts_for_asset(db, &asset_id)?;
    Ok(())
}

fn read_history(db: &Database, id: Option<&str>) -> Result<Vec<OperationHistoryRecord>, String> {
    let conn = db.lock_conn()?;
    let mut stmt = conn.prepare(if id.is_some() {
        "SELECT id, op_type, summary, entries_json, state, created_at, undone_at
         FROM operation_history WHERE id = ?1"
    } else {
        "SELECT id, op_type, summary, entries_json, state, created_at, undone_at
         FROM operation_history ORDER BY created_at DESC, rowid DESC"
    }).map_err(|e| e.to_string())?;
    let mut rows = stmt.query(rusqlite::params_from_iter(id)).map_err(|e| e.to_string())?;
    let mut records = Vec::new();
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let raw: String = row.get(3).map_err(|e| e.to_string())?;
        let entries = serde_json::from_str(&raw)
            .map_err(|_| "This operation’s history is unreadable. No files were changed.".to_string())?;
        records.push(OperationHistoryRecord {
            id: row.get(0).map_err(|e| e.to_string())?,
            op_type: row.get(1).map_err(|e| e.to_string())?,
            summary: row.get(2).map_err(|e| e.to_string())?,
            entries,
            state: row.get(4).map_err(|e| e.to_string())?,
            created_at: row.get(5).map_err(|e| e.to_string())?,
            undone_at: row.get(6).map_err(|e| e.to_string())?,
        });
    }
    Ok(records)
}

pub fn list_operation_history(db: &Database) -> Result<Vec<OperationHistoryRecord>, String> {
    read_history(db, None)
}

pub fn list_operation_summaries(db: &Database) -> Result<Vec<OperationHistorySummary>, String> {
    let conn = db.lock_conn()?;
    // A corrupt legacy row must not hide other valid receipts. In particular,
    // partial rows from older versions may have a non-NULL undone_at.
    let mut stmt = conn.prepare(
        "SELECT id, op_type, summary, state, created_at, undone_at,
           CASE WHEN json_valid(entries_json) THEN
              CASE WHEN json_type(entries_json) = 'array' THEN json_array_length(entries_json) END
           END,
           CASE WHEN state = 'undone' OR NOT json_valid(entries_json) THEN 0
                WHEN state = 'partial' THEN (
                  SELECT COUNT(*) FROM json_each(entries_json) e
                  WHERE CASE WHEN e.type = 'object' THEN COALESCE(json_extract(e.value, '$.undone'), 0) = 0 ELSE 0 END
                ) ELSE json_array_length(entries_json) END
         FROM operation_history ORDER BY created_at DESC, rowid DESC"
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |row| {
        let count: Option<usize> = row.get(6)?;
        Ok(OperationHistorySummary {
            id: row.get(0)?,
            op_type: row.get(1)?,
            summary: row.get(2)?,
            state: if count.is_some() { row.get(3)? } else { "unreadable".into() },
            created_at: row.get(4)?,
            undone_at: row.get(5)?,
            entry_count: count.unwrap_or(0),
            pending_count: if count.unwrap_or(0) == 0 { 0 } else { row.get(7)? },
        })
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

// Byte-identical content is not authority to undo a new occupant of a
// recorded path. Same-volume renames preserve the original physical ID;
// copy/export and cross-volume operations require the destination ID.
fn matches_undo_target(entry: &JournalEntry, fp: &crate::models::SourceFingerprint) -> bool {
    let same_file_move = !entry.cross_volume && entry.op_kind != "copy";
    let file_id = entry.dst_file_id.as_ref().or_else(|| {
        if same_file_move { entry.src_file_id.as_ref() } else { None }
    });
    let volume_id = entry.dst_volume_id.as_ref().or_else(|| {
        if !entry.cross_volume { entry.src_volume_id.as_ref() } else { None }
    });
    !fp.file_id.is_empty() && !fp.volume_id.is_empty()
        && file_id == Some(&fp.file_id)
        && volume_id.is_none_or(|id| id == &fp.volume_id)
        && (!same_file_move || entry.src_file_id.as_ref().is_none_or(|id| id == &fp.file_id))
}

fn verified_undo_move(
    db: &Database, operation_id: &str, entry: &JournalEntry,
) -> Result<crate::models::SourceFingerprint, String> {
    let path = Path::new(&entry.to_path);
    let fp = if entry.blake3_hash.is_some() {
        capture_file_identity_with_blake3(path)?
    } else {
        capture_file_identity(path)?
    };
    let identity_matches = matches_undo_target(entry, &fp);
    let content_matches = if let Some(hash) = &entry.blake3_hash {
        fp.full_blake3.as_ref() == Some(hash)
    } else {
        // Interrupted same-volume moves can have an ID, size and head
        // fingerprint but no completed full-hash receipt.
        let row_matches = db.lock_conn()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM file_op_journal
             WHERE op_id = ?1 AND to_path = ?2 AND src_size = ?3 AND src_head_hash = ?4)",
            params![operation_id, entry.to_path, fp.size_bytes as i64, fp.head_hash],
            |r| r.get::<_, bool>(0),
        ).map_err(|e| e.to_string())?;
        if identity_matches {
            row_matches
        } else {
            row_matches && fp.size_bytes > 0 && !fp.head_hash.is_empty()
        }
    };
    if !content_matches {
        if !identity_matches {
            return Err("the recorded file is no longer at this path".into());
        }
        return Err("file content changed or cannot be verified".into());
    }
    Ok(fp)
}

fn sync_undo_references(
    db: &Database,
    entry: &JournalEntry,
    from_fp: Option<&crate::models::SourceFingerprint>,
    errors: &mut Vec<String>,
) {
    let from = Path::new(&entry.from_path);
    if let Err(e) = sync_jobs_after_file_move(db, &entry.to_path, from, from_fp) {
        errors.push(format!("Restored {}, but job references need repair: {e}", from.display()));
    }
    if let Err(e) = update_catalog_location_after_move(db, &entry.file_key, &entry.to_path, from) {
        errors.push(format!("Restored {}, but catalog references need repair: {e}", from.display()));
    }
}

#[must_use]
#[deny(unused_must_use, clippy::let_underscore_must_use)]
pub fn undo_operation(db: &Database, operation_id: &str) -> Result<BatchOpExecResult, String> {
    let mut rec = read_history(db, Some(operation_id))?
        .pop().ok_or_else(|| "Operation history record not found.".to_string())?;
    if rec.entries.is_empty() {
        return Err("This operation has no recorded file changes to undo.".into());
    }
    if rec.state == "undone" || rec.entries.iter().all(|e| e.undone) {
        return Err("Operation was already undone.".to_string());
    }

    let mut succeeded = 0usize;
    let mut errors = Vec::new();
    let mut undone_indices: HashSet<usize> = HashSet::new();

    // Evaluate independent moves individually. A blocked item must not
    // prevent an unrelated operation in the same batch from being undone.
    let mut moves = Vec::new();
    let cycling: HashSet<_> = rec.entries.iter()
        .filter(|e| !e.undone && e.op_kind != "copy" && !e.cross_volume)
        .map(|e| e.to_path.to_ascii_lowercase()).collect();
    for (idx, entry) in rec.entries.iter().enumerate().rev() {
        if entry.undone {
            continue;
        }
        let to_p = Path::new(&entry.to_path);
        let from_p = Path::new(&entry.from_path);
        if !to_long_fs_path(to_p).exists() {
            errors.push(format!("Target missing for undo: {}", entry.to_path));
            continue;
        }
        if entry.op_kind == "copy" {
            // Undo Copy: MUST verify (1) copy at to_path matches blake3_hash, AND
            // (2) original at from_path still exists as a distinct readable file with matching content!
            // If original is gone or changed, retain the copy and explain why.
            let Some(ref expected) = entry.blake3_hash else {
                errors.push(format!(
                    "Missing verification hash for copy undo: {}; keeping copy.",
                    entry.to_path
                ));
                continue;
            };
            let dst_fp = match capture_file_identity_with_blake3(to_p) {
                Ok(fp) if matches_undo_target(entry, &fp)
                    && fp.full_blake3.as_deref() == Some(expected.as_str()) => fp,
                _ => {
                    errors.push(format!(
                        "Copy at {} modified or unreadable; retaining copy.",
                        entry.to_path
                    ));
                    continue;
                }
            };
            let orig_fp = match capture_file_identity_with_blake3(from_p) {
                Ok(fp) => fp,
                Err(e) => {
                    errors.push(format!("Original source {} is offline/missing ({e}); retaining verified copy at {}.", entry.from_path, entry.to_path));
                    continue;
                }
            };
            if orig_fp.file_id == dst_fp.file_id && orig_fp.volume_id == dst_fp.volume_id {
                errors.push(format!(
                    "Original and copy share the same physical identity; retaining {}.",
                    entry.to_path
                ));
                continue;
            }
            if entry.src_file_id.as_ref().is_some_and(|id| id != &orig_fp.file_id)
                || entry.src_volume_id.as_ref().is_some_and(|id| id != &orig_fp.volume_id)
                || orig_fp.full_blake3.as_deref() != Some(expected.as_str())
            {
                errors.push(format!(
                    "Original source {} content changed since copy; retaining verified copy at {}.",
                    entry.from_path, entry.to_path
                ));
                continue;
            }
            match crate::cleanup::is_file_protected(db, Some(to_p), Some(&dst_fp)) {
                Ok(false) => {},
                Ok(true) => {
                    errors.push(format!("Protected copy kept at {}.", entry.to_path));
                    continue;
                }
                Err(e) => {
                    errors.push(format!("Could not check protection for {} ({e}); copy kept.", entry.to_path));
                    continue;
                }
            }
            // Dispose of the eligible copy via recoverable OS Trash only
            match move_to_recoverable_trash_verified(to_p, &dst_fp) {
                Ok(()) => {
                    if entry.undo_move_pending {
                        sync_undo_references(db, entry, Some(&orig_fp), &mut errors);
                    }
                    undone_indices.insert(idx);
                    succeeded += 1;
                }
                Err(e) => errors.push(format!(
                    "Recoverable Trash unavailable for copy {} ({e}); copy kept.",
                    entry.to_path
                )),
            }
            continue;
        }

        if path_exists_case_aware(from_p)
            && (entry.cross_volume || !cycling.contains(&entry.from_path.to_ascii_lowercase()))
        {
            errors.push(format!(
                "Undo conflict: original path {} is now occupied; keeping moved file at {}.",
                entry.from_path, entry.to_path
            ));
            continue;
        }
        moves.push(idx);
    }

    if !errors.is_empty() && moves.is_empty()
        && succeeded == 0
        && rec.entries.iter().any(|e| !e.undone && e.op_kind != "copy")
    {
        return Err(errors.join("\n"));
    }

    // Reverse non-copy moves safely via no-replace staging (handles rename cycles)
    let mut staged_undo: Vec<(usize, PathBuf)> = Vec::new();
    for idx in moves {
        let entry = &mut rec.entries[idx];
        let to_p = Path::new(&entry.to_path);
        let from_p = Path::new(&entry.from_path);
        let cur_fp = match verified_undo_move(db, operation_id, entry) {
            Ok(fp) => fp,
            Err(reason) => {
                errors.push(format!("Cannot undo {}: {reason}. The file was kept.", entry.to_path));
                continue;
            }
        };
        if entry.cross_volume {
            match copy_and_verify_blake3(to_p, from_p, Some(&cur_fp)) {
                Ok(copied_hash) => {
                    let from_fp_res = capture_file_identity(from_p)
                        .map_err(|e| format!("cannot verify restored file: {e}"));
                    let remove = (|| -> Result<(), String> {
                        let _verified_from = from_fp_res.as_ref().map_err(Clone::clone)?;
                        let live = capture_file_identity(to_p)?;
                        let same_identity = matches_undo_target(entry, &live)
                            || (!live.file_id.is_empty()
                                && !live.volume_id.is_empty()
                                && live.file_id == cur_fp.file_id
                                && live.volume_id == cur_fp.volume_id);
                        if !same_identity
                            || live.head_hash != cur_fp.head_hash || live.size_bytes != cur_fp.size_bytes
                            || live.mtime_ns != cur_fp.mtime_ns
                            || cur_fp.full_blake3.as_ref().is_some_and(|hash| hash != &copied_hash)
                        {
                            return Err("file changed during restore; both paths retained".into());
                        }
                        if crate::cleanup::is_file_protected(db, Some(to_p), Some(&live))? {
                            return Err("protected file kept".into());
                        }
                        match crate::platform::check_trash_support(to_p) {
                            Ok(true) => move_to_recoverable_trash_verified(to_p, &live),
                            Ok(false) | Err(_) => {
                                if crate::platform::paths_refer_to_same_file(to_p, from_p) {
                                    return Err(
                                        "restored path refers to the same file; extra copy kept".into(),
                                    );
                                }
                                let restored_hash = blake3_file(from_p)
                                    .map_err(|e| format!("cannot verify restored file hash: {e}"))?;
                                if restored_hash != copied_hash {
                                    return Err(
                                        "restored file hash mismatch; extra copy kept".into(),
                                    );
                                }
                                std::fs::remove_file(to_long_fs_path(to_p)).map_err(|e| {
                                    format!("failed removing extra copy after verified restore: {e}")
                                })
                            }
                        }
                    })();
                    let from_fp = from_fp_res.ok();
                    if let Err(ref e) = remove {
                        errors.push(format!(
                            "Restored {}. Extra copy kept at {} ({e}). Retry to remove only the extra copy.",
                            from_p.display(),
                            to_p.display()
                        ));
                    }
                    // Until the extra copy is actually removed, it remains
                    // the live catalog/job target and must keep its protection.
                    if remove.is_ok() {
                        sync_undo_references(db, entry, from_fp.as_ref(), &mut errors);
                        undone_indices.insert(idx);
                        succeeded += 1;
                    } else {
                        // Restore completed. The only pending operation is
                        // Trash of the original recorded extra copy. Never
                        // copy over the source again on a later retry.
                        entry.op_kind = "copy".into();
                        entry.undo_move_pending = true;
                        entry.src_file_id = from_fp.as_ref().map(|fp| fp.file_id.clone());
                        entry.src_volume_id = from_fp.map(|fp| fp.volume_id);
                        entry.blake3_hash = Some(copied_hash);
                        entry.status_note = Some("Restored; extra copy retained".into());
                    }
                }
                Err(e) => errors.push(format!("Undo cross-volume move failed: {e}")),
            }
        } else {
            let tmp = to_p.with_file_name(format!(".mediashack-undo-{}", Uuid::new_v4()));
            match publish_staged_file(to_p, &tmp, true) {
                PublishOutcome::Published => staged_undo.push((idx, tmp)),
                PublishOutcome::DestinationExists => {
                    errors.push(format!(
                        "Undo stage failed for {}: staging path already exists",
                        entry.to_path
                    ));
                }
                PublishOutcome::Error(e) => {
                    errors.push(format!("Undo stage failed for {}: {e}", entry.to_path));
                }
            }
        }
    }

    for (idx, tmp) in staged_undo {
        let entry = &mut rec.entries[idx];
        let from_p = Path::new(&entry.from_path);
        match publish_staged_file(&tmp, from_p, true) {
            PublishOutcome::Published => {
                let from_fp = match capture_file_identity(from_p) {
                    Ok(fp) => Some(fp),
                    Err(e) => {
                        errors.push(format!(
                            "Restored {} but failed to capture file identity: {e}",
                            entry.from_path
                        ));
                        None
                    }
                };
                sync_undo_references(db, entry, from_fp.as_ref(), &mut errors);
                undone_indices.insert(idx);
                succeeded += 1;
            }
            failure => {
                let reason = match failure {
                    PublishOutcome::DestinationExists => "original path is occupied".to_string(),
                    PublishOutcome::Error(e) => e,
                    PublishOutcome::Published => unreachable!(),
                };
                let orig_to_path = entry.to_path.clone();
                let retained = match publish_staged_file(&tmp, Path::new(&orig_to_path), true) {
                    PublishOutcome::Published => orig_to_path,
                    PublishOutcome::DestinationExists => {
                        let tmp_path = tmp.to_string_lossy().into_owned();
                        errors.push(format!(
                            "Undo rollback failed for {orig_to_path}: destination occupied; file remains staged at {tmp_path}"
                        ));
                        entry.to_path = tmp_path.clone();
                        tmp_path
                    }
                    PublishOutcome::Error(rollback_err) => {
                        let tmp_path = tmp.to_string_lossy().into_owned();
                        errors.push(format!(
                            "Undo rollback failed for {orig_to_path}: {rollback_err}; file remains staged at {tmp_path}"
                        ));
                        entry.to_path = tmp_path.clone();
                        tmp_path
                    }
                };
                errors.push(format!(
                    "Undo restore failed for {} ({reason}); file retained at {retained}.", entry.from_path
                ));
            }
        }
    }

    for idx in undone_indices {
        if let Some(entry) = rec.entries.get_mut(idx) {
            entry.undone = true;
        }
    }
    let updated_entries_json = serde_json::to_string(&rec.entries).map_err(|e| e.to_string())?;
    let conn = db.lock_conn()?;
    let new_state = if rec.entries.iter().all(|e| e.undone) {
        "undone"
    } else {
        "partial"
    };
    conn.execute(
        "UPDATE operation_history SET entries_json = ?1, state = ?2, undone_at = ?3 WHERE id = ?4",
        params![updated_entries_json, new_state, (new_state == "undone").then(|| Utc::now().timestamp()), operation_id],
    )
    .map_err(|e| e.to_string())?;

    Ok(BatchOpExecResult {
        operation_id: operation_id.to_string(),
        succeeded,
        failed: errors.len(),
        errors,
    })
}

/// Reconcile any interrupted `file_op_journal` records on launch without overwriting newly arrived files.
pub fn reconcile_organizer_on_launch(db: &Database) -> Result<(), String> {
    let pending = db.list_pending_file_op_journal()?;
    let mut recovered_by_op: HashMap<String, Vec<JournalEntry>> = HashMap::new();
    for row in pending {
        let from_p = Path::new(&row.from_path);
        let to_p = Path::new(&row.to_path);
        let stg_p = row.staging_path.as_deref().map(Path::new);

        let from_exists = to_long_fs_path(from_p).exists();
        let to_exists = to_long_fs_path(to_p).exists();
        let stg_exists = stg_p.map(|p| to_long_fs_path(p).exists()).unwrap_or(false);

        let msg = if stg_exists && (from_exists || to_exists) {
            format!(
                "Interrupted move/rename: unexpected file at {} or {}; staged item preserved at {}",
                row.from_path,
                row.to_path,
                row.staging_path.as_deref().unwrap_or("")
            )
        } else if row.phase == "copied_verified" && to_exists && from_exists {
            format!(
                "Interrupted cross-volume move: verified copy at {} and original at {} both retained.",
                row.to_path, row.from_path
            )
        } else {
            format!(
                "Interrupted file operation ({}) reconciled for review: {} -> {}",
                row.phase, row.from_path, row.to_path
            )
        };
        // If the destination is the operation's verified result, preserve an Undo record.
        // A cross-volume copy interrupted before source removal is recovered as a copy so
        // Undo removes only the extra destination and leaves the original intact.
        let dest_identity = capture_file_identity(to_p).ok();
        let matches_recorded_dest = row.dst_file_id.as_ref().is_some_and(|expected| {
            dest_identity
                .as_ref()
                .is_some_and(|actual| expected == &actual.file_id)
        });
        let matches_same_volume_source = !row.cross_volume
            && dest_identity.as_ref().is_some_and(|actual| {
                !actual.file_id.is_empty()
                    && row.src_file_id.as_deref() == Some(actual.file_id.as_str())
                    && row.src_volume_id.as_ref().is_none_or(|id| id == &actual.volume_id)
                    && row.src_size == Some(actual.size_bytes)
                    && row.src_head_hash.as_deref() == Some(actual.head_hash.as_str())
            });
        let matches_recorded_content = row.blake3_hash.as_deref().is_some_and(|expected| {
            capture_file_identity_with_blake3(to_p)
                .ok()
                .and_then(|fp| fp.full_blake3)
                .as_deref()
                == Some(expected)
        });
        // A later byte-identical occupant is not the file this attempt
        // created. Never mint a fresh Undo receipt from content alone.
        let interrupted_copy = row.phase == "copied_verified"
            && to_exists && from_exists && matches_recorded_dest && matches_recorded_content;
        let destination_is_result = to_exists && (interrupted_copy || (!from_exists &&
            if row.cross_volume {
                matches_recorded_dest && matches_recorded_content
            } else {
                matches_same_volume_source && (row.dst_file_id.is_none() || matches_recorded_dest)
            }));
        if destination_is_result {
            let dst_file_id = dest_identity.as_ref().map(|fp| fp.file_id.clone());
            recovered_by_op
                .entry(row.op_id.clone())
                .or_default()
                .push(JournalEntry {
                    file_key: row.item_id.clone(),
                    op_kind: if interrupted_copy {
                        "copy".to_string()
                    } else {
                        row.op_kind.clone()
                    },
                    from_path: row.from_path.clone(),
                    to_path: row.to_path.clone(),
                    blake3_hash: row.blake3_hash.clone(),
                    cross_volume: row.cross_volume,
                    src_volume_id: row.src_volume_id.clone(),
                    src_file_id: row.src_file_id.clone(),
                    dst_file_id,
                    dst_volume_id: dest_identity.map(|fp| fp.volume_id),
                    undo_move_pending: false,
                    status_note: Some("Recovered after interruption; review before undo.".to_string()),
                    undone: false,
                });
        }
        update_journal_phase_logged(db,
            &row.op_id,
            row.item_idx,
            "uncertain",
            None,
            None,
            None,
            Some(&msg),
        );
    }
    if !recovered_by_op.is_empty() {
        let conn = db.lock_conn()?;
        for (op_id, entries) in recovered_by_op {
            let entries_json = serde_json::to_string(&entries).map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT OR IGNORE INTO operation_history (id, op_type, summary, entries_json, state, created_at, undone_at)
                 VALUES (?1, 'batch_file_op', 'Recovered interrupted file operation', ?2, 'partial', ?3, NULL)",
                params![op_id, entries_json, Utc::now().timestamp()],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Unified Sort-to-Folder-by-Tag preview & execution powered by the same safe primitive engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TabMovePlanPayload {
    pub queue_id: String,
    pub tag_name: String,
    pub dest_dir: String,
    pub copy_only: bool,
    pub preserve_subfolders: bool,
    pub collision_policy: String,
    pub bound_items: Vec<(String, MoveByTagItem, String, String, u64, String)>, // (job_id, item, vol, fid, size, head_hash)
}

#[allow(clippy::too_many_arguments)]
pub fn preview_tab_move_by_tag(
    db: &Database,
    queue_id: &str,
    tag_name: &str,
    dest_dir: &str,
    copy_only: bool,
    preserve_subfolders: bool,
    collision_policy: &str,
    job_tags: &HashMap<String, Vec<String>>,
) -> Result<MoveByTagResult, String> {
    let target_tag_lower = tag_name.trim().to_ascii_lowercase();
    let jobs = db.list_jobs_for_queue(queue_id)?;
    let dest_root = PathBuf::from(dest_dir.trim());
    let dest_vol = disk_space_for_path(&dest_root).ok().map(|v| v.volume_id);
    let policy = match collision_policy {
        "number" | "skip" => collision_policy.to_string(),
        _ => "keep_existing".to_string(),
    };

    let mut reserved_lower: HashSet<String> = HashSet::new();
    let mut raw_candidates = Vec::new();

    for j in jobs {
        let tags = job_tags.get(&j.id).cloned().unwrap_or_default();
        if !tags
            .iter()
            .any(|t| t.to_ascii_lowercase() == target_tag_lower)
        {
            continue;
        }
        let src = PathBuf::from(&j.source_path);
        let fname = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| j.source_rel_path.clone());

        let mut target = dest_root.clone();
        if preserve_subfolders {
            let rel_p = Path::new(&j.source_rel_path);
            for comp in rel_p.components() {
                if let std::path::Component::Normal(os) = comp {
                    target.push(sanitize_path_segment(&os.to_string_lossy()));
                }
            }
        } else {
            target.push(&fname);
        }

        raw_candidates.push((j, src, fname, target));
    }

    // Count duplicate target paths (case-insensitive) inside this batch upfront
    let mut batch_counts: HashMap<String, usize> = HashMap::new();
    for (_, _, _, target) in &raw_candidates {
        let low = normalize_display_path(target).to_ascii_lowercase();
        *batch_counts.entry(low).or_insert(0) += 1;
    }

    let mut preview_items = Vec::new();
    let mut bound_items = Vec::new();
    let mut errors = Vec::new();

    for (j, src, fname, initial_target) in raw_candidates {
        let fp = capture_file_identity(&src);
        let src_vol = disk_space_for_path(&src).ok().map(|v| v.volume_id);
        let cross_volume = match (&src_vol, &dest_vol) {
            (Some(sv), Some(dv)) => sv != dv,
            _ => true,
        };

        let mut final_target = initial_target.clone();
        let init_lower = normalize_display_path(&initial_target).to_ascii_lowercase();
        let batch_dup = batch_counts.get(&init_lower).copied().unwrap_or(0) > 1;
        let disk_exists = final_target != src && path_exists_case_aware(&final_target);
        let mut collision = batch_dup || disk_exists;

        if collision && policy == "number" && src.exists() {
            let stem = final_target
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("file")
                .to_string();
            let ext = final_target
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let parent = final_target.parent().unwrap_or(&dest_root).to_path_buf();
            for n in 1usize..=999 {
                let cand_name = if ext.is_empty() {
                    format!("{stem} ({n})")
                } else {
                    format!("{stem} ({n}).{ext}")
                };
                let cand = parent.join(cand_name);
                let cand_low = normalize_display_path(&cand).to_ascii_lowercase();
                if !path_exists_case_aware(&cand) && !reserved_lower.contains(&cand_low) {
                    final_target = cand;
                    collision = false;
                    break;
                }
            }
        }

        let target_str = normalize_display_path(&final_target);
        let target_low = target_str.to_ascii_lowercase();
        let mut valid = true;
        let mut err_msg = validate_target_path(&final_target);
        if err_msg.is_some() {
            valid = false;
        } else if !src.exists() {
            valid = false;
            err_msg = Some("Source file no longer exists on disk.".to_string());
        } else if final_target == src {
            valid = false;
            err_msg = Some("Already at target location.".to_string());
        } else if !copy_only && check_active_job_using_file(db, &src, fp.as_ref().ok()).is_err() {
            valid = false;
            err_msg = Some("File is currently in use by an active job; move deferred.".to_string());
        } else if collision || reserved_lower.contains(&target_low) {
            valid = false;
            err_msg = Some(if disk_exists {
                "Destination already exists (default Keep Existing).".to_string()
            } else {
                "Collision: multiple tagged files map to this filename.".to_string()
            });
        }

        if valid {
            reserved_lower.insert(target_low);
        }
        if let Some(ref e) = err_msg {
            errors.push(format!("{fname}: {e}"));
        }

        let (vol_s, fid_s, sz_s, hh_s) = match &fp {
            Ok(f) => (
                f.volume_id.clone(),
                f.file_id.clone(),
                f.size_bytes,
                f.head_hash.clone(),
            ),
            Err(_) => (String::new(), String::new(), j.input_bytes, String::new()),
        };

        let item = MoveByTagItem {
            job_id: j.id.clone(),
            filename: fname,
            old_path: j.source_path.clone(),
            new_path: target_str,
            size_bytes: sz_s,
            valid,
            collision,
            cross_volume,
            copied_original_retained: false,
            error: err_msg,
        };
        bound_items.push((j.id, item.clone(), vol_s, fid_s, sz_s, hh_s));
        preview_items.push(item);
    }

    let plan_id = Uuid::new_v4().to_string();
    let payload = TabMovePlanPayload {
        queue_id: queue_id.to_string(),
        tag_name: tag_name.to_string(),
        dest_dir: dest_dir.to_string(),
        copy_only,
        preserve_subfolders,
        collision_policy: policy.clone(),
        bound_items,
    };
    let payload_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    db.save_reviewed_plan(&plan_id, "tab_move_by_tag", Some(queue_id), &payload_json)?;

    Ok(MoveByTagResult {
        plan_id: Some(plan_id),
        tag: tag_name.to_string(),
        dest_dir: dest_dir.to_string(),
        copy_only,
        preserve_subfolders,
        collision_policy: policy,
        dry_run: true,
        items: preview_items,
        moved_count: 0,
        retained_count: 0,
        operation_id: None,
        errors,
    })
}

pub fn execute_tab_move_by_tag_plan(
    db: &Database,
    plan_id: &str,
) -> Result<MoveByTagResult, String> {
    let (_qid, payload_json) = db.take_reviewed_plan(plan_id, "tab_move_by_tag")?;
    let plan: TabMovePlanPayload = serde_json::from_str(&payload_json)
        .map_err(|e| format!("Invalid reviewed Sort-to-Folder plan: {e}"))?;

    let mut bound_for_exec = Vec::new();
    let mut skipped_items = Vec::new();
    let mut skipped_errors = Vec::new();

    for (jid, item, vol, fid, sz, hh) in &plan.bound_items {
        if !item.valid {
            if plan.collision_policy == "skip" {
                skipped_items.push(item.clone());
                continue;
            }
            if let Some(ref e) = item.error {
                skipped_errors.push(format!("{}: {e}", item.filename));
            }
            skipped_items.push(item.clone());
            continue;
        }
        // Resolve catalog file_key if present (by path OR physical volume/file_id to survive /var vs /private/var aliases)
        let fkey = db
            .lock_conn()
            .ok()
            .and_then(|c| {
                c.query_row(
                    "SELECT fl.file_key
                     FROM file_locations fl
                     JOIN media_files mf ON mf.file_key = fl.file_key
                     WHERE fl.is_current = 1
                       AND (fl.path = ?1 OR (mf.volume_id = ?2 AND mf.os_file_id = ?3))
                     LIMIT 1",
                    params![item.old_path, vol, fid],
                    |r| r.get::<_, String>(0),
                )
                .ok()
            })
            .unwrap_or_else(|| jid.clone());

        bound_for_exec.push(PlannedBatchItemBound {
            item: FileOpPreviewItem {
                file_key: fkey,
                asset_id: jid.clone(),
                old_path: item.old_path.clone(),
                new_path: item.new_path.clone(),
                op_kind: if plan.copy_only {
                    "copy".to_string()
                } else {
                    "move".to_string()
                },
                cross_volume: item.cross_volume,
                collision: false,
                validation_error: None,
            },
            src_volume_id: vol.clone(),
            src_file_id: fid.clone(),
            src_size: *sz,
            src_head_hash: hh.clone(),
        });
    }

    let exec_res = if bound_for_exec.is_empty() {
        BatchOpExecResult {
            operation_id: Uuid::new_v4().to_string(),
            succeeded: 0,
            failed: skipped_errors.len(),
            errors: skipped_errors.clone(),
        }
    } else {
        execute_batch_file_operations_bound(
            db,
            &bound_for_exec,
            &format!("Sort by tag '{}'", plan.tag_name),
        )?
    };

    let mut retained_count = 0usize;
    let mut final_items = Vec::new();
    for it in &plan.bound_items {
        let mut item = it.1.clone();
        if item.valid {
            if let Some(err_match) = exec_res
                .errors
                .iter()
                .find(|e| e.contains(&item.new_path) || e.contains(&item.old_path))
            {
                item.valid = false;
                item.error = Some(err_match.clone());
                if err_match.contains("Copied; original retained") {
                    item.copied_original_retained = true;
                    retained_count += 1;
                }
            }
        }
        final_items.push(item);
    }

    let mut all_errors = skipped_errors;
    all_errors.extend(exec_res.errors.clone());

    Ok(MoveByTagResult {
        plan_id: Some(plan_id.to_string()),
        tag: plan.tag_name,
        dest_dir: plan.dest_dir,
        copy_only: plan.copy_only,
        preserve_subfolders: plan.preserve_subfolders,
        collision_policy: plan.collision_policy,
        dry_run: false,
        items: final_items,
        moved_count: exec_res.succeeded,
        retained_count,
        operation_id: Some(exec_res.operation_id),
        errors: all_errors,
    })
}

/// Builds the full Organize workspace overview (tags, OCR detections, face groups, hash cache)
/// for all catalog-linked items in a given tab.
pub fn tab_get_organize_overview_in_db(
    db: &Database,
    queue_id: &str,
) -> Result<TabOrganizeOverview, String> {
    let hash_cache = db.get_hash_cache_stats().unwrap_or_default();
    let mut job_tags: HashMap<String, Vec<String>> = HashMap::new();
    let mut job_tag_sources: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut avail_set: HashSet<String> = HashSet::new();
    let mut fkey_to_job: HashMap<String, String> = HashMap::new();
    let mut path_to_job: HashMap<String, String> = HashMap::new();

    {
        let conn = db.lock_conn()?;
        let loc_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM file_locations WHERE is_current = 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if loc_count > 0 {
            let mut jstmt = conn
                .prepare("SELECT id, source_path FROM jobs WHERE queue_id = ?1")
                .map_err(|e| e.to_string())?;
            for (jid, sp) in jstmt
                .query_map(rusqlite::params![queue_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(|e| e.to_string())?
                .flatten()
            {
                if !sp.starts_with("mock://") {
                    path_to_job.insert(
                        crate::catalog::normalize_display_path(Path::new(&sp)),
                        jid.clone(),
                    );
                }
                path_to_job.insert(sp, jid);
            }
            drop(jstmt);

            let mut stmt = conn
                .prepare(
                    "SELECT fl.path, fl.file_key, mf.asset_id FROM file_locations fl
                     JOIN media_files mf ON mf.file_key = fl.file_key
                     WHERE fl.is_current = 1",
                )
                .map_err(|e| e.to_string())?;
            let mut asset_to_jobs: HashMap<String, Vec<String>> = HashMap::new();
            for (p, fk, aid) in stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(|e| e.to_string())?
                .flatten()
            {
                if let Some(jid) = path_to_job.get(&p) {
                    fkey_to_job.insert(fk, jid.clone());
                    asset_to_jobs.entry(aid).or_default().push(jid.clone());
                }
            }
            drop(stmt);

            if !asset_to_jobs.is_empty() {
                let mut tstmt = conn
                    .prepare(
                        "SELECT mt.asset_id, t.name, mt.source FROM media_tags mt
                         JOIN tags t ON t.id = mt.tag_id
                         WHERE mt.status = 'active'",
                    )
                    .map_err(|e| e.to_string())?;
                for (aid, tname, source) in tstmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })
                    .map_err(|e| e.to_string())?
                    .flatten()
                {
                    if let Some(jids) = asset_to_jobs.get(&aid) {
                        avail_set.insert(tname.clone());
                        for jid in jids {
                            let list = job_tags.entry(jid.clone()).or_default();
                            if !list.contains(&tname) {
                                list.push(tname.clone());
                            }
                            job_tag_sources
                                .entry(jid.clone())
                                .or_default()
                                .insert(tname.clone(), source.clone());
                        }
                    }
                }
            }
        }
    }

    let ocr_detections = crate::intelligence::ocr::list_ocr_detections_for_keys(
        db,
        &fkey_to_job.keys().map(String::as_str).collect::<Vec<_>>(),
    )?;

    let mut face_groups = Vec::new();
    if let Ok(all_groups) = crate::intelligence::list_face_groups(db) {
        for g in all_groups {
            let obs = crate::intelligence::list_face_observations(db, &g.id).unwrap_or_default();
            let matched: Vec<String> = obs
                .iter()
                .filter_map(|o| {
                    fkey_to_job
                        .get(&o.file_key)
                        .cloned()
                        .or_else(|| path_to_job.get(&o.path).cloned())
                })
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            if !matched.is_empty() {
                face_groups.push(TabFaceGroupView {
                    group_id: g.id,
                    label: g.label,
                    sample_crop_path: g.sample_crop_path,
                    observation_count: obs.len(),
                    matched_job_ids: matched,
                });
            }
        }
    }

    let mut candidate_tags: Vec<crate::models::AiCandidateTagRecord> = Vec::new();
    {
        let conn = db.lock_conn()?;
        let mut cstmt = conn
            .prepare(
                "SELECT mt.asset_id, t.name, mt.source, mt.confidence, fl.path, fl.filename
                 FROM media_tags mt
                 JOIN tags t ON t.id = mt.tag_id
                 JOIN media_files mf ON mf.asset_id = mt.asset_id
                 JOIN file_locations fl ON fl.file_key = mf.file_key AND fl.is_current = 1
                 WHERE mt.status = 'candidate'
                 ORDER BY mt.confidence DESC, mt.asset_id, t.name, fl.path",
            )
            .map_err(|e| e.to_string())?;
        let mut seen_cand: HashSet<(String, String)> = HashSet::new();
        for row in cstmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| e.to_string())?
        {
            let (aid, tname, source, conf, path, filename) = row.map_err(|e| e.to_string())?;
            if let Some(jid) = path_to_job.get(&path) {
                if seen_cand.insert((jid.clone(), tname.clone())) {
                    candidate_tags.push(crate::models::AiCandidateTagRecord {
                        job_id: jid.clone(),
                        asset_id: aid,
                        filename,
                        path,
                        tag_name: tname,
                        source,
                        confidence: conf,
                    });
                }
            }
        }
    }

    let mut available_tags: Vec<String> = avail_set.into_iter().collect();
    available_tags.sort();
    Ok(TabOrganizeOverview {
        job_tags,
        job_tag_sources,
        available_tags,
        ocr_detections,
        face_groups,
        hash_cache,
        candidate_tags,
    })
}

/// Promotes an AI-extracted candidate tag to an active user-confirmed tag (which also
/// feeds into Suggest Tags learning while preserving its visual AI origin).
pub fn accept_candidate_tag(db: &Database, asset_id: &str, tag_name: &str) -> Result<(), String> {
    let (norm, _, _) = parse_tag_parts(tag_name);
    if norm.is_empty() {
        return Ok(());
    }
    let now = Utc::now().timestamp();
    let conn = db.lock_conn()?;
    conn.execute(
        "UPDATE media_tags
         SET status = 'active',
             source = CASE WHEN source = 'ai_vision' THEN 'ai_vision_accepted' ELSE 'manual' END,
             confidence = 1.0,
             updated_at = ?1
         WHERE asset_id = ?2 AND tag_id IN (SELECT id FROM tags WHERE LOWER(name) = LOWER(?3))",
        params![now, asset_id, norm],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    refresh_fts_logged(db, asset_id);
    Ok(())
}

/// Dismisses an AI-extracted candidate tag so future extractions will not re-propose it.
pub fn dismiss_candidate_tag(db: &Database, asset_id: &str, tag_name: &str) -> Result<(), String> {
    let (norm, _, _) = parse_tag_parts(tag_name);
    if norm.is_empty() {
        return Ok(());
    }
    let now = Utc::now().timestamp();
    let conn = db.lock_conn()?;
    conn.execute(
        "UPDATE media_tags SET status = 'dismissed', updated_at = ?1
         WHERE asset_id = ?2 AND tag_id IN (SELECT id FROM tags WHERE LOWER(name) = LOWER(?3))",
        params![now, asset_id, norm],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Removes one active tag from a tab resource by job ID and tag name.
pub fn tab_untag_resource_in_db(db: &Database, job_id: &str, tag_name: &str) -> Result<(), String> {
    let Some(job) = db.get_job(job_id)? else {
        return Ok(());
    };
    let norm = crate::catalog::normalize_display_path(Path::new(&job.source_path));
    let conn = db.lock_conn()?;
    let asset_id: Option<String> = conn
        .query_row(
            "SELECT mf.asset_id FROM file_locations fl JOIN media_files mf ON mf.file_key = fl.file_key WHERE (fl.path = ?1 OR fl.path = ?2) AND fl.is_current = 1 LIMIT 1",
            rusqlite::params![norm, job.source_path],
            |r| r.get(0),
        )
        .ok();
    let tag_id: Option<String> = conn
        .query_row(
            "SELECT id FROM tags WHERE LOWER(name) = LOWER(?1)",
            rusqlite::params![tag_name.trim()],
            |r| r.get(0),
        )
        .ok();
    drop(conn);
    if let (Some(aid), Some(tid)) = (asset_id, tag_id) {
        let _removed = remove_tags_bulk(db, &[aid], &[tid], false)?;
    }
    Ok(())
}

#[cfg(test)]
mod interruption_tests {
    use super::*;

    fn history_move(from: &Path, to: &Path) -> JournalEntry {
        let fp = capture_file_identity_with_blake3(to).unwrap();
        JournalEntry {
            file_key: "synthetic".into(), op_kind: "rename".into(),
            from_path: from.to_string_lossy().into_owned(), to_path: to.to_string_lossy().into_owned(),
            blake3_hash: fp.full_blake3, cross_volume: false,
            src_volume_id: Some(fp.volume_id.clone()), src_file_id: Some(fp.file_id.clone()),
            dst_volume_id: Some(fp.volume_id),
            undo_move_pending: false,
            dst_file_id: Some(fp.file_id), status_note: None, undone: false,
        }
    }

    fn history_seed(db: &Database, id: &str, created: i64, entries: &[JournalEntry]) {
        db.lock_conn().unwrap().execute(
            "INSERT INTO operation_history (id,op_type,summary,entries_json,state,created_at,undone_at)
             VALUES (?1,'batch_file_op','Synthetic test',?2,'partial',?3,?3)",
            params![id, serde_json::to_string(entries).unwrap(), created],
        ).unwrap();
    }

    #[test]
    fn old_history_undo_retries_only_remaining_items_and_ignores_other_broken_receipts() {
        let root = tempfile::tempdir().unwrap();
        let db = Database::open(root.path()).unwrap();
        let before = root.path().join("before.mp4");
        let after = root.path().join("after.mp4");
        let blocked = root.path().join("blocked.mp4");
        let moved = root.path().join("moved.mp4");
        std::fs::write(&after, b"file one").unwrap();
        std::fs::write(&moved, b"file two").unwrap();
        std::fs::write(&blocked, b"new occupant").unwrap();
        let entries = [history_move(&before, &after), history_move(&blocked, &moved)];
        for i in 0..125 {
            history_seed(&db, &format!("op-{i}"), i, &entries);
        }
        db.lock_conn().unwrap().execute(
            "UPDATE operation_history SET entries_json = '{invalid' WHERE id = 'op-123'", [],
        ).unwrap();

        let summaries = list_operation_summaries(&db).unwrap();
        assert_eq!(summaries.len(), 125);
        assert_eq!(summaries[1].state, "unreadable");
        assert_eq!(summaries[1].pending_count, 0);
        assert_eq!(summaries[124].id, "op-0");
        assert_eq!(summaries[124].pending_count, 2);
        assert!(summaries[124].undone_at.is_some());
        let first = undo_operation(&db, "op-0").unwrap();
        let partial = list_operation_summaries(&db).unwrap().pop().unwrap();
        assert_eq!(partial.state, "partial");
        assert_eq!(partial.entry_count, 2);
        assert_eq!(partial.pending_count, 1);
        assert!(partial.undone_at.is_none());
        assert_eq!(first.succeeded, 1);
        assert!(first.errors.iter().any(|s| s.contains("Undo conflict")));
        assert_eq!(std::fs::read(&before).unwrap(), b"file one");
        assert_eq!(std::fs::read(&blocked).unwrap(), b"new occupant");
        assert_eq!(std::fs::read(&moved).unwrap(), b"file two");
        std::fs::rename(&blocked, root.path().join("preserved")).unwrap();
        std::fs::write(&after, b"unrelated new file").unwrap();
        let second = undo_operation(&db, "op-0").unwrap();
        assert_eq!(second.succeeded, 1);
        let done = list_operation_summaries(&db).unwrap().pop().unwrap();
        assert_eq!(done.state, "undone");
        assert_eq!(done.pending_count, 0);
        assert!(done.undone_at.is_some());
        assert_eq!(std::fs::read(&after).unwrap(), b"unrelated new file");
        assert_eq!(std::fs::read(&blocked).unwrap(), b"file two");
        assert!(undo_operation(&db, "op-0").unwrap_err().contains("already undone"));
        assert!(undo_operation(&db, "op-123").unwrap_err().contains("unreadable"));
    }

    #[test]
    fn history_undo_never_moves_or_trashes_a_new_same_content_occupant() {
        let root = tempfile::tempdir().unwrap();
        let db = Database::open(root.path()).unwrap();
        for kind in ["rename", "copy"] {
            let before = root.path().join(format!("{kind}-before.mp4"));
            let after = root.path().join(format!("{kind}-after.mp4"));
            let saved = root.path().join(format!("{kind}-saved.mp4"));
            std::fs::write(&after, b"same bytes").unwrap();
            let mut entry = history_move(&before, &after);
            if kind == "copy" {
                std::fs::copy(&after, &before).unwrap();
                entry.op_kind = "copy".into();
                entry.src_file_id = Some(capture_file_identity(&before).unwrap().file_id);
            }
            history_seed(&db, kind, 1, &[entry]);
            std::fs::rename(&after, &saved).unwrap();
            std::fs::copy(&saved, &after).unwrap();
            let result = undo_operation(&db, kind);
            assert!(result.is_err() || result.unwrap().succeeded == 0, "{kind}");
            assert_eq!(std::fs::read(&after).unwrap(), b"same bytes");
            assert_eq!(std::fs::read(&saved).unwrap(), b"same bytes");
            assert_eq!(before.exists(), kind == "copy");
        }
    }

    #[test]
    fn protected_cross_volume_undo_retries_only_disposal_of_the_verified_extra_copy() {
        let root = tempfile::tempdir().unwrap();
        let db = Database::open(root.path()).unwrap();
        let before = root.path().join("restored.mp4");
        let after = root.path().join("moved.mp4");
        std::fs::write(&after, b"original bytes").unwrap();
        let mut entry = history_move(&before, &after);
        // Force the cross-volume copy/verify path using only disposable files.
        entry.cross_volume = true;
        history_seed(&db, "cross", 0, &[entry]);
        db.set_workspace_json("ws_protected_sources", &[after.to_string_lossy()]).unwrap();
        let restored = undo_operation(&db, "cross").unwrap();
        assert_eq!(restored.succeeded, 0);
        assert!(restored.errors.iter().any(|e| e.contains("Extra copy kept")));
        let record = read_history(&db, Some("cross")).unwrap().pop().unwrap();
        assert_eq!(record.state, "partial");
        assert_eq!(record.entries[0].op_kind, "copy");
        assert!(record.entries[0].undo_move_pending);
        assert!(crate::cleanup::is_file_protected(&db, Some(&after), None).unwrap());
        assert_eq!(record.entries[0].src_file_id.as_deref(), Some(capture_file_identity(&before).unwrap().file_id.as_str()));
        let second = undo_operation(&db, "cross").unwrap();
        assert_eq!(second.succeeded, 0);
        assert!(second.errors.iter().any(|e| e.contains("Protected copy kept")));
        assert_eq!(std::fs::read(&before).unwrap(), b"original bytes");
        assert_eq!(std::fs::read(&after).unwrap(), b"original bytes");
    }

    #[test]
    fn interrupted_move_is_recovered_as_partial_history_and_can_be_undone() {
        let scratch = std::env::temp_dir().join(format!("ms_org_recover_{}", Uuid::new_v4()));
        let files = scratch.join("files");
        std::fs::create_dir_all(&files).unwrap();
        let db = Database::open(&scratch).unwrap();
        let from = files.join("before.mp4");
        let to = files.join("after.mp4");
        std::fs::write(&from, b"interrupted-but-intact").unwrap();
        let source_identity = capture_file_identity(&from).unwrap();
        std::fs::rename(&from, &to).unwrap();
        db.insert_file_op_journal_batch(&[FileOpJournalRecord {
            op_id: "recovered-interrupted-op".into(),
            item_idx: 0,
            item_id: "test-file-key".into(),
            op_kind: "move".into(),
            phase: "staged".into(),
            from_path: from.to_string_lossy().to_string(),
            staging_path: None,
            to_path: to.to_string_lossy().to_string(),
            src_volume_id: Some(source_identity.volume_id),
            src_file_id: Some(source_identity.file_id),
            src_size: Some(source_identity.size_bytes),
            src_head_hash: Some(source_identity.head_hash),
            dst_file_id: None,
            blake3_hash: None,
            cross_volume: false,
            error_message: None,
        }])
        .unwrap();

        reconcile_organizer_on_launch(&db).unwrap();
        let recovered = list_operation_history(&db)
            .unwrap()
            .into_iter()
            .find(|record| record.id == "recovered-interrupted-op")
            .expect("startup recovery should make the moved file undoable");
        assert_eq!(recovered.state, "partial");
        let undone = undo_operation(&db, &recovered.id).unwrap();
        assert_eq!(undone.succeeded, 1);
        assert!(from.is_file());
        assert!(!to.exists());
        let _ = std::fs::remove_dir_all(scratch);
    }

    #[test]
    fn validate_target_path_separates_os_rules_and_blocks_traversal_always() {
        let traversal = Path::new("/media/../escape/clip.mp4");
        assert!(validate_target_path_for_os(traversal, false).is_some());
        assert!(validate_target_path_for_os(traversal, true).is_some());

        let reserved = Path::new("/media/CON.mp4");
        assert!(validate_target_path_for_os(reserved, false).is_none());
        assert!(validate_target_path_for_os(reserved, true).is_some());

        let trailing_space = Path::new("/media/clip .mp4");
        assert!(validate_target_path_for_os(trailing_space, false).is_none());
        let trailing_dot = Path::new("/media/clip.");
        assert!(validate_target_path_for_os(trailing_dot, false).is_none());
        assert!(validate_target_path_for_os(trailing_dot, true).is_some());

        let long_path = format!("/media/{}/clip.mp4", "a".repeat(260));
        assert!(validate_target_path_for_os(Path::new(&long_path), false).is_none());
        assert!(validate_target_path_for_os(Path::new(&long_path), true).is_some());

        let too_long_name = format!("/media/{}.mp4", "b".repeat(255));
        assert!(validate_target_path_for_os(Path::new(&too_long_name), false).is_some());

        let colon = Path::new("/media/Scene: 01.mp4");
        assert!(validate_target_path_for_os(colon, false).is_none());
        assert!(validate_target_path_for_os(colon, true).is_some());
    }
}
