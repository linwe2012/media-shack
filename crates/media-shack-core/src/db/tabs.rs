use super::Database;
use crate::models::*;
use rusqlite::{params, OptionalExtension};

impl Database {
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

    /// Launch may spend seconds probing files. Never write its old settings
    /// snapshot back over a user's newer tab, profile or recipe edits.
    pub(crate) fn mark_queue_started(&self, queue_id: &str) -> Result<(), String> {
        let changed = self.lock_conn()?.execute(
            "UPDATE queues SET is_running = 1, is_paused = 0,
             pause_after_current = 0, waiting_reason = NULL WHERE id = ?1",
            params![queue_id],
        ).map_err(|e| e.to_string())?;
        if changed != 1 {
            return Err("Queue no longer exists. Refresh and try again.".to_string());
        }
        Ok(())
    }

    /// Only an explicit navigation action writes an existing tab's mode.
    pub fn set_queue_tab_type(&self, queue_id: &str, tab_type: TabType) -> Result<(), String> {
        let mode = serde_json::to_string(&tab_type).map_err(|e| e.to_string())?;
        let changed = self.lock_conn()?.execute(
            "UPDATE queues SET tab_type = ?2 WHERE id = ?1",
            params![queue_id, mode.trim_matches('"')],
        ).map_err(|e| e.to_string())?;
        if changed != 1 {
            return Err("Queue tab not found".to_string());
        }
        Ok(())
    }

    /// Insert a tab with its requested mode and order. On update preserve the
    /// canonical mode and order: scheduler/setup writers can arrive with an
    /// older queue clone.
    pub fn upsert_queue(&self, q: &QueueTab) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        Self::upsert_queue_locked(&conn, q)
    }

    pub(crate) fn upsert_queue_locked(conn: &rusqlite::Connection, q: &QueueTab) -> Result<(), String> {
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

    /// Reorder queue tabs atomically, updating `tab_order` in ascending order
    /// for the provided tab IDs while keeping any unlisted tabs after them in
    /// their existing relative order.
    pub fn reorder_queues(&self, ordered_queue_ids: &[String]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let existing: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT id FROM queues ORDER BY tab_order ASC")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        let existing_set: std::collections::HashSet<&str> =
            existing.iter().map(String::as_str).collect();
        let mut seen = std::collections::HashSet::with_capacity(existing.len());
        let mut final_order = Vec::with_capacity(existing.len());
        for id in ordered_queue_ids {
            if existing_set.contains(id.as_str()) && seen.insert(id.clone()) {
                final_order.push(id.clone());
            }
        }
        for id in existing {
            if seen.insert(id.clone()) {
                final_order.push(id);
            }
        }
        {
            let mut stmt = tx
                .prepare("UPDATE queues SET tab_order = ?1 WHERE id = ?2")
                .map_err(|e| e.to_string())?;
            for (idx, id) in final_order.iter().enumerate() {
                stmt.execute(params![idx as i32, id])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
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

}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_queue(id: &str, name: &str, tab_order: i32) -> QueueTab {
        QueueTab {
            id: id.to_string(),
            name: name.to_string(),
            tab_order,
            tab_type: TabType::Encode,
            profile_id: None,
            profile_name: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            priority: ProcessPriority::Background,
            recursive_import: true,
            destination_root: None,
            output_config: OutputConfig::default(),
            keep_awake: true,
            error_policy: ErrorPolicy::Continue,
            min_savings_enabled: false,
            min_savings_pct: 15.0,
            min_savings_mb: 0.0,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            full_decode_verify: false,
            is_running: false,
            is_paused: false,
            pause_after_current: false,
            waiting_reason: None,
        }
    }

    #[test]
    fn reorder_queues_persists_order_deduplicates_and_preserves_unlisted() {
        let db = Database::in_memory().unwrap();
        let initial_id = db.list_queues().unwrap()[0].id.clone();
        db.upsert_queue(&test_queue("q-a", "A", 1)).unwrap();
        db.upsert_queue(&test_queue("q-b", "B", 2)).unwrap();

        db.reorder_queues(&[
            "q-b".to_string(),
            "missing".to_string(),
            "q-b".to_string(),
            initial_id.clone(),
        ])
        .unwrap();

        let ids: Vec<(String, i32)> = db
            .list_queues()
            .unwrap()
            .into_iter()
            .map(|q| (q.id, q.tab_order))
            .collect();
        assert_eq!(
            ids,
            vec![
                ("q-b".to_string(), 0),
                (initial_id, 1),
                ("q-a".to_string(), 2),
            ]
        );

        // Stale upsert_queue clones must not clobber the reordered tab_order.
        let mut stale_b = test_queue("q-b", "B renamed", 99);
        stale_b.tab_order = 99;
        db.upsert_queue(&stale_b).unwrap();
        let updated_b = db.get_queue("q-b").unwrap().unwrap();
        assert_eq!(updated_b.name, "B renamed");
        assert_eq!(updated_b.tab_order, 0);
    }
}
