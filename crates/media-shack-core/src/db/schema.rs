#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use super::Database;
use crate::models::*;
use chrono::Utc;
use rusqlite::params;
use uuid::Uuid;

fn exec_add_column_if_missing(conn: &rusqlite::Connection, sql: &str) -> Result<(), String> {
    match conn.execute(sql, []) {
        Ok(_) => Ok(()),
        Err(err) => {
            let msg = err.to_string();
            if msg.to_ascii_lowercase().contains("duplicate column name") {
                Ok(())
            } else {
                Err(format!("Schema alter failed ({sql}): {msg}"))
            }
        }
    }
}

impl Database {
    pub(super) fn migrate(&self) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL
            );",
        )
        .map_err(|e| format!("Migration table error: {e}"))?;

        let current_ver: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("Migration version query error: {e}"))?;

        if current_ver < 1 {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute_batch(
                "CREATE TABLE app_settings (
                    key TEXT PRIMARY KEY,
                    value_json TEXT NOT NULL
                );
                CREATE TABLE tool_cache (
                    identity_key TEXT PRIMARY KEY,
                    capabilities_json TEXT NOT NULL,
                    checked_at INTEGER NOT NULL
                );
                CREATE TABLE named_presets (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    recipe_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    playground_only INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE profiles (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    profile_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE queues (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    tab_order INTEGER NOT NULL,
                    profile_id TEXT,
                    profile_name TEXT,
                    recipe_json TEXT NOT NULL,
                    priority TEXT NOT NULL,
                    recursive_import INTEGER NOT NULL,
                    destination_root TEXT,
                    keep_awake INTEGER NOT NULL,
                    error_policy TEXT NOT NULL,
                    min_savings_enabled INTEGER NOT NULL,
                    min_savings_pct REAL NOT NULL,
                    cleanup_policy TEXT NOT NULL,
                    full_decode_verify INTEGER NOT NULL,
                    is_running INTEGER NOT NULL DEFAULT 0,
                    is_paused INTEGER NOT NULL DEFAULT 0,
                    pause_after_current INTEGER NOT NULL DEFAULT 0,
                    waiting_reason TEXT
                );
                CREATE TABLE jobs (
                    id TEXT PRIMARY KEY,
                    queue_id TEXT NOT NULL REFERENCES queues(id) ON DELETE CASCADE,
                    batch_id TEXT NOT NULL,
                    position INTEGER NOT NULL,
                    source_path TEXT NOT NULL,
                    source_rel_path TEXT NOT NULL,
                    source_root TEXT,
                    source_fingerprint_json TEXT,
                    destination_path TEXT NOT NULL,
                    dest_volume_id TEXT,
                    recipe_json TEXT NOT NULL,
                    compat_overrides_json TEXT NOT NULL,
                    status TEXT NOT NULL,
                    status_reason TEXT,
                    probe_json TEXT,
                    plan_json TEXT,
                    input_bytes INTEGER NOT NULL,
                    output_bytes INTEGER,
                    error_stage TEXT,
                    error_message TEXT,
                    diagnostics TEXT,
                    cleanup_policy TEXT NOT NULL,
                    cleanup_outcome TEXT NOT NULL,
                    cleanup_error TEXT,
                    consent_id TEXT,
                    full_decode_verified INTEGER NOT NULL DEFAULT 0,
                    min_savings_enabled INTEGER NOT NULL DEFAULT 0,
                    min_savings_pct REAL NOT NULL DEFAULT 15.0,
                    tool_versions TEXT,
                    current_attempt_id TEXT,
                    encode_elapsed_secs REAL,
                    video_codec TEXT,
                    video_width INTEGER,
                    video_height INTEGER,
                    duration_secs REAL,
                    bitrate_bps INTEGER,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    completed_at INTEGER
                );
                CREATE INDEX idx_jobs_queue_pos ON jobs(queue_id, position);
                CREATE INDEX idx_jobs_queue_size ON jobs(queue_id, input_bytes DESC, position ASC);
                CREATE INDEX idx_jobs_status ON jobs(status);
                CREATE TABLE job_attempts (
                    attempt_id TEXT PRIMARY KEY,
                    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                    queue_id TEXT NOT NULL,
                    staging_dir TEXT NOT NULL,
                    partial_path TEXT NOT NULL,
                    started_at INTEGER NOT NULL,
                    finished_at INTEGER,
                    exit_code INTEGER,
                    status TEXT NOT NULL
                );
                CREATE TABLE publish_intents (
                    intent_id TEXT PRIMARY KEY,
                    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                    attempt_id TEXT NOT NULL,
                    staged_path TEXT NOT NULL,
                    staged_volume_id TEXT NOT NULL,
                    staged_file_id TEXT NOT NULL,
                    staged_size INTEGER NOT NULL,
                    final_path TEXT NOT NULL,
                    state TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE cleanup_consents (
                    consent_id TEXT PRIMARY KEY,
                    queue_id TEXT NOT NULL,
                    batch_id TEXT NOT NULL,
                    source_manifest_json TEXT NOT NULL,
                    total_bytes INTEGER NOT NULL,
                    approved_at INTEGER NOT NULL
                );
                CREATE TABLE cleanup_intents (
                    action_id TEXT PRIMARY KEY,
                    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                    queue_id TEXT NOT NULL,
                    batch_id TEXT NOT NULL,
                    source_path TEXT NOT NULL,
                    source_volume_id TEXT NOT NULL,
                    source_file_id TEXT NOT NULL,
                    source_size INTEGER NOT NULL,
                    verified_output_path TEXT NOT NULL,
                    verified_output_file_id TEXT NOT NULL,
                    consent_id TEXT,
                    state TEXT NOT NULL,
                    error_message TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE volume_reserves (
                    volume_id TEXT PRIMARY KEY,
                    mount_hint TEXT NOT NULL,
                    reserve_bytes INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );",
            )
            .map_err(|e| format!("Migration v1 failed: {e}"))?;
            tx.execute(
                "INSERT INTO schema_migrations(version, applied_at) VALUES (1, ?1)",
                params![Utc::now().timestamp()],
            )
            .map_err(|e| format!("Migration v1 version insert failed: {e}"))?;
            tx.commit().map_err(|e| e.to_string())?;
        }

        if current_ver < 2 {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute_batch("ALTER TABLE jobs ADD COLUMN output_fingerprint_json TEXT;")
                .map_err(|e| format!("Migration v2 failed: {e}"))?;
            tx.execute(
                "INSERT INTO schema_migrations(version, applied_at) VALUES (2, ?1)",
                params![Utc::now().timestamp()],
            )
            .map_err(|e| format!("Migration v2 version insert failed: {e}"))?;
            tx.commit().map_err(|e| e.to_string())?;
        }

        if current_ver < 3 {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute_batch(
                "ALTER TABLE queues ADD COLUMN tab_type TEXT NOT NULL DEFAULT 'encode';
                 CREATE TABLE IF NOT EXISTS repair_sessions (
                     queue_id TEXT PRIMARY KEY REFERENCES queues(id) ON DELETE CASCADE,
                     session_json TEXT NOT NULL,
                     updated_at INTEGER NOT NULL
                 );",
            )
            .map_err(|e| format!("Migration v3 failed: {e}"))?;
            tx.execute(
                "INSERT INTO schema_migrations(version, applied_at) VALUES (3, ?1)",
                params![Utc::now().timestamp()],
            )
            .map_err(|e| format!("Migration v3 version insert failed: {e}"))?;
            tx.commit().map_err(|e| e.to_string())?;
        }

        if current_ver < 4 {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS volumes (
                    volume_id TEXT PRIMARY KEY,
                    mount_point TEXT NOT NULL,
                    label TEXT,
                    fs_type TEXT,
                    storage_kind TEXT NOT NULL DEFAULT 'unknown',
                    is_online INTEGER NOT NULL DEFAULT 1,
                    total_bytes INTEGER NOT NULL DEFAULT 0,
                    free_bytes INTEGER NOT NULL DEFAULT 0,
                    last_seen_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS library_roots (
                    id TEXT PRIMARY KEY,
                    path TEXT NOT NULL UNIQUE,
                    root_type TEXT NOT NULL DEFAULT 'directory',
                    volume_id TEXT,
                    label TEXT,
                    recursive INTEGER NOT NULL DEFAULT 1,
                    exclusions_json TEXT NOT NULL DEFAULT '[]',
                    include_hidden INTEGER NOT NULL DEFAULT 0,
                    auto_analysis_level INTEGER NOT NULL DEFAULT 1,
                    is_enabled INTEGER NOT NULL DEFAULT 1,
                    last_scan_at INTEGER,
                    created_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS media_assets (
                    asset_id TEXT PRIMARY KEY,
                    title TEXT,
                    description TEXT,
                    creator TEXT,
                    recorded_at TEXT,
                    media_type TEXT NOT NULL DEFAULT 'video',
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_media_assets_creator ON media_assets(creator);
                CREATE INDEX IF NOT EXISTS idx_media_assets_type ON media_assets(media_type);

                CREATE TABLE IF NOT EXISTS media_files (
                    file_key TEXT PRIMARY KEY,
                    asset_id TEXT NOT NULL REFERENCES media_assets(asset_id) ON DELETE CASCADE,
                    volume_id TEXT NOT NULL,
                    os_file_id TEXT NOT NULL,
                    size_bytes INTEGER NOT NULL,
                    mtime_ns INTEGER NOT NULL,
                    head_hash TEXT NOT NULL,
                    blake3_hash TEXT,
                    sha256_hash TEXT,
                    link_count INTEGER NOT NULL DEFAULT 1,
                    analysis_level INTEGER NOT NULL DEFAULT 0,
                    duration_secs REAL,
                    width INTEGER,
                    height INTEGER,
                    video_codec TEXT,
                    audio_codec TEXT,
                    bitrate INTEGER,
                    fps REAL,
                    pix_fmt TEXT,
                    color_info_json TEXT,
                    vr_projection TEXT,
                    probe_json TEXT,
                    thumbnail_path TEXT,
                    integrity_status TEXT NOT NULL DEFAULT 'unverified',
                    is_online INTEGER NOT NULL DEFAULT 1,
                    last_seen_at INTEGER NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_media_files_asset ON media_files(asset_id);
                CREATE INDEX IF NOT EXISTS idx_media_files_vol_fid ON media_files(volume_id, os_file_id);
                CREATE INDEX IF NOT EXISTS idx_media_files_size ON media_files(size_bytes);
                CREATE INDEX IF NOT EXISTS idx_media_files_blake3 ON media_files(blake3_hash);
                CREATE INDEX IF NOT EXISTS idx_media_files_online ON media_files(is_online);
                CREATE INDEX IF NOT EXISTS idx_media_files_size_head_online
                    ON media_files(size_bytes, head_hash, is_online);

                CREATE TABLE IF NOT EXISTS file_locations (
                    location_id TEXT PRIMARY KEY,
                    file_key TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    root_id TEXT REFERENCES library_roots(id) ON DELETE SET NULL,
                    path TEXT NOT NULL,
                    filename TEXT NOT NULL,
                    parent_dir TEXT NOT NULL,
                    extension TEXT NOT NULL DEFAULT '',
                    is_current INTEGER NOT NULL DEFAULT 1,
                    is_online INTEGER NOT NULL DEFAULT 1,
                    first_seen_at INTEGER NOT NULL,
                    last_seen_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_file_locations_file ON file_locations(file_key);
                CREATE INDEX IF NOT EXISTS idx_file_locations_path ON file_locations(path);
                CREATE INDEX IF NOT EXISTS idx_file_locations_current ON file_locations(is_current, is_online);
                CREATE INDEX IF NOT EXISTS idx_file_locations_path_current
                    ON file_locations(path, is_current);
                CREATE INDEX IF NOT EXISTS idx_file_locations_root_current
                    ON file_locations(root_id, is_current);

                CREATE TABLE IF NOT EXISTS media_relationships (
                    id TEXT PRIMARY KEY,
                    source_asset_id TEXT NOT NULL REFERENCES media_assets(asset_id) ON DELETE CASCADE,
                    target_asset_id TEXT NOT NULL REFERENCES media_assets(asset_id) ON DELETE CASCADE,
                    source_file_key TEXT REFERENCES media_files(file_key) ON DELETE SET NULL,
                    target_file_key TEXT REFERENCES media_files(file_key) ON DELETE SET NULL,
                    relationship_type TEXT NOT NULL,
                    details_json TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_media_rel_src ON media_relationships(source_asset_id);
                CREATE INDEX IF NOT EXISTS idx_media_rel_dst ON media_relationships(target_asset_id);

                CREATE TABLE IF NOT EXISTS tags (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    namespace TEXT,
                    leaf_name TEXT NOT NULL,
                    color TEXT,
                    aliases_json TEXT NOT NULL DEFAULT '[]',
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_tags_ns ON tags(namespace);

                CREATE TABLE IF NOT EXISTS media_tags (
                    asset_id TEXT NOT NULL REFERENCES media_assets(asset_id) ON DELETE CASCADE,
                    tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                    source TEXT NOT NULL DEFAULT 'manual',
                    confidence REAL NOT NULL DEFAULT 1.0,
                    status TEXT NOT NULL DEFAULT 'active',
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY (asset_id, tag_id)
                );
                CREATE INDEX IF NOT EXISTS idx_media_tags_tag ON media_tags(tag_id, status);

                CREATE TABLE IF NOT EXISTS collections (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    description TEXT,
                    query_json TEXT NOT NULL,
                    is_builtin INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS fingerprints (
                    id TEXT PRIMARY KEY,
                    file_key TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    fp_type TEXT NOT NULL,
                    algo_version TEXT NOT NULL,
                    value_text TEXT,
                    value_blob BLOB,
                    created_at INTEGER NOT NULL,
                    UNIQUE(file_key, fp_type, algo_version)
                );
                CREATE INDEX IF NOT EXISTS idx_fingerprints_type_text ON fingerprints(fp_type, value_text);

                CREATE TABLE IF NOT EXISTS similarity_edges (
                    id TEXT PRIMARY KEY,
                    file_key_a TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    file_key_b TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    match_kind TEXT NOT NULL,
                    confidence REAL NOT NULL,
                    overlap_start_a REAL,
                    overlap_end_a REAL,
                    overlap_start_b REAL,
                    overlap_end_b REAL,
                    overlap_pct_a REAL,
                    overlap_pct_b REAL,
                    details_json TEXT,
                    review_status TEXT NOT NULL DEFAULT 'pending',
                    created_at INTEGER NOT NULL,
                    UNIQUE(file_key_a, file_key_b, match_kind)
                );
                CREATE INDEX IF NOT EXISTS idx_similarity_a ON similarity_edges(file_key_a);
                CREATE INDEX IF NOT EXISTS idx_similarity_b ON similarity_edges(file_key_b);

                CREATE TABLE IF NOT EXISTS analysis_results (
                    id TEXT PRIMARY KEY,
                    file_key TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    analysis_type TEXT NOT NULL,
                    algo_version TEXT NOT NULL,
                    model_version TEXT,
                    sampling_config TEXT,
                    result_json TEXT NOT NULL,
                    artifact_path TEXT,
                    created_at INTEGER NOT NULL,
                    UNIQUE(file_key, analysis_type, algo_version)
                );
                CREATE INDEX IF NOT EXISTS idx_analysis_file_type ON analysis_results(file_key, analysis_type);

                CREATE TABLE IF NOT EXISTS media_embeddings (
                    id TEXT PRIMARY KEY,
                    file_key TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    timestamp_secs REAL NOT NULL DEFAULT 0.0,
                    model_version TEXT NOT NULL,
                    dimensions INTEGER NOT NULL,
                    vector_blob BLOB NOT NULL,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_embeddings_file ON media_embeddings(file_key, model_version);

                CREATE TABLE IF NOT EXISTS analysis_jobs (
                    id TEXT PRIMARY KEY,
                    task_type TEXT NOT NULL,
                    category TEXT NOT NULL,
                    target_file_keys_json TEXT NOT NULL DEFAULT '[]',
                    priority INTEGER NOT NULL DEFAULT 5,
                    state TEXT NOT NULL DEFAULT 'queued',
                    progress_pct REAL NOT NULL DEFAULT 0.0,
                    throughput_label TEXT,
                    retry_count INTEGER NOT NULL DEFAULT 0,
                    max_retries INTEGER NOT NULL DEFAULT 2,
                    resource_kind TEXT NOT NULL DEFAULT 'cpu',
                    payload_json TEXT NOT NULL DEFAULT '{}',
                    error_message TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    completed_at INTEGER
                );
                CREATE INDEX IF NOT EXISTS idx_analysis_jobs_state ON analysis_jobs(state, priority);

                CREATE TABLE IF NOT EXISTS operation_history (
                    id TEXT PRIMARY KEY,
                    op_type TEXT NOT NULL,
                    summary TEXT NOT NULL,
                    entries_json TEXT NOT NULL,
                    state TEXT NOT NULL DEFAULT 'committed',
                    created_at INTEGER NOT NULL,
                    undone_at INTEGER
                );

                CREATE TABLE IF NOT EXISTS integrity_results (
                    id TEXT PRIMARY KEY,
                    file_key TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    check_type TEXT NOT NULL,
                    status TEXT NOT NULL,
                    blake3_hash TEXT,
                    sha256_hash TEXT,
                    details TEXT,
                    checked_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_integrity_file ON integrity_results(file_key, checked_at);

                CREATE TABLE IF NOT EXISTS metadata_sync_state (
                    id TEXT PRIMARY KEY,
                    file_key TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    target TEXT NOT NULL,
                    sync_status TEXT NOT NULL,
                    last_synced_hash TEXT,
                    conflict_json TEXT,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(file_key, target)
                );

                CREATE TABLE IF NOT EXISTS ocr_detections (
                    id TEXT PRIMARY KEY,
                    file_key TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    raw_text TEXT NOT NULL,
                    normalized_text TEXT NOT NULL,
                    confidence REAL NOT NULL,
                    timestamp_secs REAL NOT NULL,
                    bbox_json TEXT NOT NULL DEFAULT '{}',
                    frequency INTEGER NOT NULL DEFAULT 1,
                    classification TEXT NOT NULL DEFAULT 'unknown',
                    review_status TEXT NOT NULL DEFAULT 'pending',
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_ocr_file ON ocr_detections(file_key);
                CREATE INDEX IF NOT EXISTS idx_ocr_norm ON ocr_detections(normalized_text);

                CREATE TABLE IF NOT EXISTS face_groups (
                    id TEXT PRIMARY KEY,
                    label TEXT,
                    is_unassigned INTEGER NOT NULL DEFAULT 0,
                    is_excluded INTEGER NOT NULL DEFAULT 0,
                    sample_crop_path TEXT,
                    centroid_blob BLOB,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS face_observations (
                    id TEXT PRIMARY KEY,
                    file_key TEXT NOT NULL REFERENCES media_files(file_key) ON DELETE CASCADE,
                    group_id TEXT REFERENCES face_groups(id) ON DELETE SET NULL,
                    timestamp_secs REAL NOT NULL,
                    bbox_json TEXT NOT NULL,
                    crop_path TEXT,
                    embedding_blob BLOB NOT NULL,
                    confidence REAL NOT NULL,
                    is_excluded INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_face_obs_file ON face_observations(file_key);
                CREATE INDEX IF NOT EXISTS idx_face_obs_group ON face_observations(group_id);

                CREATE VIRTUAL TABLE IF NOT EXISTS media_fts USING fts5(
                    asset_id UNINDEXED,
                    filename,
                    path,
                    title,
                    creator,
                    tags_text,
                    ocr_text,
                    codec
                );",
            )
            .map_err(|e| format!("Migration v4 failed: {e}"))?;
            tx.execute(
                "INSERT INTO schema_migrations(version, applied_at) VALUES (4, ?1)",
                params![Utc::now().timestamp()],
            )
            .map_err(|e| format!("Migration v4 version insert failed: {e}"))?;
            tx.commit().map_err(|e| e.to_string())?;
        }

        let has_preset_pg_only: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('named_presets') WHERE name = 'playground_only'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema check named_presets.playground_only failed: {e}"))?;
        if has_preset_pg_only == 0 {
            conn.execute_batch(
                "ALTER TABLE named_presets ADD COLUMN playground_only INTEGER NOT NULL DEFAULT 0;",
            )
            .map_err(|e| format!("Schema reconcile named_presets.playground_only failed: {e}"))?;
        }

        let has_fts_lookup_v5: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM schema_migrations WHERE version = 5",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema check migration v5 failed: {e}"))?;
        if has_fts_lookup_v5 == 0 {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS media_fts_lookup (
                    fts_rowid INTEGER PRIMARY KEY,
                    asset_id TEXT NOT NULL UNIQUE
                 );
                 INSERT OR IGNORE INTO media_fts_lookup (fts_rowid, asset_id)
                    SELECT MIN(rowid), asset_id FROM media_fts
                    WHERE asset_id IS NOT NULL GROUP BY asset_id;
                 DELETE FROM media_fts
                    WHERE rowid NOT IN (SELECT fts_rowid FROM media_fts_lookup);",
            )
            .map_err(|e| format!("Schema migration v5 FTS row lookup failed: {e}"))?;
            tx.execute(
                "INSERT INTO schema_migrations(version, applied_at) VALUES (5, ?1)",
                params![Utc::now().timestamp()],
            )
            .map_err(|e| format!("Schema migration v5 version insert failed: {e}"))?;
            tx.commit().map_err(|e| e.to_string())?;
        }

        // Reconcile pre-merge v3 schemas that lacked upstream typed-tab columns/table
        let has_tab_type: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('queues') WHERE name = 'tab_type'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema check queues.tab_type failed: {e}"))?;
        if has_tab_type == 0 {
            conn.execute_batch(
                "ALTER TABLE queues ADD COLUMN tab_type TEXT NOT NULL DEFAULT 'encode';",
            )
            .map_err(|e| format!("Schema reconcile tab_type failed: {e}"))?;
        }
        let has_output_cfg: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('queues') WHERE name = 'output_config_json'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema check queues.output_config_json failed: {e}"))?;
        if has_output_cfg == 0 {
            conn.execute_batch(
                "ALTER TABLE queues ADD COLUMN output_config_json TEXT NOT NULL DEFAULT '{}';",
            )
            .map_err(|e| format!("Schema reconcile output_config_json failed: {e}"))?;
        }
        let has_job_out_mode: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('jobs') WHERE name = 'output_mode'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema check jobs.output_mode failed: {e}"))?;
        if has_job_out_mode == 0 {
            conn.execute_batch(
                "ALTER TABLE jobs ADD COLUMN output_mode TEXT NOT NULL DEFAULT 'template_folder';
                 ALTER TABLE jobs ADD COLUMN replace_behavior TEXT NOT NULL DEFAULT 'auto_delete_original';",
            )
            .map_err(|e| format!("Schema reconcile job output_mode failed: {e}"))?;
        }
        let has_queue_min_mb: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('queues') WHERE name = 'min_savings_mb'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema check queues.min_savings_mb failed: {e}"))?;
        if has_queue_min_mb == 0 {
            conn.execute_batch(
                "ALTER TABLE queues ADD COLUMN min_savings_mb REAL NOT NULL DEFAULT 0.0;",
            )
            .map_err(|e| format!("Schema reconcile queue min_savings_mb failed: {e}"))?;
        }
        let has_job_min_mb: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('jobs') WHERE name = 'min_savings_mb'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema check jobs.min_savings_mb failed: {e}"))?;
        if has_job_min_mb == 0 {
            conn.execute_batch(
                "ALTER TABLE jobs ADD COLUMN min_savings_mb REAL NOT NULL DEFAULT 0.0;",
            )
            .map_err(|e| format!("Schema reconcile job min_savings_mb failed: {e}"))?;
        }
        let has_job_encode_elapsed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('jobs') WHERE name = 'encode_elapsed_secs'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema check jobs.encode_elapsed_secs failed: {e}"))?;
        if has_job_encode_elapsed == 0 {
            conn.execute_batch("ALTER TABLE jobs ADD COLUMN encode_elapsed_secs REAL;")
                .map_err(|e| format!("Schema reconcile job encode_elapsed_secs failed: {e}"))?;
        }
        for (col_name, col_type) in [
            ("video_codec", "TEXT"),
            ("video_width", "INTEGER"),
            ("video_height", "INTEGER"),
            ("duration_secs", "REAL"),
            ("bitrate_bps", "INTEGER"),
            ("original_probe_json", "TEXT"),
            ("original_source_path", "TEXT"),
        ] {
            let has_col: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info('jobs') WHERE name = ?1",
                    params![col_name],
                    |r| r.get(0),
                )
                .map_err(|e| format!("Schema check jobs.{col_name} failed: {e}"))?;
            if has_col == 0 {
                conn.execute_batch(&format!(
                    "ALTER TABLE jobs ADD COLUMN {col_name} {col_type};"
                ))
                .map_err(|e| format!("Schema reconcile job {col_name} failed: {e}"))?;
            }
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_jobs_queue_size ON jobs(queue_id, input_bytes DESC, position ASC);
             CREATE INDEX IF NOT EXISTS idx_jobs_queue_codec ON jobs(queue_id, video_codec);
             CREATE INDEX IF NOT EXISTS idx_media_files_size_head_online
                 ON media_files(size_bytes, head_hash, is_online);
             CREATE INDEX IF NOT EXISTS idx_file_locations_path_current
                 ON file_locations(path, is_current);
             CREATE INDEX IF NOT EXISTS idx_file_locations_root_current
                 ON file_locations(root_id, is_current);",
        )
        .map_err(|e| format!("Schema reconcile jobs indexes failed: {e}"))?;

        // One-time backfill of cached probe summary columns for existing rows.
        let pending_backfill: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM jobs WHERE probe_json IS NOT NULL AND video_codec IS NULL AND duration_secs IS NULL",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("Schema probe backfill count failed: {e}"))?;
        if pending_backfill > 0 {
            let rows_to_fix: Vec<(String, String)> = {
                let mut stmt = conn
                    .prepare("SELECT id, probe_json FROM jobs WHERE probe_json IS NOT NULL AND video_codec IS NULL AND duration_secs IS NULL")
                    .map_err(|e| e.to_string())?;
                let mapped = stmt
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                    .map_err(|e| e.to_string())?;
                mapped.filter_map(|r| r.ok()).collect()
            };
            if !rows_to_fix.is_empty() {
                let tx = conn.transaction().map_err(|e| e.to_string())?;
                {
                    let mut upd = tx
                        .prepare("UPDATE jobs SET video_codec = ?1, video_width = ?2, video_height = ?3, duration_secs = ?4, bitrate_bps = ?5 WHERE id = ?6")
                        .map_err(|e| e.to_string())?;
                    for (id, probe_s) in rows_to_fix {
                        let parsed = serde_json::from_str::<ProbeResult>(&probe_s).ok();
                        let (codec, width, height, dur, br) =
                            Self::extract_probe_summary(parsed.as_ref());
                        let dur_marker = dur.or(Some(0.0));
                        upd.execute(params![codec, width, height, dur_marker, br, id])
                            .map_err(|e| format!("Schema probe backfill update failed: {e}"))?;
                    }
                }
                tx.commit().map_err(|e| e.to_string())?;
            }
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS repair_sessions (
                 queue_id TEXT PRIMARY KEY REFERENCES queues(id) ON DELETE CASCADE,
                 session_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS tab_hash_cache (
                 path TEXT PRIMARY KEY,
                 size_bytes INTEGER NOT NULL,
                 mtime_ns INTEGER NOT NULL,
                 blake3_hex TEXT NOT NULL,
                 sha256_hex TEXT,
                 perceptual_json TEXT,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS file_content_hash_cache (
                 path TEXT PRIMARY KEY,
                 volume_id TEXT,
                 file_id TEXT,
                 size_bytes INTEGER NOT NULL,
                 mtime_ns INTEGER NOT NULL,
                 head_hash TEXT NOT NULL,
                 sampled_blake3 TEXT NOT NULL,
                 full_blake3 TEXT,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS ai_extraction_cache (
                 file_key TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 signature TEXT NOT NULL,
                 size_bytes INTEGER NOT NULL,
                 mtime_ns INTEGER NOT NULL,
                 result_count INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (file_key, kind)
             );
             CREATE TABLE IF NOT EXISTS tab_dir_mtimes (
                 queue_id TEXT NOT NULL REFERENCES queues(id) ON DELETE CASCADE,
                 dir_path TEXT NOT NULL,
                 mtime_ns INTEGER NOT NULL,
                 PRIMARY KEY (queue_id, dir_path)
             );
             CREATE TABLE IF NOT EXISTS dir_scan_cache (
                 queue_id TEXT NOT NULL REFERENCES queues(id) ON DELETE CASCADE,
                 dir_path TEXT NOT NULL,
                 mtime_ns INTEGER NOT NULL,
                 last_scan_at INTEGER NOT NULL,
                 PRIMARY KEY (queue_id, dir_path)
             );
             CREATE TABLE IF NOT EXISTS reviewed_action_plans (
                 plan_id TEXT PRIMARY KEY,
                 plan_kind TEXT NOT NULL,
                 queue_id TEXT,
                 payload_json TEXT NOT NULL,
                 state TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 consumed_at INTEGER
             );
             CREATE TABLE IF NOT EXISTS file_op_journal (
                 op_id TEXT NOT NULL,
                 item_idx INTEGER NOT NULL,
                 item_id TEXT NOT NULL,
                 op_kind TEXT NOT NULL,
                 phase TEXT NOT NULL,
                 from_path TEXT NOT NULL,
                 staging_path TEXT,
                 to_path TEXT NOT NULL,
                 src_volume_id TEXT,
                 src_file_id TEXT,
                 src_size INTEGER,
                 src_head_hash TEXT,
                 dst_file_id TEXT,
                 blake3_hash TEXT,
                 cross_volume INTEGER NOT NULL DEFAULT 0,
                 error_message TEXT,
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (op_id, item_idx)
             );
             CREATE TABLE IF NOT EXISTS cache_entries (
                 cache_key TEXT PRIMARY KEY,
                 namespace TEXT NOT NULL,
                 rel_path TEXT NOT NULL,
                 owner_kind TEXT,
                 owner_id TEXT,
                 bytes INTEGER NOT NULL DEFAULT 0,
                 last_accessed_at INTEGER NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS cache_entry_owners (
                 cache_key TEXT NOT NULL,
                 owner_kind TEXT NOT NULL,
                 owner_id TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 PRIMARY KEY (cache_key, owner_kind, owner_id)
             );
             CREATE TABLE IF NOT EXISTS edit_workspace_clips (
                 queue_id TEXT NOT NULL REFERENCES queues(id) ON DELETE CASCADE,
                 source_path TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 PRIMARY KEY (queue_id, source_path)
             );
             CREATE TABLE IF NOT EXISTS edit_queue_steps (
                 id TEXT PRIMARY KEY NOT NULL,
                 queue_id TEXT NOT NULL REFERENCES queues(id) ON DELETE CASCADE,
                 position INTEGER NOT NULL,
                 clip TEXT NOT NULL,
                 status TEXT NOT NULL,
                 request_json TEXT NOT NULL,
                 source_json TEXT NOT NULL,
                 result_json TEXT,
                 error TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_edit_queue_order ON edit_queue_steps(queue_id, position);
             CREATE TABLE IF NOT EXISTS edit_workspace_heads (
                 queue_id TEXT NOT NULL,
                 clip TEXT NOT NULL,
                 head_json TEXT NOT NULL,
                 PRIMARY KEY(queue_id, clip),
                 FOREIGN KEY(queue_id, clip) REFERENCES edit_workspace_clips(queue_id, source_path)
                     ON DELETE CASCADE
             );
             CREATE INDEX IF NOT EXISTS idx_edit_workspace_clip_position
                 ON edit_workspace_clips (queue_id, position);
             CREATE INDEX IF NOT EXISTS idx_cache_entries_path ON cache_entries(rel_path);
             CREATE INDEX IF NOT EXISTS idx_media_files_thumbnail ON media_files(thumbnail_path) WHERE thumbnail_path IS NOT NULL;
             CREATE INDEX IF NOT EXISTS idx_cache_entries_ns_lru ON cache_entries(namespace, last_accessed_at);
             CREATE INDEX IF NOT EXISTS idx_cache_entries_owner ON cache_entries(owner_kind, owner_id);
             CREATE INDEX IF NOT EXISTS idx_cache_entry_owners_owner ON cache_entry_owners(owner_kind, owner_id);
             CREATE INDEX IF NOT EXISTS idx_jobs_queue_bytes ON jobs(queue_id, input_bytes DESC);
             CREATE INDEX IF NOT EXISTS idx_jobs_queue_pending_pos ON jobs(queue_id, position) WHERE status IN ('ready', 'queued');
             CREATE INDEX IF NOT EXISTS idx_jobs_queue_summary ON jobs(queue_id, status, input_bytes, source_root, source_path);
             CREATE INDEX IF NOT EXISTS idx_jobs_source_path ON jobs(source_path);
             CREATE INDEX IF NOT EXISTS idx_jobs_destination_path ON jobs(destination_path);
             CREATE INDEX IF NOT EXISTS idx_publish_intents_staged_path ON publish_intents(staged_path);
             CREATE INDEX IF NOT EXISTS idx_publish_intents_job_created ON publish_intents(job_id, created_at);
             CREATE INDEX IF NOT EXISTS idx_job_attempts_partial_path ON job_attempts(partial_path);",
        )
        .map_err(|e| format!("Schema reconcile repair_sessions failed: {e}"))?;

        exec_add_column_if_missing(
            &conn,
            "ALTER TABLE analysis_jobs ADD COLUMN attempt_generation INTEGER NOT NULL DEFAULT 1",
        )?;
        exec_add_column_if_missing(
            &conn,
            "ALTER TABLE media_files ADD COLUMN content_revision INTEGER NOT NULL DEFAULT 1",
        )?;
        exec_add_column_if_missing(
            &conn,
            "ALTER TABLE media_files ADD COLUMN analysis_unverified INTEGER NOT NULL DEFAULT 0",
        )?;
        exec_add_column_if_missing(
            &conn,
            "ALTER TABLE file_content_hash_cache ADD COLUMN full_blake3 TEXT",
        )?;
        // Do not backfill identity from the current path: it may now name
        // different bytes. Legacy rows miss until a fresh, verified capture.
        exec_add_column_if_missing(
            &conn,
            "ALTER TABLE file_content_hash_cache ADD COLUMN volume_id TEXT",
        )?;
        exec_add_column_if_missing(
            &conn,
            "ALTER TABLE file_content_hash_cache ADD COLUMN file_id TEXT",
        )?;
        exec_add_column_if_missing(
            &conn,
            "ALTER TABLE publish_intents ADD COLUMN staged_head_hash TEXT",
        )?;

        // Demote any legacy GPUI-imported rows that were mistakenly inserted as `ready` with
        // placeholder `destination_path == source_path` in TemplateFolder mode back to `listed`
        // so unselected files are never auto-queued or block encoding selected files.
        conn.execute(
            "UPDATE jobs
             SET status = 'listed', cleanup_outcome = 'none'
             WHERE status = 'ready'
               AND output_mode = 'template_folder'
               AND destination_path = source_path
               AND current_attempt_id IS NULL
               AND completed_at IS NULL",
            [],
        )
        .map_err(|e| format!("Schema legacy status demote failed: {e}"))?;

        Ok(())
    }

    pub(super) fn seed_defaults(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let queue_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM queues", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if queue_count == 0 {
            let qid = Uuid::new_v4().to_string();
            let recipe_json = serde_json::to_string(&EncodeRecipe::archive_balanced_default())
                .map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT INTO queues (
                    id, name, tab_order, profile_id, profile_name, recipe_json,
                    priority, recursive_import, destination_root, keep_awake,
                    error_policy, min_savings_enabled, min_savings_pct,
                    cleanup_policy, full_decode_verify, is_running, is_paused, pause_after_current
                ) VALUES (?1, ?2, 0, NULL, NULL, ?3, 'background', 1, NULL, 1, 'continue', 0, 15.0, 'keep_originals', 0, 0, 0, 0)",
                params![qid, "Queue 1", recipe_json],
            )
            .map_err(|e| e.to_string())?;
            let active_json = serde_json::to_string(&qid).map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT OR REPLACE INTO app_settings(key, value_json) VALUES ('active_queue_id', ?1)",
                params![active_json],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

}
