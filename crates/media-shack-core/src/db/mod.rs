mod cache;
mod catalog;
mod jobs;
mod schema;
mod tabs;

pub use catalog::{CleanupIntentRecord, FileOpJournalRecord, PublishIntentRecord};
pub use jobs::JobRowSummary;

use crate::models::*;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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
    // Lock in connection -> stats order. Clones share the cached aggregate.
    hash_cache_stats: Arc<Mutex<Option<(i64, HashCacheStats)>>>,
    // SQLite can be in memory, but frame caches and their file locks cannot.
    // Only in-memory instances own this directory; clones share its lifetime.
    _temporary_data: Option<Arc<tempfile::TempDir>>,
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
            hash_cache_stats: Arc::new(Mutex::new(None)),
            app_data_dir: app_data_dir.to_path_buf(),
            _temporary_data: None,
        };
        db.migrate()?;
        db.seed_defaults()?;
        Ok(db)
    }

    pub fn in_memory() -> Result<Self, String> {
        let data = tempfile::tempdir()
            .map_err(|e| format!("Cannot create temporary app data directory: {e}"))?;
        let conn =
            Connection::open_in_memory().map_err(|e| format!("SQLite in-memory error: {e}"))?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(|e| format!("Pragma error: {e}"))?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            hash_cache_stats: Arc::new(Mutex::new(None)),
            app_data_dir: data.path().to_path_buf(),
            _temporary_data: Some(Arc::new(data)),
        };
        db.migrate()?;
        db.seed_defaults()?;
        Ok(db)
    }
}

#[cfg(test)]
mod tests {
    use super::Database;
    use crate::cache_crypto::{cache_writer, migration_lease};

    #[test]
    fn in_memory_cache_locks_are_ready_isolated_and_live_through_clones() {
        let first = Database::in_memory().unwrap();
        let root = first.app_data_dir.clone();
        let clone = first.clone();
        let other = Database::in_memory().unwrap();
        assert_ne!(root, other.app_data_dir);
        assert!(!first.db_path().exists(), "SQLite must stay in memory");

        // Open the real locks before any preview or analysis subdirectory exists.
        drop(cache_writer(&first).unwrap());
        let lease = migration_lease(&first).unwrap();
        drop(first);
        assert!(root.is_dir());
        assert_eq!(clone.app_data_dir, root);
        // A separate instance can migrate independently of the first one.
        drop(migration_lease(&other).unwrap());
        drop(lease);
        drop(migration_lease(&clone).unwrap());
        drop(clone);
        assert!(!root.exists());
        assert!(other.app_data_dir.is_dir());
    }
}
