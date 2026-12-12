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
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT head_hash, sampled_blake3, full_blake3
             FROM file_content_hash_cache
             WHERE path = ?1 AND size_bytes = ?2 AND mtime_ns = ?3",
            params![path, size_bytes as i64, mtime_ns],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn upsert_cached_sampled_hash(
        &self,
        path: &str,
        size_bytes: u64,
        mtime_ns: i64,
        head_hash: &str,
        sampled_blake3: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO file_content_hash_cache (path, size_bytes, mtime_ns, head_hash, sampled_blake3, full_blake3, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6)
             ON CONFLICT(path) DO UPDATE SET
                 full_blake3 = CASE
                     WHEN file_content_hash_cache.size_bytes = excluded.size_bytes
                      AND file_content_hash_cache.mtime_ns = excluded.mtime_ns
                     THEN file_content_hash_cache.full_blake3
                     ELSE NULL
                 END,
                 size_bytes = excluded.size_bytes,
                 mtime_ns = excluded.mtime_ns,
                 head_hash = excluded.head_hash,
                 sampled_blake3 = excluded.sampled_blake3,
                 updated_at = excluded.updated_at",
            params![
                path,
                size_bytes as i64,
                mtime_ns,
                head_hash,
                sampled_blake3,
                Utc::now().timestamp()
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn upsert_cached_full_hash(
        &self,
        path: &str,
        size_bytes: u64,
        mtime_ns: i64,
        head_hash: &str,
        sampled_blake3: &str,
        full_blake3: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO file_content_hash_cache (path, size_bytes, mtime_ns, head_hash, sampled_blake3, full_blake3, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(path) DO UPDATE SET
                 size_bytes = excluded.size_bytes,
                 mtime_ns = excluded.mtime_ns,
                 head_hash = excluded.head_hash,
                 sampled_blake3 = CASE
                     WHEN excluded.sampled_blake3 != '' THEN excluded.sampled_blake3
                     ELSE file_content_hash_cache.sampled_blake3
                 END,
                 full_blake3 = excluded.full_blake3,
                 updated_at = excluded.updated_at",
            params![
                path,
                size_bytes as i64,
                mtime_ns,
                head_hash,
                sampled_blake3,
                full_blake3,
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
            .map_err(|e| e.to_string())?;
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
        let _ = conn.execute("DELETE FROM file_content_hash_cache", []);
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
