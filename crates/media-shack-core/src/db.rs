use crate::models::*;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct PendingJobCandidate {
    pub id: String,
    pub dest_volume_id: Option<String>,
    pub recipe: EncodeRecipe,
    pub plan_is_ready: bool,
}

#[derive(Clone)]
pub struct Database {
    pub(crate) conn: Arc<Mutex<Connection>>,
    pub app_data_dir: PathBuf,
}

/// Narrow queue rescan mutation; this deliberately excludes scheduler state, metrics,
/// recipes, and completion history so a scan cannot restore a stale full JobRecord.
pub struct RescanJobReferenceUpdate {
    pub job_id: String,
    pub old_source_path: String,
    pub expected_source_fingerprint: Option<SourceFingerprint>,
    pub new_source_path: Option<String>,
    pub new_source_rel_path: Option<String>,
    pub new_source_root: Option<String>,
    pub new_source_fingerprint: Option<SourceFingerprint>,
    pub old_destination_path: String,
    pub expected_output_fingerprint: Option<SourceFingerprint>,
    pub new_destination_path: Option<String>,
    pub new_output_fingerprint: Option<SourceFingerprint>,
}

impl Database {
    pub fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, String> {
        self.conn.lock().map_err(|e| e.to_string())
    }

    pub fn db_path(&self) -> PathBuf {
        self.app_data_dir.join("media_shack.db")
    }

    pub fn backup_database(&self, dest_path: &Path) -> Result<(), String> {
        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if dest_path.exists() {
            std::fs::remove_file(dest_path)
                .map_err(|e| format!("Destination already exists and cannot be replaced: {e}"))?;
        }
        let conn = self.lock_conn()?;
        let escaped = dest_path.to_string_lossy().replace('\'', "''");
        conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))
            .map_err(|e| format!("Database backup failed: {e}"))?;
        Ok(())
    }
    pub fn open(app_data_dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(app_data_dir)
            .map_err(|e| format!("Failed to create app data dir: {e}"))?;
        let db_path = app_data_dir.join("media_shack.db");
        let conn = Connection::open(&db_path)
            .map_err(|e| format!("Failed to open SQLite database {}: {e}", db_path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(|e| format!("Failed to set SQLite pragmas: {e}"))?;

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            app_data_dir: app_data_dir.to_path_buf(),
        };
        db.migrate()?;
        db.seed_defaults()?;
        Ok(db)
    }

    pub fn in_memory() -> Result<Self, String> {
        let conn =
            Connection::open_in_memory().map_err(|e| format!("SQLite in-memory error: {e}"))?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(|e| format!("Pragma error: {e}"))?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            app_data_dir: std::env::temp_dir().join("media-shack-test"),
        };
        db.migrate()?;
        db.seed_defaults()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), String> {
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
                    created_at INTEGER NOT NULL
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

        // Reconcile pre-merge v3 schemas that lacked upstream typed-tab columns/table
        let has_tab_type: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('queues') WHERE name = 'tab_type'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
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
            .unwrap_or(0);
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
            .unwrap_or(0);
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
            .unwrap_or(0);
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
            .unwrap_or(0);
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
            .unwrap_or(0);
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
        ] {
            let has_col: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info('jobs') WHERE name = ?1",
                    params![col_name],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if has_col == 0 {
                conn.execute_batch(&format!(
                    "ALTER TABLE jobs ADD COLUMN {col_name} {col_type};"
                ))
                .map_err(|e| format!("Schema reconcile job {col_name} failed: {e}"))?;
            }
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_jobs_queue_size ON jobs(queue_id, input_bytes DESC, position ASC);
             CREATE INDEX IF NOT EXISTS idx_jobs_queue_codec ON jobs(queue_id, video_codec);",
        )
        .map_err(|e| format!("Schema reconcile jobs indexes failed: {e}"))?;

        // One-time backfill of cached probe summary columns for existing rows.
        let pending_backfill: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM jobs WHERE probe_json IS NOT NULL AND video_codec IS NULL AND duration_secs IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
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
                        let _ = upd.execute(params![codec, width, height, dur_marker, br, id]);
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
             CREATE INDEX IF NOT EXISTS idx_cache_entries_ns_lru ON cache_entries(namespace, last_accessed_at);
             CREATE INDEX IF NOT EXISTS idx_cache_entries_owner ON cache_entries(owner_kind, owner_id);
             CREATE INDEX IF NOT EXISTS idx_cache_entry_owners_owner ON cache_entry_owners(owner_kind, owner_id);
             CREATE INDEX IF NOT EXISTS idx_jobs_queue_bytes ON jobs(queue_id, input_bytes DESC);
             CREATE INDEX IF NOT EXISTS idx_jobs_queue_pending_pos ON jobs(queue_id, position) WHERE status IN ('ready', 'queued');
             CREATE INDEX IF NOT EXISTS idx_jobs_queue_summary ON jobs(queue_id, status, input_bytes, source_root, source_path);",
        )
        .map_err(|e| format!("Schema reconcile repair_sessions failed: {e}"))?;

        let _ = conn.execute(
            "ALTER TABLE analysis_jobs ADD COLUMN attempt_generation INTEGER NOT NULL DEFAULT 1",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE media_files ADD COLUMN content_revision INTEGER NOT NULL DEFAULT 1",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE media_files ADD COLUMN analysis_unverified INTEGER NOT NULL DEFAULT 0",
            [],
        );

        // Demote any legacy GPUI-imported rows that were mistakenly inserted as `ready` with
        // placeholder `destination_path == source_path` in TemplateFolder mode back to `listed`
        // so unselected files are never auto-queued or block encoding selected files.
        let _ = conn.execute(
            "UPDATE jobs
             SET status = 'listed', cleanup_outcome = 'none'
             WHERE status = 'ready'
               AND output_mode = 'template_folder'
               AND destination_path = source_path
               AND current_attempt_id IS NULL
               AND completed_at IS NULL",
            [],
        );

        Ok(())
    }

    fn seed_defaults(&self) -> Result<(), String> {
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

    pub fn get_setting<T: for<'de> serde::Deserialize<'de>>(
        &self,
        key: &str,
    ) -> Result<Option<T>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let val: Option<String> = conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match val {
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| e.to_string()),
            None => Ok(None),
        }
    }

    pub fn set_setting<T: serde::Serialize>(&self, key: &str, val: &T) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let s = serde_json::to_string(val).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO app_settings(key, value_json) VALUES (?1, ?2)",
            params![key, s],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM app_settings WHERE key = ?1", params![key])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_cached_tools(&self, identity_key: &str) -> Result<Option<ToolCapabilities>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT capabilities_json FROM tool_cache WHERE identity_key = ?1",
                params![identity_key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match raw {
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| e.to_string()),
            None => Ok(None),
        }
    }

    pub fn save_cached_tools(&self, caps: &ToolCapabilities) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let json = serde_json::to_string(caps).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO tool_cache(identity_key, capabilities_json, checked_at) VALUES (?1, ?2, ?3)",
            params![caps.identity_key, json, caps.checked_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_named_presets(&self) -> Result<Vec<NamedPreset>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, recipe_json, created_at FROM named_presets ORDER BY name ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let name: String = r.get(1)?;
                let rjson: String = r.get(2)?;
                let created_at: i64 = r.get(3)?;
                let recipe: EncodeRecipe = serde_json::from_str(&rjson)
                    .unwrap_or_else(|_| EncodeRecipe::archive_balanced_default());
                Ok(NamedPreset {
                    id,
                    name,
                    recipe,
                    created_at,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn save_named_preset(
        &self,
        name: &str,
        recipe: &EncodeRecipe,
    ) -> Result<NamedPreset, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        let existing: Option<String> = conn
            .query_row(
                "SELECT id FROM named_presets WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let id = existing.unwrap_or_else(|| Uuid::new_v4().to_string());
        let mut saved_recipe = recipe.clone();
        saved_recipe.preset_name = Some(name.to_string());
        let rjson = serde_json::to_string(&saved_recipe).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO named_presets(id, name, recipe_json, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, name, rjson, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(NamedPreset {
            id,
            name: name.to_string(),
            recipe: saved_recipe,
            created_at: now,
        })
    }

    pub fn delete_named_preset(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM named_presets WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_profiles(&self) -> Result<Vec<Profile>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT profile_json FROM profiles ORDER BY name ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                let s: String = r.get(0)?;
                Ok(serde_json::from_str::<Profile>(&s))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for item in rows {
            let p = item
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            out.push(p);
        }
        Ok(out)
    }

    pub fn save_profile(&self, profile: &Profile) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let pjson = serde_json::to_string(profile).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO profiles(id, name, profile_json, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![profile.id, profile.name, pjson, profile.created_at, profile.updated_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM profiles WHERE id = ?1", params![profile_id])
            .map_err(|e| e.to_string())?;
        // Queues keep their saved settings & jobs, only clearing profile_id link
        tx.execute(
            "UPDATE queues SET profile_id = NULL WHERE profile_id = ?1",
            params![profile_id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_queues(&self) -> Result<Vec<QueueTab>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, tab_order, profile_id, profile_name, recipe_json,
                        priority, recursive_import, destination_root, keep_awake,
                        error_policy, min_savings_enabled, min_savings_pct,
                        cleanup_policy, full_decode_verify, is_running, is_paused,
                        pause_after_current, waiting_reason, tab_type, output_config_json,
                        min_savings_mb
                 FROM queues ORDER BY tab_order ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                let rjson: String = r.get(5)?;
                let prio_s: String = r.get(6)?;
                let err_s: String = r.get(10)?;
                let clean_s: String = r.get(13)?;
                let tt_s: String = r.get(19)?;
                let out_cfg_s: Option<String> = r.get(20)?;
                let output_config: OutputConfig = out_cfg_s
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_default();
                Ok(QueueTab {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    tab_order: r.get(2)?,
                    tab_type: serde_json::from_str(&format!("\"{tt_s}\""))
                        .unwrap_or(TabType::Encode),
                    profile_id: r.get(3)?,
                    profile_name: r.get(4)?,
                    recipe: serde_json::from_str(&rjson)
                        .unwrap_or_else(|_| EncodeRecipe::archive_balanced_default()),
                    priority: serde_json::from_str(&format!("\"{prio_s}\""))
                        .unwrap_or(ProcessPriority::Background),
                    recursive_import: r.get::<_, i64>(7)? != 0,
                    destination_root: r.get(8)?,
                    output_config,
                    keep_awake: r.get::<_, i64>(9)? != 0,
                    error_policy: serde_json::from_str(&format!("\"{err_s}\""))
                        .unwrap_or(ErrorPolicy::Continue),
                    min_savings_enabled: r.get::<_, i64>(11)? != 0,
                    min_savings_pct: r.get(12)?,
                    min_savings_mb: r.get::<_, Option<f64>>(21)?.unwrap_or(0.0),
                    cleanup_policy: serde_json::from_str(&format!("\"{clean_s}\""))
                        .unwrap_or(CleanupPolicy::KeepOriginals),
                    full_decode_verify: r.get::<_, i64>(14)? != 0,
                    is_running: r.get::<_, i64>(15)? != 0,
                    is_paused: r.get::<_, i64>(16)? != 0,
                    pause_after_current: r.get::<_, i64>(17)? != 0,
                    waiting_reason: r.get(18)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_queue(&self, queue_id: &str) -> Result<Option<QueueTab>, String> {
        Ok(self.list_queues()?.into_iter().find(|q| q.id == queue_id))
    }

    pub fn upsert_queue(&self, q: &QueueTab) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let rjson = serde_json::to_string(&q.recipe).map_err(|e| e.to_string())?;
        let out_cfg_json = serde_json::to_string(&q.output_config).map_err(|e| e.to_string())?;
        let prio_s = serde_json::to_string(&q.priority)
            .map_err(|e| e.to_string())?
            .trim_matches('"')
            .to_string();
        let err_s = serde_json::to_string(&q.error_policy)
            .map_err(|e| e.to_string())?
            .trim_matches('"')
            .to_string();
        let clean_s = serde_json::to_string(&q.cleanup_policy)
            .map_err(|e| e.to_string())?
            .trim_matches('"')
            .to_string();
        let tt_s = serde_json::to_string(&q.tab_type)
            .map_err(|e| e.to_string())?
            .trim_matches('"')
            .to_string();
        conn.execute(
            "INSERT INTO queues (
                id, name, tab_order, tab_type, profile_id, profile_name, recipe_json,
                priority, recursive_import, destination_root, output_config_json, keep_awake,
                error_policy, min_savings_enabled, min_savings_pct, min_savings_mb,
                cleanup_policy, full_decode_verify, is_running, is_paused,
                pause_after_current, waiting_reason
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                tab_order = excluded.tab_order,
                tab_type = excluded.tab_type,
                profile_id = excluded.profile_id,
                profile_name = excluded.profile_name,
                recipe_json = excluded.recipe_json,
                priority = excluded.priority,
                recursive_import = excluded.recursive_import,
                destination_root = excluded.destination_root,
                output_config_json = excluded.output_config_json,
                keep_awake = excluded.keep_awake,
                error_policy = excluded.error_policy,
                min_savings_enabled = excluded.min_savings_enabled,
                min_savings_pct = excluded.min_savings_pct,
                min_savings_mb = excluded.min_savings_mb,
                cleanup_policy = excluded.cleanup_policy,
                full_decode_verify = excluded.full_decode_verify,
                is_running = excluded.is_running,
                is_paused = excluded.is_paused,
                pause_after_current = excluded.pause_after_current,
                waiting_reason = excluded.waiting_reason",
            params![
                q.id,
                q.name,
                q.tab_order,
                tt_s,
                q.profile_id,
                q.profile_name,
                rjson,
                prio_s,
                q.recursive_import as i64,
                q.destination_root,
                out_cfg_json,
                q.keep_awake as i64,
                err_s,
                q.min_savings_enabled as i64,
                q.min_savings_pct,
                q.min_savings_mb,
                clean_s,
                q.full_decode_verify as i64,
                q.is_running as i64,
                q.is_paused as i64,
                q.pause_after_current as i64,
                q.waiting_reason,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_repair_sessions(&self) -> Result<Vec<RepairJobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT session_json FROM repair_sessions ORDER BY updated_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for raw in rows.flatten() {
            if let Ok(rec) = serde_json::from_str::<RepairJobRecord>(&raw) {
                out.push(rec);
            }
        }
        Ok(out)
    }

    pub fn get_repair_session(&self, queue_id: &str) -> Result<Option<RepairJobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT session_json FROM repair_sessions WHERE queue_id = ?1",
                params![queue_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn upsert_repair_session(&self, rec: &RepairJobRecord) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let json = serde_json::to_string(rec).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO repair_sessions (queue_id, session_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(queue_id) DO UPDATE SET
                 session_json = excluded.session_json,
                 updated_at = excluded.updated_at",
            params![rec.queue_id, json, rec.updated_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_queue(&self, queue_id: &str) -> Result<(), String> {
        let job_ids: Vec<String> = {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            let mut stmt = conn
                .prepare("SELECT id FROM jobs WHERE queue_id = ?1")
                .map_err(|e| e.to_string())?;
            let ids = stmt
                .query_map(params![queue_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect::<Vec<_>>();
            drop(stmt);
            conn.execute("DELETE FROM queues WHERE id = ?1", params![queue_id])
                .map_err(|e| e.to_string())?;
            ids
        };
        let _ = crate::cache::purge_owner(self, "queue", queue_id);
        for jid in &job_ids {
            let _ = crate::cache::purge_owner(self, "job", jid);
        }
        Ok(())
    }

    pub fn list_jobs_for_queue(&self, queue_id: &str) -> Result<Vec<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs WHERE queue_id = ?1 ORDER BY position ASC, created_at ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, params![queue_id])
    }

    /// Return all non-listed (queued, active, completed, failed, interrupted) jobs for a queue,
    /// used so paged snapshots never omit queued items beyond the initial page.
    pub fn list_queued_jobs_for_queue(&self, queue_id: &str) -> Result<Vec<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status IN ('encoded', 'canceled')
                               AND ja.partial_path IS NOT NULL
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs
                 WHERE queue_id = ?1
                   AND status != 'listed'
                   AND NOT (status = 'canceled' AND status_reason = 'Not selected')
                 ORDER BY position ASC, created_at ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, params![queue_id])
    }

    /// Returns all active/pending/attention jobs plus at most `terminal_limit` recent terminal jobs.
    pub fn list_queued_jobs_for_queue_bounded(
        &self,
        queue_id: &str,
        terminal_limit: usize,
    ) -> Result<Vec<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs
                 WHERE queue_id = ?1
                   AND (
                       status IN ('ready', 'queued', 'probing', 'encoding', 'verifying', 'publishing', 'needs_attention', 'interrupted')
                       OR id IN (
                           SELECT id FROM jobs
                           WHERE queue_id = ?1
                             AND status IN ('completed', 'failed', 'canceled', 'below_savings_target')
                             AND NOT (status = 'canceled' AND status_reason = 'Not selected')
                           ORDER BY COALESCE(completed_at, updated_at) DESC, position DESC
                           LIMIT ?2
                       )
                   )
                 ORDER BY position ASC, created_at ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, params![queue_id, terminal_limit as i64])
    }

    /// Paths-only query across all queues for output reservation checks without decoding JSON blobs.
    pub fn list_all_destination_paths(&self) -> Result<std::collections::HashSet<String>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT destination_path FROM jobs")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut out = std::collections::HashSet::new();
        for p in rows.flatten() {
            out.insert(p.to_ascii_lowercase());
        }
        Ok(out)
    }

    /// Fetches full JobRecords only for the requested job IDs (chunked safely under SQLite param limits).
    pub fn list_jobs_by_ids(&self, job_ids: &[String]) -> Result<Vec<JobRecord>, String> {
        if job_ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(job_ids.len());
        for chunk in job_ids.chunks(400) {
            let placeholders: String = (0..chunk.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs
                 WHERE id IN ({placeholders})"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let params_vec: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let batch = Self::collect_jobs(&mut stmt, params_vec.as_slice())?;
            out.extend(batch);
        }
        Ok(out)
    }

    /// Fetches only Completed jobs for a single queue (avoiding full-DB scans during cleanup review).
    pub fn list_completed_jobs_for_queue(&self, queue_id: &str) -> Result<Vec<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs
                 WHERE queue_id = ?1 AND status = 'completed'
                 ORDER BY position ASC, created_at ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, params![queue_id])
    }

    /// Targeted cross-queue lookup: fetches only jobs referencing any of `source_paths` (case-insensitive)
    /// or any of `file_ids` (via JSON extract on `source_fingerprint_json`), avoiding decoding the full DB.
    pub fn list_jobs_referencing_sources(
        &self,
        source_paths: &[String],
        file_ids: &[String],
    ) -> Result<Vec<JobRecord>, String> {
        if source_paths.is_empty() && file_ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();

        for chunk in source_paths.chunks(300) {
            let lowered: Vec<String> = chunk.iter().map(|s| s.to_ascii_lowercase()).collect();
            let placeholders: String = (0..lowered.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        NULL AS active_staged_path,
                        NULL AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs
                 WHERE LOWER(source_path) IN ({placeholders})"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let params_vec: Vec<&dyn rusqlite::ToSql> =
                lowered.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            for j in Self::collect_jobs(&mut stmt, params_vec.as_slice())? {
                if seen.insert(j.id.clone()) {
                    out.push(j);
                }
            }
        }

        for chunk in file_ids.chunks(300) {
            let placeholders: String = (0..chunk.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        NULL AS active_staged_path,
                        NULL AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs
                 WHERE source_fingerprint_json IS NOT NULL
                   AND json_extract(source_fingerprint_json, '$.file_id') IN ({placeholders})"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let params_vec: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            for j in Self::collect_jobs(&mut stmt, params_vec.as_slice())? {
                if seen.insert(j.id.clone()) {
                    out.push(j);
                }
            }
        }

        Ok(out)
    }

    /// Fetches only Ready/Queued jobs in a queue for preflight and consent checks.
    pub fn list_ready_or_queued_jobs_for_queue(
        &self,
        queue_id: &str,
    ) -> Result<Vec<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        NULL AS active_staged_path,
                        NULL AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs
                 WHERE queue_id = ?1 AND status IN ('ready', 'queued')
                 ORDER BY position ASC, created_at ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, params![queue_id])
    }

    /// Lightweight scheduler candidate lookup using the partial pending index without decoding probe/plan JSON.
    pub fn list_pending_candidates_for_queue(
        &self,
        queue_id: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<PendingJobCandidate>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, dest_volume_id, recipe_json,
                        COALESCE(json_extract(plan_json, '$.is_ready'), 0)
                 FROM jobs
                 WHERE queue_id = ?1 AND status IN ('ready', 'queued')
                 ORDER BY position ASC, created_at ASC, id ASC
                 LIMIT ?2 OFFSET ?3",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![queue_id, limit as i64, offset as i64], |r| {
                let id: String = r.get(0)?;
                let dest_volume_id: Option<String> = r.get(1)?;
                let recipe_json: String = r.get(2)?;
                let is_ready_i: i64 = r.get(3)?;
                Ok((id, dest_volume_id, recipe_json, is_ready_i != 0))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (id, dest_volume_id, recipe_json, plan_is_ready) =
                row.map_err(|e| e.to_string())?;
            let recipe: EncodeRecipe = serde_json::from_str(&recipe_json)
                .unwrap_or_else(|_| EncodeRecipe::archive_balanced_default());
            out.push(PendingJobCandidate {
                id,
                dest_volume_id,
                recipe,
                plan_is_ready,
            });
        }
        Ok(out)
    }

    pub fn list_all_jobs(&self) -> Result<Vec<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs ORDER BY queue_id ASC, position ASC",
            )
            .map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, [])
    }

    /// Returns only job rows that launch reconciliation inspects (active states,
    /// legacy `'Not selected'` canceled rows, and optionally `'interrupted'` rows
    /// when auto-retry on launch is enabled), avoiding full-table JSON decoding.
    pub fn list_jobs_for_launch_reconcile(
        &self,
        include_interrupted: bool,
    ) -> Result<Vec<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let where_clause = if include_interrupted {
            "WHERE status IN ('probing', 'encoding', 'verifying', 'publishing', 'interrupted')
                OR (status = 'canceled' AND status_reason = 'Not selected')"
        } else {
            "WHERE status IN ('probing', 'encoding', 'verifying', 'publishing')
                OR (status = 'canceled' AND status_reason = 'Not selected')"
        };
        let sql = format!(
            "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                    source_root, source_fingerprint_json, destination_path, dest_volume_id,
                    recipe_json, compat_overrides_json, status, status_reason,
                    probe_json, plan_json, input_bytes, output_bytes, error_stage,
                    error_message, diagnostics, cleanup_policy, cleanup_outcome,
                    cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                    min_savings_pct, tool_versions, current_attempt_id, created_at,
                    updated_at, completed_at, output_fingerprint_json,
                    output_mode, replace_behavior,
                    COALESCE(
                        (SELECT pi.staged_path FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1),
                        (SELECT ja.partial_path FROM job_attempts ja
                         WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                         ORDER BY ja.started_at DESC LIMIT 1)
                    ) AS active_staged_path,
                    (SELECT pi.staged_size FROM publish_intents pi
                     WHERE pi.job_id = jobs.id
                       AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                     ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                    min_savings_mb,
                    encode_elapsed_secs
             FROM jobs
             {where_clause}
             ORDER BY queue_id ASC, position ASC"
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, [])
    }

    /// Fast indexed check for `(has_waiting_ready, has_unconsented_waiting)` in an Encode tab,
    /// avoiding full-queue row deserialization during startup reconciliation.
    pub fn queue_launch_readiness_flags(&self, queue_id: &str) -> Result<(bool, bool), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let has_waiting_ready: bool = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM jobs
                    WHERE queue_id = ?1 AND status IN ('ready', 'queued')
                    LIMIT 1
                 )",
                params![queue_id],
                |r| r.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .map_err(|e| e.to_string())?;
        if !has_waiting_ready {
            return Ok((false, false));
        }
        let has_unconsented_waiting: bool = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM jobs
                    WHERE queue_id = ?1 AND status IN ('ready', 'queued') AND consent_id IS NULL
                    LIMIT 1
                 )",
                params![queue_id],
                |r| r.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .map_err(|e| e.to_string())?;
        Ok((has_waiting_ready, has_unconsented_waiting))
    }

    pub fn list_tab_job_summaries(
        &self,
    ) -> Result<std::collections::HashMap<String, TabJobSummary>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT queue_id,
                        COUNT(*),
                        COALESCE(SUM(input_bytes), 0),
                        SUM(CASE WHEN status = 'encoding' THEN 1 ELSE 0 END),
                        SUM(CASE WHEN status IN ('encoding', 'verifying', 'publishing') THEN 1 ELSE 0 END),
                        SUM(CASE WHEN (
                            status IN ('queued', 'probing', 'ready', 'encoding', 'verifying', 'publishing', 'completed', 'below_savings_target', 'failed', 'interrupted')
                            OR (status = 'canceled' AND COALESCE(status_reason, '') != 'Not selected')
                            OR (status = 'needs_attention' AND (
                                COALESCE(error_stage, '') IN ('encoding', 'verifying', 'publishing', 'confirm_replace')
                                OR EXISTS (SELECT 1 FROM publish_intents pi WHERE pi.job_id = jobs.id AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation'))
                                OR EXISTS (SELECT 1 FROM job_attempts ja WHERE ja.job_id = jobs.id AND ja.status = 'encoded' AND ja.partial_path IS NOT NULL)
                            ))
                        ) THEN 1 ELSE 0 END),
                        COALESCE(SUM(CASE WHEN (
                            status IN ('queued', 'probing', 'ready', 'encoding', 'verifying', 'publishing', 'completed', 'below_savings_target', 'failed', 'interrupted')
                            OR (status = 'canceled' AND COALESCE(status_reason, '') != 'Not selected')
                            OR (status = 'needs_attention' AND (
                                COALESCE(error_stage, '') IN ('encoding', 'verifying', 'publishing', 'confirm_replace')
                                OR EXISTS (SELECT 1 FROM publish_intents pi WHERE pi.job_id = jobs.id AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation'))
                                OR EXISTS (SELECT 1 FROM job_attempts ja WHERE ja.job_id = jobs.id AND ja.status = 'encoded' AND ja.partial_path IS NOT NULL)
                            ))
                        ) THEN input_bytes ELSE 0 END), 0),
                        SUM(CASE WHEN status IN ('completed', 'below_savings_target') THEN 1 ELSE 0 END),
                        COALESCE(SUM(CASE WHEN status IN ('completed', 'below_savings_target') THEN input_bytes ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status IN ('encoding', 'verifying', 'publishing') THEN input_bytes ELSE 0 END), 0)
                 FROM jobs
                 GROUP BY queue_id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    TabJobSummary {
                        total_count: r.get::<_, i64>(1)?.max(0) as usize,
                        total_bytes: r.get::<_, i64>(2)?.max(0) as u64,
                        encoding_count: r.get::<_, i64>(3)?.max(0) as usize,
                        active_count: r.get::<_, i64>(4)?.max(0) as usize,
                        queued_count: r.get::<_, i64>(5)?.max(0) as usize,
                        queued_bytes: r.get::<_, i64>(6)?.max(0) as u64,
                        done_count: r.get::<_, i64>(7)?.max(0) as usize,
                        done_bytes: r.get::<_, i64>(8)?.max(0) as u64,
                        active_bytes: r.get::<_, i64>(9)?.max(0) as u64,
                        sources: Vec::new(),
                    },
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (qid, summary) = row.map_err(|e| e.to_string())?;
            out.insert(qid, summary);
        }

        // Aggregate all attached folders & individual files per tab directly in SQLite
        // so paged tabs (e.g. >500 items) still list every added source.
        let mut src_stmt = conn
            .prepare(
                "SELECT queue_id,
                        CASE
                            WHEN source_root IS NOT NULL AND TRIM(source_root) != '' THEN source_root
                            ELSE source_path
                        END AS src_key,
                        CASE
                            WHEN source_root IS NOT NULL AND TRIM(source_root) != '' THEN 'folder'
                            ELSE 'file'
                        END AS src_kind,
                        COUNT(*),
                        COALESCE(SUM(input_bytes), 0)
                 FROM jobs
                 GROUP BY queue_id, src_key, src_kind
                 ORDER BY CASE WHEN src_kind = 'folder' THEN 0 ELSE 1 END, COALESCE(SUM(input_bytes), 0) DESC",
            )
            .map_err(|e| e.to_string())?;
        let src_rows = src_stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    crate::models::TabSourceSummary {
                        path: r.get::<_, String>(1)?,
                        kind: r.get::<_, String>(2)?,
                        count: r.get::<_, i64>(3)?.max(0) as usize,
                        bytes: r.get::<_, i64>(4)?.max(0) as u64,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in src_rows {
            let (qid, src) = row.map_err(|e| e.to_string())?;
            if let Some(summary) = out.get_mut(&qid) {
                summary.sources.push(src);
            }
        }
        Ok(out)
    }

    pub fn list_jobs_for_queue_page(
        &self,
        queue_id: &str,
        sort_by: &str,
        sort_desc: bool,
        search: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<JobRecord>, usize, u64), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let order_col = match sort_by {
            "size" => "input_bytes",
            "name" | "file" => "source_rel_path",
            "status" => "status",
            _ => "position",
        };
        let order_dir = if sort_desc { "DESC" } else { "ASC" };
        let clean_search = search.map(str::trim).filter(|s| !s.is_empty());

        let (total_count, total_bytes): (usize, u64) = if let Some(q) = clean_search {
            let pat = format!("%{}%", q.to_lowercase());
            let (c, b): (i64, i64) = conn
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(input_bytes), 0) FROM jobs
                     WHERE queue_id = ?1 AND (LOWER(source_rel_path) LIKE ?2 OR LOWER(source_path) LIKE ?2)",
                    params![queue_id, pat],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|e| e.to_string())?;
            (c.max(0) as usize, b.max(0) as u64)
        } else {
            let (c, b): (i64, i64) = conn
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(input_bytes), 0) FROM jobs WHERE queue_id = ?1",
                    params![queue_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|e| e.to_string())?;
            (c.max(0) as usize, b.max(0) as u64)
        };

        let select_cols = "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs";

        let items = if let Some(q) = clean_search {
            let pat = format!("%{}%", q.to_lowercase());
            let sql = format!(
                "{select_cols} WHERE queue_id = ?1 AND (LOWER(source_rel_path) LIKE ?2 OR LOWER(source_path) LIKE ?2) ORDER BY {order_col} {order_dir}, position ASC LIMIT ?3 OFFSET ?4"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            Self::collect_jobs(
                &mut stmt,
                params![queue_id, pat, limit as i64, offset as i64],
            )?
        } else {
            let sql = format!(
                "{select_cols} WHERE queue_id = ?1 ORDER BY {order_col} {order_dir}, position ASC LIMIT ?2 OFFSET ?3"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            Self::collect_jobs(&mut stmt, params![queue_id, limit as i64, offset as i64])?
        };

        Ok((items, total_count, total_bytes))
    }

    #[allow(clippy::type_complexity)]
    fn extract_probe_summary(
        probe: Option<&ProbeResult>,
    ) -> (
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<f64>,
        Option<i64>,
    ) {
        let Some(p) = probe else {
            return (None, None, None, None, None);
        };
        let v = p
            .streams
            .iter()
            .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0);
        let video_codec = v.map(|s| s.codec_name.clone());
        let video_width = v.and_then(|s| s.width).map(|w| w as i64);
        let video_height = v.and_then(|s| s.height).map(|h| h as i64);
        let duration_secs = p
            .format
            .duration_secs
            .or_else(|| v.and_then(|s| s.duration_secs));
        let bitrate_bps = p
            .format
            .bit_rate
            .or_else(|| v.and_then(|s| s.bit_rate))
            .map(|b| b as i64);
        (
            video_codec,
            video_width,
            video_height,
            duration_secs,
            bitrate_bps,
        )
    }

    pub fn list_job_rows_for_queue_page(
        &self,
        queue_id: &str,
        sort_by: &str,
        sort_desc: bool,
        search: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<JobListRow>, usize, u64), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let order_col = match sort_by {
            "size" => "input_bytes",
            "name" | "file" => "source_rel_path",
            "status" => "status",
            "codec" => "video_codec",
            "duration" => "duration_secs",
            "bitrate" => "bitrate_bps",
            _ => "position",
        };
        let order_dir = if sort_desc { "DESC" } else { "ASC" };
        let clean_search = search.map(str::trim).filter(|s| !s.is_empty());

        let (total_count, total_bytes): (usize, u64) = if let Some(q) = clean_search {
            let pat = format!("%{}%", q.to_lowercase());
            let (c, b): (i64, i64) = conn
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(input_bytes), 0) FROM jobs
                     WHERE queue_id = ?1 AND (LOWER(source_rel_path) LIKE ?2 OR LOWER(source_path) LIKE ?2)",
                    params![queue_id, pat],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|e| e.to_string())?;
            (c.max(0) as usize, b.max(0) as u64)
        } else {
            let (c, b): (i64, i64) = conn
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(input_bytes), 0) FROM jobs WHERE queue_id = ?1",
                    params![queue_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|e| e.to_string())?;
            (c.max(0) as usize, b.max(0) as u64)
        };

        let select_cols = "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        destination_path, status, status_reason, input_bytes, output_bytes,
                        error_stage, error_message, encode_elapsed_secs,
                        video_codec, video_width, video_height, duration_secs, bitrate_bps
                 FROM jobs";

        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<JobListRow> {
            let st_s: String = r.get(7)?;
            Ok(JobListRow {
                id: r.get(0)?,
                queue_id: r.get(1)?,
                batch_id: r.get(2)?,
                position: r.get(3)?,
                source_path: r.get(4)?,
                source_rel_path: r.get(5)?,
                destination_path: r.get(6)?,
                status: JobStatus::from_str(&st_s),
                status_reason: r.get(8)?,
                input_bytes: r.get::<_, i64>(9)?.max(0) as u64,
                output_bytes: r.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u64),
                error_stage: r.get(11)?,
                error_message: r.get(12)?,
                encode_elapsed_secs: r.get(13)?,
                video_codec: r.get(14)?,
                video_width: r.get::<_, Option<i64>>(15)?.map(|v| v.max(0) as u32),
                video_height: r.get::<_, Option<i64>>(16)?.map(|v| v.max(0) as u32),
                duration_secs: r.get(17)?,
                bitrate_bps: r.get::<_, Option<i64>>(18)?.map(|v| v.max(0) as u64),
            })
        };

        let items = if let Some(q) = clean_search {
            let pat = format!("%{}%", q.to_lowercase());
            let sql = format!(
                "{select_cols} WHERE queue_id = ?1 AND (LOWER(source_rel_path) LIKE ?2 OR LOWER(source_path) LIKE ?2) ORDER BY {order_col} {order_dir}, position ASC LIMIT ?3 OFFSET ?4"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let mapped = stmt
                .query_map(params![queue_id, pat, limit as i64, offset as i64], map_row)
                .map_err(|e| e.to_string())?;
            mapped
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            let sql = format!(
                "{select_cols} WHERE queue_id = ?1 ORDER BY {order_col} {order_dir}, position ASC LIMIT ?2 OFFSET ?3"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let mapped = stmt
                .query_map(params![queue_id, limit as i64, offset as i64], map_row)
                .map_err(|e| e.to_string())?;
            mapped
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };

        Ok((items, total_count, total_bytes))
    }

    pub fn get_tab_dir_mtimes(
        &self,
        queue_id: &str,
    ) -> Result<std::collections::HashMap<String, i64>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT dir_path, mtime_ns FROM tab_dir_mtimes WHERE queue_id = ?1")
            .map_err(|e| e.to_string())?;
        let mapped = stmt
            .query_map(params![queue_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(|e| e.to_string())?;
        let mut out = std::collections::HashMap::new();
        for (p, m) in mapped.flatten() {
            out.insert(p, m);
        }
        Ok(out)
    }

    pub fn replace_tab_dir_mtimes(
        &self,
        queue_id: &str,
        mtimes: &std::collections::HashMap<String, i64>,
    ) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM tab_dir_mtimes WHERE queue_id = ?1",
            params![queue_id],
        )
        .map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO tab_dir_mtimes (queue_id, dir_path, mtime_ns) VALUES (?1, ?2, ?3)",
                )
                .map_err(|e| e.to_string())?;
            for (dir_path, mtime_ns) in mtimes {
                stmt.execute(params![queue_id, dir_path, mtime_ns])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_active_encoding_jobs(&self) -> Result<Vec<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs WHERE status IN ('encoding', 'verifying', 'publishing') ORDER BY queue_id ASC, position ASC",
            )
            .map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, [])
    }

    pub fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, tool_versions, current_attempt_id, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        output_mode, replace_behavior,
                        COALESCE(
                            (SELECT pi.staged_path FROM publish_intents pi
                             WHERE pi.job_id = jobs.id
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                             ORDER BY pi.updated_at DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation')
                         ORDER BY pi.updated_at DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs WHERE id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut items = Self::collect_jobs(&mut stmt, params![job_id])?;
        Ok(items.pop())
    }

    fn collect_jobs<P: rusqlite::Params>(
        stmt: &mut rusqlite::Statement<'_>,
        p: P,
    ) -> Result<Vec<JobRecord>, String> {
        let rows = stmt
            .query_map(p, |r| {
                let fp_s: Option<String> = r.get(7)?;
                let rec_s: String = r.get(10)?;
                let ov_s: String = r.get(11)?;
                let st_s: String = r.get(12)?;
                let probe_s: Option<String> = r.get(14)?;
                let plan_s: Option<String> = r.get(15)?;
                let clean_p: String = r.get(21)?;
                let clean_o: String = r.get(22)?;
                let out_fp_s: Option<String> = r.get(33)?;
                let out_mode_s: Option<String> = r.get(34)?;
                let rep_beh_s: Option<String> = r.get(35)?;
                let staged_raw: Option<String> = r.get(36)?;
                let staged_sz_raw: Option<i64> = r.get(37)?;
                let min_savings_mb: f64 = r.get::<_, Option<f64>>(38)?.unwrap_or(0.0);
                let encode_elapsed_secs: Option<f64> = r.get(39)?;
                let staged_fs_len = staged_raw.as_deref().and_then(|p| {
                    std::fs::metadata(p)
                        .ok()
                        .filter(|m| m.is_file())
                        .map(|m| m.len())
                });
                let staged_exists = staged_fs_len.is_some();
                Ok(JobRecord {
                    id: r.get(0)?,
                    queue_id: r.get(1)?,
                    batch_id: r.get(2)?,
                    position: r.get(3)?,
                    source_path: r.get(4)?,
                    source_rel_path: r.get(5)?,
                    source_root: r.get(6)?,
                    source_fingerprint: fp_s.and_then(|s| serde_json::from_str(&s).ok()),
                    destination_path: r.get(8)?,
                    dest_volume_id: r.get(9)?,
                    output_mode: out_mode_s
                        .as_deref()
                        .map(OutputMode::from_str)
                        .unwrap_or_default(),
                    replace_behavior: rep_beh_s
                        .as_deref()
                        .map(ReplaceBehavior::from_str)
                        .unwrap_or_default(),
                    staged_path: if staged_exists { staged_raw } else { None },
                    staged_bytes: if staged_exists {
                        staged_sz_raw
                            .map(|v| v.max(0) as u64)
                            .filter(|&v| v > 0)
                            .or(staged_fs_len)
                    } else {
                        None
                    },
                    recipe: serde_json::from_str(&rec_s)
                        .unwrap_or_else(|_| EncodeRecipe::archive_balanced_default()),
                    compat_overrides: serde_json::from_str(&ov_s).unwrap_or_default(),
                    status: JobStatus::from_str(&st_s),
                    status_reason: r.get(13)?,
                    probe: probe_s.and_then(|s| serde_json::from_str(&s).ok()),
                    plan: plan_s.and_then(|s| serde_json::from_str(&s).ok()),
                    input_bytes: r.get::<_, i64>(16)? as u64,
                    output_bytes: r.get::<_, Option<i64>>(17)?.map(|v| v as u64),
                    output_fingerprint: out_fp_s.and_then(|s| serde_json::from_str(&s).ok()),
                    error_stage: r.get(18)?,
                    error_message: r.get(19)?,
                    diagnostics: r.get(20)?,
                    cleanup_policy: serde_json::from_str(&format!("\"{clean_p}\""))
                        .unwrap_or(CleanupPolicy::KeepOriginals),
                    cleanup_outcome: CleanupOutcome::from_str(&clean_o),
                    cleanup_error: r.get(23)?,
                    consent_id: r.get(24)?,
                    full_decode_verified: r.get::<_, i64>(25)? != 0,
                    min_savings_enabled: r.get::<_, i64>(26)? != 0,
                    min_savings_pct: r.get(27)?,
                    min_savings_mb,
                    tool_versions: r.get(28)?,
                    current_attempt_id: r.get(29)?,
                    encode_elapsed_secs,
                    created_at: r.get(30)?,
                    updated_at: r.get(31)?,
                    completed_at: r.get(32)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn upsert_job(&self, j: &JobRecord) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let fp_s = j
            .source_fingerprint
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        let out_fp_s = j
            .output_fingerprint
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        let rec_s = serde_json::to_string(&j.recipe).map_err(|e| e.to_string())?;
        let ov_s = serde_json::to_string(&j.compat_overrides).map_err(|e| e.to_string())?;
        let probe_s = j
            .probe
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        let plan_s = j
            .plan
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        let clean_p = serde_json::to_string(&j.cleanup_policy)
            .map_err(|e| e.to_string())?
            .trim_matches('"')
            .to_string();

        let (video_codec, video_width, video_height, duration_secs, bitrate_bps) =
            Self::extract_probe_summary(j.probe.as_ref());
        conn.execute(
            "INSERT INTO jobs (
                id, queue_id, batch_id, position, source_path, source_rel_path,
                source_root, source_fingerprint_json, destination_path, dest_volume_id,
                output_mode, replace_behavior,
                recipe_json, compat_overrides_json, status, status_reason,
                probe_json, plan_json, input_bytes, output_bytes, error_stage,
                error_message, diagnostics, cleanup_policy, cleanup_outcome,
                cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                min_savings_pct, min_savings_mb, tool_versions, current_attempt_id, encode_elapsed_secs, created_at,
                updated_at, completed_at, output_fingerprint_json,
                video_codec, video_width, video_height, duration_secs, bitrate_bps
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                ?11, ?12,
                ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22,
                ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32,
                ?33, ?34, ?35, ?36, ?37, ?38,
                ?39, ?40, ?41, ?42, ?43
            )
            ON CONFLICT(id) DO UPDATE SET
                queue_id = excluded.queue_id,
                batch_id = excluded.batch_id,
                position = excluded.position,
                source_path = excluded.source_path,
                source_rel_path = excluded.source_rel_path,
                source_root = excluded.source_root,
                source_fingerprint_json = excluded.source_fingerprint_json,
                destination_path = excluded.destination_path,
                dest_volume_id = excluded.dest_volume_id,
                output_mode = excluded.output_mode,
                replace_behavior = excluded.replace_behavior,
                recipe_json = excluded.recipe_json,
                compat_overrides_json = excluded.compat_overrides_json,
                status = excluded.status,
                status_reason = excluded.status_reason,
                probe_json = excluded.probe_json,
                plan_json = excluded.plan_json,
                input_bytes = excluded.input_bytes,
                output_bytes = excluded.output_bytes,
                error_stage = excluded.error_stage,
                error_message = excluded.error_message,
                diagnostics = excluded.diagnostics,
                cleanup_policy = excluded.cleanup_policy,
                cleanup_outcome = excluded.cleanup_outcome,
                cleanup_error = excluded.cleanup_error,
                consent_id = excluded.consent_id,
                full_decode_verified = excluded.full_decode_verified,
                min_savings_enabled = excluded.min_savings_enabled,
                min_savings_pct = excluded.min_savings_pct,
                min_savings_mb = excluded.min_savings_mb,
                tool_versions = excluded.tool_versions,
                current_attempt_id = excluded.current_attempt_id,
                encode_elapsed_secs = excluded.encode_elapsed_secs,
                updated_at = excluded.updated_at,
                completed_at = excluded.completed_at,
                output_fingerprint_json = excluded.output_fingerprint_json,
                video_codec = excluded.video_codec,
                video_width = excluded.video_width,
                video_height = excluded.video_height,
                duration_secs = excluded.duration_secs,
                bitrate_bps = excluded.bitrate_bps",
            params![
                j.id,
                j.queue_id,
                j.batch_id,
                j.position,
                j.source_path,
                j.source_rel_path,
                j.source_root,
                fp_s,
                j.destination_path,
                j.dest_volume_id,
                j.output_mode.as_str(),
                j.replace_behavior.as_str(),
                rec_s,
                ov_s,
                j.status.as_str(),
                j.status_reason,
                probe_s,
                plan_s,
                j.input_bytes as i64,
                j.output_bytes.map(|v| v as i64),
                j.error_stage,
                j.error_message,
                j.diagnostics,
                clean_p,
                j.cleanup_outcome.as_str(),
                j.cleanup_error,
                j.consent_id,
                j.full_decode_verified as i64,
                j.min_savings_enabled as i64,
                j.min_savings_pct,
                j.min_savings_mb,
                j.tool_versions,
                j.current_attempt_id,
                j.encode_elapsed_secs,
                j.created_at,
                j.updated_at,
                j.completed_at,
                out_fp_s,
                video_codec,
                video_width,
                video_height,
                duration_secs,
                bitrate_bps,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Atomically rebind a set of sibling rows after identity-based queue rescan.
    /// Returns `false` if any row was deleted/changed or became active while hashes were read.
    /// Only source location/fingerprint fields are updated; all scheduler/history fields survive.
    pub fn relink_rescan_reference_group(
        &self,
        updates: &[RescanJobReferenceUpdate],
        candidate: &SourceFingerprint,
    ) -> Result<bool, String> {
        if updates.is_empty() {
            return Ok(false);
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let updating_ids: HashSet<&str> = updates
            .iter()
            .map(|update| update.job_id.as_str())
            .collect();

        // A different live job must not begin using this candidate while we bind to it.
        let mut candidate_conflict = false;
        {
            let mut stmt = tx
                .prepare("SELECT id, source_path, destination_path, source_fingerprint_json, output_fingerprint_json FROM jobs WHERE status IN ('probing','encoding','verifying','publishing')")
                .map_err(|e| e.to_string())?;
            let active_rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                    ))
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            for (id, source_path, destination_path, source_fp_json, output_fp_json) in active_rows {
                if updating_ids.contains(id.as_str()) {
                    continue;
                }
                let target_path = updates[0]
                    .new_source_path
                    .as_deref()
                    .or(updates[0].new_destination_path.as_deref())
                    .unwrap_or_default();
                let same_path = source_path == target_path || destination_path == target_path;
                let same_identity = [source_fp_json.as_deref(), output_fp_json.as_deref()]
                    .into_iter()
                    .flatten()
                    .filter_map(|json| serde_json::from_str::<SourceFingerprint>(json).ok())
                    .any(|fp| {
                        fp.volume_id == candidate.volume_id && fp.file_id == candidate.file_id
                    });
                if same_path || same_identity {
                    candidate_conflict = true;
                    break;
                }
            }
        }
        if candidate_conflict {
            tx.rollback().map_err(|e| e.to_string())?;
            return Ok(false);
        }

        let now = chrono::Utc::now().timestamp();
        for update in updates {
            let expected_source_json = update
                .expected_source_fingerprint
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|e| e.to_string())?;
            let new_source_json = update
                .new_source_fingerprint
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|e| e.to_string())?;
            let expected_output_json = update
                .expected_output_fingerprint
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|e| e.to_string())?;
            let new_output_json = update
                .new_output_fingerprint
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|e| e.to_string())?;
            let changed = tx
                .execute(
                    "UPDATE jobs SET
                        source_path = COALESCE(?1, source_path),
                        source_rel_path = COALESCE(?2, source_rel_path),
                        source_root = COALESCE(?3, source_root),
                        source_fingerprint_json = COALESCE(?4, source_fingerprint_json),
                        destination_path = COALESCE(?5, destination_path),
                        output_fingerprint_json = COALESCE(?6, output_fingerprint_json),
                        updated_at = ?7
                     WHERE id = ?8 AND source_path = ?9
                       AND source_fingerprint_json IS ?10
                       AND destination_path = ?11
                       AND output_fingerprint_json IS ?12
                       AND status NOT IN ('probing','encoding','verifying','publishing')",
                    params![
                        update.new_source_path,
                        update.new_source_rel_path,
                        update.new_source_root,
                        new_source_json,
                        update.new_destination_path,
                        new_output_json,
                        now,
                        update.job_id,
                        update.old_source_path,
                        expected_source_json,
                        update.old_destination_path,
                        expected_output_json,
                    ],
                )
                .map_err(|e| e.to_string())?;
            if changed != 1 {
                tx.rollback().map_err(|e| e.to_string())?;
                return Ok(false);
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// Claim a ready queue row before handing it to a worker. The Probing state is
    /// visible to concurrent rescan reconciliation, closing the selection-to-dispatch race.
    pub fn claim_job_for_dispatch(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        let changed = {
            let conn = self.lock_conn()?;
            conn.execute(
                "UPDATE jobs SET status = 'probing', updated_at = ?1
                 WHERE id = ?2 AND status IN ('ready','queued')",
                params![Utc::now().timestamp(), job_id],
            )
            .map_err(|e| e.to_string())?
        };
        if changed != 1 {
            return Ok(None);
        }
        self.get_job(job_id)
    }

    pub fn release_job_dispatch_claim(&self, job_id: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE jobs SET status = 'ready', updated_at = ?1 WHERE id = ?2 AND status = 'probing'",
            params![Utc::now().timestamp(), job_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_job(&self, job_id: &str) -> Result<(), String> {
        {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            conn.execute("DELETE FROM jobs WHERE id = ?1", params![job_id])
                .map_err(|e| e.to_string())?;
        }
        let _ = crate::cache::purge_owner(self, "job", job_id);
        Ok(())
    }

    pub fn upsert_jobs_batch(&self, jobs: &[JobRecord]) -> Result<(), String> {
        if jobs.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO jobs (
                        id, queue_id, batch_id, position, source_path, source_rel_path,
                        source_root, source_fingerprint_json, destination_path, dest_volume_id,
                        output_mode, replace_behavior,
                        recipe_json, compat_overrides_json, status, status_reason,
                        probe_json, plan_json, input_bytes, output_bytes, error_stage,
                        error_message, diagnostics, cleanup_policy, cleanup_outcome,
                        cleanup_error, consent_id, full_decode_verified, min_savings_enabled,
                        min_savings_pct, min_savings_mb, tool_versions, current_attempt_id, encode_elapsed_secs, created_at,
                        updated_at, completed_at, output_fingerprint_json,
                        video_codec, video_width, video_height, duration_secs, bitrate_bps
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                        ?11, ?12,
                        ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22,
                        ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32,
                        ?33, ?34, ?35, ?36, ?37, ?38,
                        ?39, ?40, ?41, ?42, ?43
                    )
                    ON CONFLICT(id) DO UPDATE SET
                        queue_id = excluded.queue_id,
                        batch_id = excluded.batch_id,
                        position = excluded.position,
                        source_path = excluded.source_path,
                        source_rel_path = excluded.source_rel_path,
                        source_root = excluded.source_root,
                        source_fingerprint_json = excluded.source_fingerprint_json,
                        destination_path = excluded.destination_path,
                        dest_volume_id = excluded.dest_volume_id,
                        output_mode = excluded.output_mode,
                        replace_behavior = excluded.replace_behavior,
                        recipe_json = excluded.recipe_json,
                        compat_overrides_json = excluded.compat_overrides_json,
                        status = excluded.status,
                        status_reason = excluded.status_reason,
                        probe_json = excluded.probe_json,
                        plan_json = excluded.plan_json,
                        input_bytes = excluded.input_bytes,
                        output_bytes = excluded.output_bytes,
                        error_stage = excluded.error_stage,
                        error_message = excluded.error_message,
                        diagnostics = excluded.diagnostics,
                        cleanup_policy = excluded.cleanup_policy,
                        cleanup_outcome = excluded.cleanup_outcome,
                        cleanup_error = excluded.cleanup_error,
                        consent_id = excluded.consent_id,
                        full_decode_verified = excluded.full_decode_verified,
                        min_savings_enabled = excluded.min_savings_enabled,
                        min_savings_pct = excluded.min_savings_pct,
                        min_savings_mb = excluded.min_savings_mb,
                        tool_versions = excluded.tool_versions,
                        current_attempt_id = excluded.current_attempt_id,
                        encode_elapsed_secs = excluded.encode_elapsed_secs,
                        updated_at = excluded.updated_at,
                        completed_at = excluded.completed_at,
                        output_fingerprint_json = excluded.output_fingerprint_json,
                        video_codec = excluded.video_codec,
                        video_width = excluded.video_width,
                        video_height = excluded.video_height,
                        duration_secs = excluded.duration_secs,
                        bitrate_bps = excluded.bitrate_bps",
                )
                .map_err(|e| e.to_string())?;
            for j in jobs {
                let (video_codec, video_width, video_height, duration_secs, bitrate_bps) =
                    Self::extract_probe_summary(j.probe.as_ref());
                let fp_s = j
                    .source_fingerprint
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let out_fp_s = j
                    .output_fingerprint
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let rec_s = serde_json::to_string(&j.recipe).map_err(|e| e.to_string())?;
                let ov_s = serde_json::to_string(&j.compat_overrides).map_err(|e| e.to_string())?;
                let probe_s = j
                    .probe
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let plan_s = j
                    .plan
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let clean_p = serde_json::to_string(&j.cleanup_policy)
                    .map_err(|e| e.to_string())?
                    .trim_matches('"')
                    .to_string();
                stmt.execute(params![
                    j.id,
                    j.queue_id,
                    j.batch_id,
                    j.position,
                    j.source_path,
                    j.source_rel_path,
                    j.source_root,
                    fp_s,
                    j.destination_path,
                    j.dest_volume_id,
                    j.output_mode.as_str(),
                    j.replace_behavior.as_str(),
                    rec_s,
                    ov_s,
                    j.status.as_str(),
                    j.status_reason,
                    probe_s,
                    plan_s,
                    j.input_bytes as i64,
                    j.output_bytes.map(|v| v as i64),
                    j.error_stage,
                    j.error_message,
                    j.diagnostics,
                    clean_p,
                    j.cleanup_outcome.as_str(),
                    j.cleanup_error,
                    j.consent_id,
                    j.full_decode_verified as i64,
                    j.min_savings_enabled as i64,
                    j.min_savings_pct,
                    j.min_savings_mb,
                    j.tool_versions,
                    j.current_attempt_id,
                    j.encode_elapsed_secs,
                    j.created_at,
                    j.updated_at,
                    j.completed_at,
                    out_fp_s,
                    video_codec,
                    video_width,
                    video_height,
                    duration_secs,
                    bitrate_bps,
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_jobs_batch(&self, job_ids: &[String]) -> Result<(), String> {
        if job_ids.is_empty() {
            return Ok(());
        }
        {
            let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            {
                let mut stmt = tx
                    .prepare("DELETE FROM jobs WHERE id = ?1")
                    .map_err(|e| e.to_string())?;
                for job_id in job_ids {
                    stmt.execute(params![job_id]).map_err(|e| e.to_string())?;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        for job_id in job_ids {
            let _ = crate::cache::purge_owner(self, "job", job_id);
        }
        Ok(())
    }

    pub fn reorder_jobs(&self, queue_id: &str, ordered_job_ids: &[String]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for (idx, job_id) in ordered_job_ids.iter().enumerate() {
            tx.execute(
                "UPDATE jobs SET position = ?1 WHERE id = ?2 AND queue_id = ?3",
                params![idx as i64, job_id, queue_id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn next_job_position(&self, queue_id: &str) -> Result<i64, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let max_pos: Option<i64> = conn
            .query_row(
                "SELECT MAX(position) FROM jobs WHERE queue_id = ?1",
                params![queue_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(max_pos.map(|p| p + 1).unwrap_or(0))
    }

    /// Shift all jobs in `queue_id` with `position > after_position` down by +1
    /// so a newly inserted job can occupy `after_position + 1` directly underneath.
    pub fn shift_job_positions_after(
        &self,
        queue_id: &str,
        after_position: i64,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE jobs SET position = position + 1 WHERE queue_id = ?1 AND position > ?2",
            params![queue_id, after_position],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Normalize a queue's potentially tied positions using scheduler tie order,
    /// then make one slot immediately after `job_id` for a retry variant.
    pub fn normalize_and_shift_positions_after_job(
        &self,
        queue_id: &str,
        job_id: &str,
    ) -> Result<i64, String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let ordered: Vec<(String, i64, i64)> = {
            let mut stmt = tx
                .prepare(
                    "SELECT id, position, created_at FROM jobs WHERE queue_id = ?1
                     ORDER BY position ASC, created_at ASC, id ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![queue_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            rows
        };
        let after_index = ordered
            .iter()
            .position(|(id, _, _)| id == job_id)
            .ok_or_else(|| "Job not found while updating queue order.".to_string())?;
        for (index, (id, _, _)) in ordered.iter().enumerate() {
            tx.execute(
                "UPDATE jobs SET position = ?1 WHERE id = ?2 AND queue_id = ?3",
                params![index as i64, id, queue_id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.execute(
            "UPDATE jobs SET position = position + 1 WHERE queue_id = ?1 AND position > ?2",
            params![queue_id, after_index as i64],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(after_index as i64)
    }

    pub fn record_attempt_start(
        &self,
        attempt_id: &str,
        job_id: &str,
        queue_id: &str,
        staging_dir: &str,
        partial_path: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT INTO job_attempts (attempt_id, job_id, queue_id, staging_dir, partial_path, started_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running')",
            params![attempt_id, job_id, queue_id, staging_dir, partial_path, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn record_attempt_finish(
        &self,
        attempt_id: &str,
        exit_code: Option<i32>,
        status: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "UPDATE job_attempts SET finished_at = ?1, exit_code = ?2, status = ?3 WHERE attempt_id = ?4",
            params![now, exit_code, status, attempt_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_stale_attempts(&self) -> Result<Vec<(String, String, String, String)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT attempt_id, job_id, staging_dir, partial_path FROM job_attempts WHERE status = 'running'",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_publish_intent(
        &self,
        intent_id: &str,
        job_id: &str,
        attempt_id: &str,
        staged_path: &str,
        staged_volume_id: &str,
        staged_file_id: &str,
        staged_size: u64,
        final_path: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT OR REPLACE INTO publish_intents (
                intent_id, job_id, attempt_id, staged_path, staged_volume_id,
                staged_file_id, staged_size, final_path, state, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?9)",
            params![
                intent_id,
                job_id,
                attempt_id,
                staged_path,
                staged_volume_id,
                staged_file_id,
                staged_size as i64,
                final_path,
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_publish_intent_state(
        &self,
        intent_id: &str,
        state: &str,
        final_path: Option<&str>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        if let Some(fp) = final_path {
            conn.execute(
                "UPDATE publish_intents SET state = ?1, final_path = ?2, updated_at = ?3 WHERE intent_id = ?4",
                params![state, fp, now, intent_id],
            )
            .map_err(|e| e.to_string())?;
        } else {
            conn.execute(
                "UPDATE publish_intents SET state = ?1, updated_at = ?2 WHERE intent_id = ?3",
                params![state, now, intent_id],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn list_pending_publish_intents(&self) -> Result<Vec<PublishIntentRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT intent_id, job_id, attempt_id, staged_path, staged_volume_id,
                        staged_file_id, staged_size, final_path, state
                 FROM publish_intents WHERE state = 'pending'",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(PublishIntentRecord {
                    intent_id: r.get(0)?,
                    job_id: r.get(1)?,
                    attempt_id: r.get(2)?,
                    staged_path: r.get(3)?,
                    staged_volume_id: r.get(4)?,
                    staged_file_id: r.get(5)?,
                    staged_size: r.get::<_, i64>(6)? as u64,
                    final_path: r.get(7)?,
                    state: r.get(8)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_latest_publish_intent_for_job(
        &self,
        job_id: &str,
    ) -> Result<Option<PublishIntentRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT intent_id, job_id, attempt_id, staged_path, staged_volume_id,
                    staged_file_id, staged_size, final_path, state
             FROM publish_intents
             WHERE job_id = ?1
             ORDER BY updated_at DESC
             LIMIT 1",
            params![job_id],
            |r| {
                Ok(PublishIntentRecord {
                    intent_id: r.get(0)?,
                    job_id: r.get(1)?,
                    attempt_id: r.get(2)?,
                    staged_path: r.get(3)?,
                    staged_volume_id: r.get(4)?,
                    staged_file_id: r.get(5)?,
                    staged_size: r.get::<_, i64>(6)? as u64,
                    final_path: r.get(7)?,
                    state: r.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn save_cleanup_consent(
        &self,
        consent_id: &str,
        queue_id: &str,
        batch_id: &str,
        source_manifest_json: &str,
        total_bytes: u64,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT INTO cleanup_consents (consent_id, queue_id, batch_id, source_manifest_json, total_bytes, approved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![consent_id, queue_id, batch_id, source_manifest_json, total_bytes as i64, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_cleanup_consent(
        &self,
        consent_id: &str,
    ) -> Result<Option<(String, String, String)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT queue_id, batch_id, source_manifest_json FROM cleanup_consents WHERE consent_id = ?1",
            params![consent_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn save_cleanup_intent(&self, intent: &CleanupIntentRecord) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT OR REPLACE INTO cleanup_intents (
                action_id, job_id, queue_id, batch_id, source_path, source_volume_id,
                source_file_id, source_size, verified_output_path, verified_output_file_id,
                consent_id, state, error_message, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                intent.action_id,
                intent.job_id,
                intent.queue_id,
                intent.batch_id,
                intent.source_path,
                intent.source_volume_id,
                intent.source_file_id,
                intent.source_size as i64,
                intent.verified_output_path,
                intent.verified_output_file_id,
                intent.consent_id,
                intent.state,
                intent.error_message,
                now,
                now,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_cleanup_intent(
        &self,
        action_id: &str,
        state: &str,
        error_message: Option<&str>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "UPDATE cleanup_intents SET state = ?1, error_message = ?2, updated_at = ?3 WHERE action_id = ?4",
            params![state, error_message, now, action_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_pending_cleanup_intents(&self) -> Result<Vec<CleanupIntentRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT action_id, job_id, queue_id, batch_id, source_path, source_volume_id,
                        source_file_id, source_size, verified_output_path, verified_output_file_id,
                        consent_id, state, error_message
                 FROM cleanup_intents WHERE state IN ('intent_created', 'executing')",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(CleanupIntentRecord {
                    action_id: r.get(0)?,
                    job_id: r.get(1)?,
                    queue_id: r.get(2)?,
                    batch_id: r.get(3)?,
                    source_path: r.get(4)?,
                    source_volume_id: r.get(5)?,
                    source_file_id: r.get(6)?,
                    source_size: r.get::<_, i64>(7)? as u64,
                    verified_output_path: r.get(8)?,
                    verified_output_file_id: r.get(9)?,
                    consent_id: r.get(10)?,
                    state: r.get(11)?,
                    error_message: r.get(12)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_volume_reserve(&self, volume_id: &str) -> Result<Option<u64>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let v: Option<i64> = conn
            .query_row(
                "SELECT reserve_bytes FROM volume_reserves WHERE volume_id = ?1",
                params![volume_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(v.map(|x| x.max(0) as u64))
    }

    pub fn set_volume_reserve(
        &self,
        volume_id: &str,
        mount_hint: &str,
        reserve_bytes: u64,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT OR REPLACE INTO volume_reserves (volume_id, mount_hint, reserve_bytes, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![volume_id, mount_hint, reserve_bytes as i64, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_volume_reserves(&self) -> Result<Vec<(String, String, u64)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT volume_id, mount_hint, reserve_bytes FROM volume_reserves")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)?.max(0) as u64))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_workspace_json<T: serde::de::DeserializeOwned + Default>(
        &self,
        key: &str,
    ) -> Result<T, String> {
        match self.get_setting::<String>(key)? {
            Some(raw) if !raw.trim().is_empty() => {
                Ok(serde_json::from_str(&raw).unwrap_or_default())
            }
            _ => Ok(T::default()),
        }
    }

    pub fn get_workspace_json_strict<T: serde::de::DeserializeOwned + Default>(
        &self,
        key: &str,
    ) -> Result<T, String> {
        match self.get_setting::<String>(key)? {
            Some(raw) if !raw.trim().is_empty() => serde_json::from_str(&raw)
                .map_err(|e| format!("Corrupted safety state in '{key}': {e}")),
            _ => Ok(T::default()),
        }
    }

    pub fn set_workspace_json<T: serde::Serialize>(
        &self,
        key: &str,
        val: &T,
    ) -> Result<(), String> {
        let raw = serde_json::to_string(val).map_err(|e| e.to_string())?;
        self.set_setting(key, &raw)
    }

    #[allow(clippy::type_complexity)]
    pub fn get_cached_file_hash(
        &self,
        path: &str,
        size_bytes: u64,
        mtime_ns: i64,
    ) -> Result<Option<(String, Option<String>, Option<String>)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT blake3_hex, sha256_hex, perceptual_json
             FROM tab_hash_cache
             WHERE path = ?1 AND size_bytes = ?2 AND mtime_ns = ?3",
            params![path, size_bytes as i64, mtime_ns],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn upsert_cached_file_hash(
        &self,
        path: &str,
        size_bytes: u64,
        mtime_ns: i64,
        blake3_hex: &str,
        sha256_hex: Option<&str>,
        perceptual_json: Option<&str>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO tab_hash_cache (path, size_bytes, mtime_ns, blake3_hex, sha256_hex, perceptual_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(path) DO UPDATE SET
                 size_bytes = excluded.size_bytes,
                 mtime_ns = excluded.mtime_ns,
                 blake3_hex = excluded.blake3_hex,
                 sha256_hex = COALESCE(excluded.sha256_hex, tab_hash_cache.sha256_hex),
                 perceptual_json = COALESCE(excluded.perceptual_json, tab_hash_cache.perceptual_json),
                 updated_at = excluded.updated_at",
            params![
                path,
                size_bytes as i64,
                mtime_ns,
                blake3_hex,
                sha256_hex,
                perceptual_json,
                Utc::now().timestamp()
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_hash_cache_stats(&self) -> Result<HashCacheStats, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let (cnt, sum_bytes, est_cache): (i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0),
                        COALESCE(SUM(LENGTH(path) + LENGTH(blake3_hex) + COALESCE(LENGTH(sha256_hex),0) + COALESCE(LENGTH(perceptual_json),0) + 64), 0)
                 FROM tab_hash_cache",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap_or((0, 0, 0));
        Ok(HashCacheStats {
            entry_count: cnt.max(0) as usize,
            total_hashed_bytes: sum_bytes.max(0) as u64,
            cache_bytes_estimate: est_cache.max(0) as u64,
        })
    }

    pub fn clear_hash_cache(&self) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let deleted = conn
            .execute("DELETE FROM tab_hash_cache", [])
            .map_err(|e| e.to_string())?;
        let _ = conn.execute("DELETE FROM fingerprints", []);
        Ok(deleted)
    }

    pub fn is_ai_extraction_cached(
        &self,
        file_key: &str,
        kind: &str,
        signature: &str,
        size_bytes: u64,
        mtime_ns: i64,
    ) -> Result<Option<usize>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let row: Option<i64> = conn
            .query_row(
                "SELECT result_count FROM ai_extraction_cache
                 WHERE file_key = ?1 AND kind = ?2 AND signature = ?3
                   AND size_bytes = ?4 AND mtime_ns = ?5",
                params![file_key, kind, signature, size_bytes as i64, mtime_ns],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(row.map(|c| c.max(0) as usize))
    }

    pub fn upsert_ai_extraction_cache(
        &self,
        file_key: &str,
        kind: &str,
        signature: &str,
        size_bytes: u64,
        mtime_ns: i64,
        result_count: usize,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO ai_extraction_cache
             (file_key, kind, signature, size_bytes, mtime_ns, result_count, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(file_key, kind) DO UPDATE SET
                 signature = excluded.signature,
                 size_bytes = excluded.size_bytes,
                 mtime_ns = excluded.mtime_ns,
                 result_count = excluded.result_count,
                 updated_at = excluded.updated_at",
            params![
                file_key,
                kind,
                signature,
                size_bytes as i64,
                mtime_ns,
                result_count as i64,
                Utc::now().timestamp()
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn clear_ai_extraction_cache(&self, kind: Option<&str>) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let deleted = if let Some(k) = kind {
            conn.execute(
                "DELETE FROM ai_extraction_cache WHERE kind = ?1",
                params![k],
            )
            .map_err(|e| e.to_string())?
        } else {
            conn.execute("DELETE FROM ai_extraction_cache", [])
                .map_err(|e| e.to_string())?
        };
        Ok(deleted)
    }

    pub fn save_reviewed_plan(
        &self,
        plan_id: &str,
        plan_kind: &str,
        queue_id: Option<&str>,
        payload_json: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT OR REPLACE INTO reviewed_action_plans
             (plan_id, plan_kind, queue_id, payload_json, state, created_at, consumed_at)
             VALUES (?1, ?2, ?3, ?4, 'reviewed', ?5, NULL)",
            params![plan_id, plan_kind, queue_id, payload_json, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn take_reviewed_plan(
        &self,
        plan_id: &str,
        expected_kind: &str,
    ) -> Result<(Option<String>, String), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let row: Option<(String, Option<String>, String, String)> = tx
            .query_row(
                "SELECT plan_kind, queue_id, payload_json, state
                 FROM reviewed_action_plans WHERE plan_id = ?1",
                params![plan_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some((kind, qid, payload, state)) = row else {
            return Err(
                "Reviewed action plan not found or expired. Run a fresh preview first.".to_string(),
            );
        };
        if kind != expected_kind {
            return Err(format!(
                "Plan type mismatch (expected {expected_kind}, got {kind})."
            ));
        }
        if state != "reviewed" {
            return Err(format!(
                "Action plan is no longer valid ({state}); run a fresh preview."
            ));
        }
        tx.execute(
            "UPDATE reviewed_action_plans SET state = 'consumed', consumed_at = ?1 WHERE plan_id = ?2",
            params![Utc::now().timestamp(), plan_id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((qid, payload))
    }

    pub fn invalidate_reviewed_plans_for_queue(&self, queue_id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE reviewed_action_plans SET state = 'stale'
             WHERE queue_id = ?1 AND state = 'reviewed'",
            params![queue_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn insert_file_op_journal_batch(&self, rows: &[FileOpJournalRecord]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for r in rows {
            tx.execute(
                "INSERT INTO file_op_journal (
                    op_id, item_idx, item_id, op_kind, phase, from_path, staging_path, to_path,
                    src_volume_id, src_file_id, src_size, src_head_hash, dst_file_id,
                    blake3_hash, cross_volume, error_message, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    r.op_id,
                    r.item_idx as i64,
                    r.item_id,
                    r.op_kind,
                    r.phase,
                    r.from_path,
                    r.staging_path,
                    r.to_path,
                    r.src_volume_id,
                    r.src_file_id,
                    r.src_size.map(|v| v as i64),
                    r.src_head_hash,
                    r.dst_file_id,
                    r.blake3_hash,
                    if r.cross_volume { 1 } else { 0 },
                    r.error_message,
                    Utc::now().timestamp(),
                ],
            )
            .map_err(|e| format!("Journal write failed: {e}"))?;
        }
        tx.commit()
            .map_err(|e| format!("Journal commit failed: {e}"))?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_file_op_journal_phase(
        &self,
        op_id: &str,
        item_idx: usize,
        phase: &str,
        staging_path: Option<&str>,
        dst_file_id: Option<&str>,
        blake3_hash: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE file_op_journal
             SET phase = ?1,
                 staging_path = COALESCE(?2, staging_path),
                 dst_file_id = COALESCE(?3, dst_file_id),
                 blake3_hash = COALESCE(?4, blake3_hash),
                 error_message = ?5,
                 updated_at = ?6
             WHERE op_id = ?7 AND item_idx = ?8",
            params![
                phase,
                staging_path,
                dst_file_id,
                blake3_hash,
                error_message,
                Utc::now().timestamp(),
                op_id,
                item_idx as i64
            ],
        )
        .map_err(|e| format!("Journal transition failed: {e}"))?;
        Ok(())
    }

    pub fn list_pending_file_op_journal(&self) -> Result<Vec<FileOpJournalRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT op_id, item_idx, item_id, op_kind, phase, from_path, staging_path, to_path,
                        src_volume_id, src_file_id, src_size, src_head_hash, dst_file_id,
                        blake3_hash, cross_volume, error_message
                 FROM file_op_journal
                 WHERE phase IN ('planned', 'staged', 'copied_verified', 'undo_staged')
                 ORDER BY updated_at ASC, item_idx ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(FileOpJournalRecord {
                    op_id: r.get(0)?,
                    item_idx: r.get::<_, i64>(1)? as usize,
                    item_id: r.get(2)?,
                    op_kind: r.get(3)?,
                    phase: r.get(4)?,
                    from_path: r.get(5)?,
                    staging_path: r.get(6)?,
                    to_path: r.get(7)?,
                    src_volume_id: r.get(8)?,
                    src_file_id: r.get(9)?,
                    src_size: r.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u64),
                    src_head_hash: r.get(11)?,
                    dst_file_id: r.get(12)?,
                    blake3_hash: r.get(13)?,
                    cross_volume: r.get::<_, i64>(14)? != 0,
                    error_message: r.get(15)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct FileOpJournalRecord {
    pub op_id: String,
    pub item_idx: usize,
    pub item_id: String,
    pub op_kind: String,
    pub phase: String,
    pub from_path: String,
    pub staging_path: Option<String>,
    pub to_path: String,
    pub src_volume_id: Option<String>,
    pub src_file_id: Option<String>,
    pub src_size: Option<u64>,
    pub src_head_hash: Option<String>,
    pub dst_file_id: Option<String>,
    pub blake3_hash: Option<String>,
    pub cross_volume: bool,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PublishIntentRecord {
    pub intent_id: String,
    pub job_id: String,
    pub attempt_id: String,
    pub staged_path: String,
    pub staged_volume_id: String,
    pub staged_file_id: String,
    pub staged_size: u64,
    pub final_path: String,
    pub state: String,
}

#[derive(Debug, Clone)]
pub struct CleanupIntentRecord {
    pub action_id: String,
    pub job_id: String,
    pub queue_id: String,
    pub batch_id: String,
    pub source_path: String,
    pub source_volume_id: String,
    pub source_file_id: String,
    pub source_size: u64,
    pub verified_output_path: String,
    pub verified_output_file_id: String,
    pub consent_id: Option<String>,
    pub state: String,
    pub error_message: Option<String>,
}

/// Compact scalar-only job row for high-speed virtualized UI tables (zero JSON blobs).
#[derive(Debug, Clone)]
pub struct JobRowSummary {
    pub id: String,
    pub queue_id: String,
    pub position: i64,
    pub source_path: String,
    pub source_rel_path: String,
    pub status: JobStatus,
    pub is_queued: bool,
    pub input_bytes: u64,
    pub output_bytes: Option<u64>,
    pub video_codec: String,
    pub video_width: Option<u32>,
    pub video_height: Option<u32>,
    pub duration_secs: Option<f64>,
    pub bitrate_bps: Option<u64>,
    pub created_at: i64,
}

impl JobRowSummary {
    pub fn filename_ref(&self) -> &str {
        self.source_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&self.source_path)
    }

    pub fn resolution_label(&self) -> String {
        match (self.video_width, self.video_height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => format!("{w}×{h}"),
            _ => "—".to_string(),
        }
    }

    pub fn bitrate_mbps(&self) -> Option<f64> {
        if let Some(br) = self.bitrate_bps {
            if br > 0 {
                return Some(br as f64 / 1_000_000.0);
            }
        }
        if let Some(dur) = self.duration_secs {
            if dur > 0.0 && self.input_bytes > 0 {
                return Some((self.input_bytes as f64 * 8.0) / (dur * 1_000_000.0));
            }
        }
        None
    }
}

impl Database {
    /// Lightweight scalar-only projection for virtualized UI tables (zero JSON deserialization).
    pub fn list_job_rows_for_queue(&self, queue_id: &str) -> Result<Vec<JobRowSummary>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, queue_id, position, source_path, source_rel_path, status,
                        input_bytes, output_bytes, video_codec, video_width, video_height,
                        duration_secs, bitrate_bps, created_at,
                        CASE WHEN (
                            status IN ('queued', 'probing', 'ready', 'encoding', 'verifying', 'publishing', 'completed', 'below_savings_target', 'failed', 'interrupted')
                            OR (status = 'canceled' AND COALESCE(status_reason, '') != 'Not selected')
                            OR (status = 'needs_attention' AND (
                                COALESCE(error_stage, '') IN ('encoding', 'verifying', 'publishing', 'confirm_replace')
                                OR EXISTS (SELECT 1 FROM publish_intents pi WHERE pi.job_id = jobs.id AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation'))
                                OR EXISTS (SELECT 1 FROM job_attempts ja WHERE ja.job_id = jobs.id AND ja.status = 'encoded' AND ja.partial_path IS NOT NULL)
                            ))
                        ) THEN 1 ELSE 0 END AS is_queued
                 FROM jobs
                 WHERE queue_id = ?1
                 ORDER BY position ASC, created_at ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![queue_id], |r| {
                let st_s: String = r.get(5)?;
                let video_codec = r
                    .get::<_, Option<String>>(8)?
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                Ok(JobRowSummary {
                    id: r.get(0)?,
                    queue_id: r.get(1)?,
                    position: r.get(2)?,
                    source_path: r.get(3)?,
                    source_rel_path: r.get(4)?,
                    status: JobStatus::from_str(&st_s),
                    is_queued: r.get::<_, i64>(14)? != 0,
                    input_bytes: r.get::<_, i64>(6)?.max(0) as u64,
                    output_bytes: r.get::<_, Option<i64>>(7)?.map(|v| v.max(0) as u64),
                    video_codec,
                    video_width: r.get::<_, Option<i64>>(9)?.map(|v| v.max(0) as u32),
                    video_height: r.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u32),
                    duration_secs: r.get(11)?,
                    bitrate_bps: r.get::<_, Option<i64>>(12)?.map(|v| v.max(0) as u64),
                    created_at: r.get(13)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_dir_scan_cache(
        &self,
        queue_id: &str,
    ) -> Result<std::collections::HashMap<String, i64>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT dir_path, mtime_ns FROM dir_scan_cache WHERE queue_id = ?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![queue_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(|e| e.to_string())?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (p, m) = row.map_err(|e| e.to_string())?;
            out.insert(p, m);
        }
        Ok(out)
    }

    pub fn upsert_dir_scan_cache(
        &self,
        queue_id: &str,
        entries: &[(String, i64)],
    ) -> Result<(), String> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO dir_scan_cache (queue_id, dir_path, mtime_ns, last_scan_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(queue_id, dir_path) DO UPDATE SET
                         mtime_ns = excluded.mtime_ns,
                         last_scan_at = excluded.last_scan_at",
                )
                .map_err(|e| e.to_string())?;
            for (dir_path, mtime_ns) in entries {
                stmt.execute(params![queue_id, dir_path, mtime_ns, now])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }
}
