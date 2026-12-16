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

#[deny(unused_must_use, clippy::let_underscore_must_use)]
impl Database {
    pub fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, String> {
        self.conn.lock().map_err(|e| e.to_string())
    }

    pub fn db_path(&self) -> PathBuf {
        self.app_data_dir.join("media_shack.db")
    }

    #[must_use]
    #[deny(unused_must_use, clippy::let_underscore_must_use)]
    pub fn backup_database(&self, dest_path: &Path) -> Result<(), String> {
        // VACUUM may fail after opening its target (e.g. a transaction or
        // disk-full error). Never use the last known-good snapshot as scratch,
        // and never run SQLite locking/integrity checks directly on SMB/network shares.
        let parent = dest_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let inspect = || -> Result<Option<(u64, Option<std::time::SystemTime>)>, String> {
            let active = self.db_path();
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let mut protected = active.as_os_str().to_os_string();
                protected.push(suffix);
                if crate::platform::paths_refer_to_same_file(dest_path, Path::new(&protected)) {
                    return Err("Choose a backup location outside the active catalog and its SQLite sidecars.".to_string());
                }
            }
            match std::fs::symlink_metadata(dest_path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("Cannot inspect backup destination: {e}")),
                Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => {
                    Err("Choose a regular file, not a folder or link, for the backup.".into())
                }
                Ok(meta) => Ok(Some((meta.len(), meta.modified().ok()))),
            }
        };
        let previous = inspect()?;

        // 1. VACUUM INTO + PRAGMA quick_check on a local temp file inside app_data_dir.
        let local_candidate = tempfile::Builder::new()
            .prefix(".ms-backup-local-")
            .tempfile_in(&self.app_data_dir)
            .map_err(|e| {
                format!(
                    "Cannot create local backup staging file in {}: {e}",
                    self.app_data_dir.display()
                )
            })?;
        let local_path = local_candidate
            .path()
            .to_str()
            .ok_or("Choose a backup path SQLite can read.")?;
        self.lock_conn()?
            .execute("VACUUM INTO ?1", [local_path])
            .map_err(|e| format!("Database backup failed: {e}"))?;
        let check: String = Connection::open_with_flags(
            local_candidate.path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .and_then(|db| db.query_row("PRAGMA quick_check", [], |row| row.get(0)))
        .map_err(|e| format!("Could not verify the new catalog backup: {e}"))?;
        if check != "ok" {
            return Err(format!(
                "Catalog backup failed its integrity check: {check}"
            ));
        }
        local_candidate
            .as_file()
            .sync_all()
            .map_err(|e| format!("Cannot flush local backup staging file: {e}"))?;
        let expected_bytes = std::fs::metadata(local_candidate.path())
            .map_err(|e| format!("Cannot stat local backup staging file: {e}"))?
            .len();

        // 2. Copy the verified local temp file to a sibling temp file in `parent`.
        let (sibling_file, sibling_tmp) = tempfile::Builder::new()
            .prefix(".ms-backup-")
            .tempfile_in(parent)
            .map_err(|e| format!("Cannot create a backup in {}: {e}", parent.display()))?
            .keep()
            .map_err(|e| format!("Cannot prepare backup staging file in {}: {e}", parent.display()))?;
        drop(sibling_file);

        let cleanup_sibling = |err: String| -> String {
            match std::fs::remove_file(&sibling_tmp) {
                Ok(()) => err,
                Err(rm_err) if rm_err.kind() == std::io::ErrorKind::NotFound => err,
                Err(rm_err) => format!(
                    "{err} (also failed to remove staging file {}: {rm_err})",
                    sibling_tmp.display()
                ),
            }
        };

        let copied_bytes = std::fs::copy(local_candidate.path(), &sibling_tmp)
            .map_err(|e| cleanup_sibling(format!("Cannot copy the backup to {}: {e}", parent.display())))?;
        if copied_bytes != expected_bytes {
            return Err(cleanup_sibling(format!(
                "Backup copy size mismatch: expected {expected_bytes} bytes, copied {copied_bytes} bytes."
            )));
        }
        std::fs::OpenOptions::new()
            .write(true)
            .open(&sibling_tmp)
            .and_then(|f| f.sync_all())
            .map_err(|e| cleanup_sibling(format!("Cannot flush the backup: {e}")))?;
        let staged_bytes = std::fs::metadata(&sibling_tmp)
            .map_err(|e| cleanup_sibling(format!("Cannot verify staged backup size: {e}")))?
            .len();
        if staged_bytes != expected_bytes {
            return Err(cleanup_sibling(format!(
                "Staged backup size mismatch: expected {expected_bytes} bytes, found {staged_bytes} bytes."
            )));
        }
        local_candidate
            .close()
            .map_err(|e| cleanup_sibling(format!("Cannot remove local backup staging file: {e}")))?;

        // 3. Re-inspect destination (without SMB-volatile st_ino/st_dev) and publish.
        let current = inspect().map_err(&cleanup_sibling)?;
        match (previous, current) {
            (None, None) => {
                match crate::platform::publish_staged_file(&sibling_tmp, dest_path, true) {
                    crate::platform::PublishOutcome::Published => {}
                    crate::platform::PublishOutcome::DestinationExists => {
                        return Err(cleanup_sibling(
                            "The backup destination was created while saving. Choose a new filename.".into(),
                        ));
                    }
                    crate::platform::PublishOutcome::Error(e) => {
                        return Err(cleanup_sibling(format!("Cannot publish the catalog backup: {e}")));
                    }
                }
            }
            (Some((prev_len, prev_mtime)), Some((cur_len, cur_mtime)))
                if prev_len == cur_len && prev_mtime == cur_mtime =>
            {
                std::fs::rename(&sibling_tmp, dest_path)
                    .map_err(|e| cleanup_sibling(format!("Cannot publish the catalog backup: {e}")))?;
            }
            _ => {
                return Err(cleanup_sibling(
                    "The backup destination changed while saving. Choose a new filename.".into(),
                ));
            }
        }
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

#[cfg(test)]
mod backup_preservation_tests {
    use super::*;

    #[test]
    fn failed_vacuum_keeps_prior_snapshot_and_success_replaces_it() {
        let db = Database::in_memory().unwrap();
        let dest = db.app_data_dir.join("last week's backup.db");
        db.backup_database(&dest).unwrap();
        let before = std::fs::read(&dest).unwrap();
        assert!(before.starts_with(b"SQLite format 3"));
        db.lock_conn()
            .unwrap()
            .execute_batch("BEGIN IMMEDIATE")
            .unwrap();
        assert!(db.backup_database(&dest).is_err());
        db.lock_conn().unwrap().execute_batch("ROLLBACK").unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), before);
        db.lock_conn()
            .unwrap()
            .execute_batch("CREATE TABLE latest(id INTEGER); INSERT INTO latest VALUES(42)")
            .unwrap();
        db.backup_database(&dest).unwrap();
        let snapshot =
            Connection::open_with_flags(&dest, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(
            snapshot
                .query_row("SELECT id FROM latest", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            42
        );
        assert!(!std::fs::read_dir(&db.app_data_dir).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".ms-backup-")
        }));
    }

    #[test]
    fn active_catalog_sidecars_and_aliases_are_not_backup_destinations() {
        let root = tempfile::tempdir().unwrap();
        let db = Database::open(root.path()).unwrap();
        let active = db.db_path();
        let before = crate::platform::capture_file_stat_identity(&active).unwrap();
        for name in [
            "media_shack.db",
            "media_shack.db-wal",
            "media_shack.db-shm",
            "media_shack.db-journal",
        ] {
            assert!(db.backup_database(&root.path().join(name)).is_err());
        }
        assert_eq!(
            crate::platform::capture_file_stat_identity(&active).unwrap(),
            before
        );
        let hard = root.path().join("linked.db");
        std::fs::hard_link(&active, &hard).unwrap();
        assert!(db.backup_database(&hard).is_err());
        assert!(crate::platform::paths_refer_to_same_file(&hard, &active));
        #[cfg(unix)]
        {
            let link = root.path().join("alias.db");
            std::os::unix::fs::symlink(&active, &link).unwrap();
            assert!(db.backup_database(&link).is_err());
            assert!(link.is_symlink());
        }
        db.backup_database(&root.path().join("separate.db"))
            .unwrap();
        assert!(
            db.lock_conn()
                .unwrap()
                .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
                .unwrap()
                == "ok"
        );
    }
}
