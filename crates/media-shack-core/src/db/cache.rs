#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use super::Database;
use crate::models::*;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};

impl Database {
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
        if let Ok(mut cached) = self.hash_cache_stats.lock() {
            *cached = None;
        }
        Ok(())
    }

    pub fn get_cached_sampled_hash(
        &self,
        path: &str,
        size_bytes: u64,
        mtime_ns: i64,
    ) -> Result<Option<(String, String)>, String> {
        Ok(self
            .get_cached_content_hashes(path, size_bytes, mtime_ns)?
            .map(|(head_hash, sampled_blake3, _)| (head_hash, sampled_blake3)))
    }

    pub fn get_cached_content_hashes(
        &self,
        path: &str,
        size_bytes: u64,
        mtime_ns: i64,
    ) -> Result<Option<(String, String, Option<String>)>, String> {
        // Preserve this public convenience lookup, but never return a digest
        // on metadata alone. Rescan callers already have the live stat below.
        let Ok(live) = crate::platform::capture_file_stat_identity(std::path::Path::new(path))
        else {
            return Ok(None);
        };
        if live.size_bytes != size_bytes || live.mtime_ns != mtime_ns {
            return Ok(None);
        }
        self.content_hashes_for_identity(path, &live)
    }

    pub(crate) fn content_hashes_for_identity(
        &self,
        path: &str,
        live: &crate::platform::common::FileStatIdentity,
    ) -> Result<Option<(String, String, Option<String>)>, String> {
        if live.volume_id.is_empty() || live.file_id.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT head_hash, sampled_blake3, full_blake3
             FROM file_content_hash_cache
             WHERE path = ?1 AND size_bytes = ?2 AND mtime_ns = ?3
               AND volume_id = ?4 AND file_id = ?5 AND sampled_blake3 <> ''",
            params![
                path,
                live.size_bytes as i64,
                live.mtime_ns,
                live.volume_id,
                live.file_id
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub(crate) fn cache_content_fingerprint(
        &self,
        path: &str,
        fp: &SourceFingerprint,
    ) -> Result<(), String> {
        let Some(sample) = fp.sampled_blake3.as_deref().filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        if fp.volume_id.is_empty() || fp.file_id.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO file_content_hash_cache
                (path, size_bytes, mtime_ns, head_hash, sampled_blake3, full_blake3, updated_at, volume_id, file_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(path) DO UPDATE SET
                 full_blake3 = CASE
                     WHEN excluded.full_blake3 IS NOT NULL THEN excluded.full_blake3
                     WHEN file_content_hash_cache.volume_id = excluded.volume_id
                      AND file_content_hash_cache.file_id = excluded.file_id
                      AND file_content_hash_cache.size_bytes = excluded.size_bytes
                      AND file_content_hash_cache.mtime_ns = excluded.mtime_ns
                      AND file_content_hash_cache.head_hash = excluded.head_hash
                      AND file_content_hash_cache.sampled_blake3 = excluded.sampled_blake3
                     THEN file_content_hash_cache.full_blake3
                     ELSE NULL
                 END,
                 volume_id = excluded.volume_id,
                 file_id = excluded.file_id,
                 size_bytes = excluded.size_bytes,
                 mtime_ns = excluded.mtime_ns,
                 head_hash = excluded.head_hash,
                 sampled_blake3 = excluded.sampled_blake3,
                 updated_at = excluded.updated_at",
            params![
                path,
                fp.size_bytes as i64,
                fp.mtime_ns,
                fp.head_hash,
                sample,
                fp.full_blake3,
                Utc::now().timestamp(),
                fp.volume_id,
                fp.file_id
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_hash_cache_stats(&self) -> Result<HashCacheStats, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        // data_version detects commits from the other app (Tauri / GPUI); local
        // writes invalidate explicitly before releasing this same connection.
        let version: i64 = conn
            .pragma_query_value(None, "data_version", |row| row.get(0))
            .map_err(|e| e.to_string())?;
        let mut cache = self.hash_cache_stats.lock().ok();
        if let Some(Some((cached_version, stats))) = cache.as_deref() {
            if *cached_version == version {
                return Ok(stats.clone());
            }
        }
        let (cnt, sum_bytes, est_cache): (i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0),
                        COALESCE(SUM(LENGTH(path) + LENGTH(blake3_hex) + COALESCE(LENGTH(sha256_hex),0) + COALESCE(LENGTH(perceptual_json),0) + 64), 0)
                 FROM tab_hash_cache",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?;
        let stats = HashCacheStats {
            entry_count: cnt.max(0) as usize,
            total_hashed_bytes: sum_bytes.max(0) as u64,
            cache_bytes_estimate: est_cache.max(0) as u64,
        };
        if let Some(cache) = cache.as_deref_mut() {
            *cache = Some((version, stats.clone()));
        }
        Ok(stats)
    }

    pub fn clear_hash_cache(&self) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let deleted = conn
            .execute("DELETE FROM tab_hash_cache", [])
            .map_err(|e| e.to_string())?;
        if let Ok(mut cached) = self.hash_cache_stats.lock() {
            *cached = None;
        }
        conn.execute("DELETE FROM file_content_hash_cache", [])
            .map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM fingerprints", [])
            .map_err(|e| e.to_string())?;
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

#[cfg(test)]
mod hash_stats_tests {
    use super::*;

    #[test]
    fn hash_stats_refresh_on_local_and_other_connection_changes() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let clone = db.clone();
        let other = Database::open(dir.path()).unwrap();
        assert_eq!(db.get_hash_cache_stats().unwrap().entry_count, 0);

        clone
            .upsert_cached_file_hash("a", 10, 1, "abc", Some("12345"), None)
            .unwrap();
        let stats = db.get_hash_cache_stats().unwrap();
        assert_eq!(stats.entry_count, 1);
        assert_eq!(stats.total_hashed_bytes, 10);
        assert_eq!(stats.cache_bytes_estimate, 73);
        assert_eq!(other.get_hash_cache_stats().unwrap().total_hashed_bytes, 10);

        other
            .upsert_cached_file_hash("a", 25, 2, "def", None, Some("{}"))
            .unwrap();
        let stats = db.get_hash_cache_stats().unwrap();
        assert_eq!(stats.entry_count, 1);
        assert_eq!(stats.total_hashed_bytes, 25);
        assert_eq!(stats.cache_bytes_estimate, 75);

        clone.clear_hash_cache().unwrap();
        assert_eq!(db.get_hash_cache_stats().unwrap().entry_count, 0);
        assert_eq!(other.get_hash_cache_stats().unwrap().entry_count, 0);
    }

    #[test]
    #[ignore = "manual synthetic 50000-entry cache benchmark"]
    fn benchmark_hash_cache_stats() {
        use std::time::Instant;
        let db = Database::in_memory().unwrap();
        db.lock_conn()
            .unwrap()
            .execute(
                "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<50000)
             INSERT INTO tab_hash_cache
             (path,size_bytes,mtime_ns,blake3_hex,sha256_hex,perceptual_json,updated_at)
             SELECT '/media/long-folders/show/season/' || i || '.mp4',
                    4000000000, 1, hex(zeroblob(32)), hex(zeroblob(32)),
                    '{\"frames\":[1,2,3,4,5]}', 1 FROM n",
                [],
            )
            .unwrap();
        let mut cold = Vec::new();
        let mut warm = Vec::new();
        for _ in 0..11 {
            *db.hash_cache_stats.lock().unwrap() = None;
            let start = Instant::now();
            let expected = db.get_hash_cache_stats().unwrap();
            cold.push(start.elapsed());
            let start = Instant::now();
            let actual = db.get_hash_cache_stats().unwrap();
            warm.push(start.elapsed());
            assert_eq!(expected.entry_count, 50_000);
            assert_eq!(actual.total_hashed_bytes, expected.total_hashed_bytes);
            assert_eq!(actual.cache_bytes_estimate, expected.cache_bytes_estimate);
        }
        cold.sort_unstable();
        warm.sort_unstable();
        eprintln!(
            "50000 hash entries, median: aggregate {:.4} ms, cached stats {:.4} ms",
            cold[5].as_secs_f64() * 1000.0,
            warm[5].as_secs_f64() * 1000.0
        );
    }
}
