use super::{Database, PendingJobCandidate, RescanJobReferenceUpdate};
use crate::models::*;
use chrono::Utc;
use rusqlite::params;
use std::collections::HashSet;

pub(crate) struct PreflightInput {
    pub id: String,
    pub source_path: String,
    pub source_rel_path: String,
    pub destination_path: String,
    pub recipe_json: String,
}

impl Database {
    /// No plan/probe decoding, publish-intent subqueries or staged-file stat
    /// under the database mutex. Keep the same ordering as list_jobs_for_queue.
    pub(crate) fn list_preflight_inputs(&self, queue_id: &str) -> Result<Vec<PreflightInput>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source_path, source_rel_path, destination_path, recipe_json
             FROM jobs WHERE queue_id = ?1 AND status NOT IN ('completed', 'below_savings_target')
             ORDER BY position ASC, created_at ASC, id ASC",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![queue_id], |r| {
            Ok(PreflightInput {
                id: r.get(0)?,
                source_path: r.get(1)?,
                source_rel_path: r.get(2)?,
                destination_path: r.get(3)?,
                recipe_json: r.get(4)?,
            })
        }).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn list_jobs_for_queue(&self, queue_id: &str) -> Result<Vec<JobRecord>, String> {
        self.load_queue_jobs(queue_id, false)
    }

    /// Selected inputs are fetched separately. Existing waiting rows are
    /// needed for repairs and consent; completed variants prevent an unsafe
    /// replace-in-place. Other rows cannot affect this pass.
    pub(crate) fn list_enqueue_context(&self, queue_id: &str) -> Result<Vec<JobRecord>, String> {
        self.load_queue_jobs(queue_id, true)
    }

    fn load_queue_jobs(
        &self,
        queue_id: &str,
        enqueue_context_only: bool,
    ) -> Result<Vec<JobRecord>, String> {
        let conn = self.lock_conn()?;
        let filter = if enqueue_context_only {
            "AND status IN ('ready', 'queued', 'completed')"
        } else {
            ""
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs WHERE queue_id = ?1 {filter} ORDER BY position ASC, created_at ASC, id ASC"
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status IN ('encoded', 'canceled')
                               AND ja.partial_path IS NOT NULL
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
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
        for p in rows {
            // A failed row must not silently free a reserved output name.
            out.insert(p.map_err(|e| e.to_string())?.to_ascii_lowercase());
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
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
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                        (SELECT ja.partial_path FROM job_attempts ja
                         WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                         ORDER BY ja.started_at DESC LIMIT 1)
                    ) AS active_staged_path,
                    (SELECT pi.staged_size FROM publish_intents pi
                     WHERE pi.job_id = jobs.id
                       AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                     ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
                    min_savings_mb,
                    encode_elapsed_secs
             FROM jobs
             {where_clause}
             ORDER BY queue_id ASC, position ASC"
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, [])
    }

    fn has_waiting_jobs_locked(
        conn: &rusqlite::Connection,
        queue_id: &str,
    ) -> Result<bool, String> {
        conn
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
            .map_err(|e| e.to_string())
    }

    /// Do not materialize every probe, recipe and plan to answer a yes/no question.
    pub(crate) fn queue_has_waiting_jobs(&self, queue_id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        Self::has_waiting_jobs_locked(&conn, queue_id)
    }

    /// Fast indexed check for `(has_waiting_ready, has_unconsented_waiting)` in an Encode tab,
    /// avoiding full-queue row deserialization during startup reconciliation.
    pub fn queue_launch_readiness_flags(&self, queue_id: &str) -> Result<(bool, bool), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let has_waiting_ready = Self::has_waiting_jobs_locked(&conn, queue_id)?;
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
                                OR EXISTS (SELECT 1 FROM publish_intents pi WHERE pi.job_id = jobs.id AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review'))
                                OR EXISTS (SELECT 1 FROM job_attempts ja WHERE ja.job_id = jobs.id AND ja.status = 'encoded' AND ja.partial_path IS NOT NULL)
                            ))
                        ) THEN 1 ELSE 0 END),
                        COALESCE(SUM(CASE WHEN (
                            status IN ('queued', 'probing', 'ready', 'encoding', 'verifying', 'publishing', 'completed', 'below_savings_target', 'failed', 'interrupted')
                            OR (status = 'canceled' AND COALESCE(status_reason, '') != 'Not selected')
                            OR (status = 'needs_attention' AND (
                                COALESCE(error_stage, '') IN ('encoding', 'verifying', 'publishing', 'confirm_replace')
                                OR EXISTS (SELECT 1 FROM publish_intents pi WHERE pi.job_id = jobs.id AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review'))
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
            "codec" => "video_codec",
            "res" => "(COALESCE(video_width, 0) * COALESCE(video_height, 0))",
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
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
    pub(super) fn extract_probe_summary(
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
                        video_codec, video_width, video_height, duration_secs, bitrate_bps,
                        cleanup_outcome
                 FROM jobs";

        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<JobListRow> {
            let st_s: String = r.get(7)?;
            let cleanup_s: String = r.get::<_, Option<String>>(19)?.unwrap_or_default();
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
                cleanup_outcome: CleanupOutcome::from_str(&cleanup_s),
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs WHERE status IN ('encoding', 'verifying', 'publishing') ORDER BY queue_id ASC, position ASC",
            )
            .map_err(|e| e.to_string())?;
        Self::collect_jobs(&mut stmt, [])
    }

    /// A progress label does not need a second full JobRecord, JSON plans,
    /// publish-intent subqueries, or filesystem checks of a staged output.
    pub(crate) fn job_progress_label(&self, job_id: &str) -> Result<Option<String>, String> {
        use rusqlite::OptionalExtension;
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT source_path, source_rel_path FROM jobs WHERE id = ?1",
        ).map_err(|e| e.to_string())?;
        stmt.query_row(params![job_id], |r| {
            let path: String = r.get(0)?;
            let fallback: String = r.get(1)?;
            Ok(std::path::Path::new(&path).file_name()
                .map(|name| name.to_string_lossy().into_owned()).unwrap_or(fallback))
        }).optional().map_err(|e| e.to_string())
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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs WHERE id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut items = Self::collect_jobs(&mut stmt, params![job_id])?;
        Ok(items.pop())
    }

    /// Targeted indexed lookup for a job matching `media_path` across `source_path`,
    /// `destination_path`, or an active staged/partial output path.
    /// When `job_id` is provided, only that job is inspected.
    pub fn find_job_by_media_path(
        &self,
        media_path: &str,
        job_id: Option<&str>,
    ) -> Result<Option<JobRecord>, String> {
        let target = std::path::Path::new(media_path);
        let path_matches_job = |j: &JobRecord| -> bool {
            std::path::Path::new(&j.source_path) == target
                || std::path::Path::new(&j.destination_path) == target
                || j.staged_path.as_deref() == Some(media_path)
                || j.staged_path.as_deref().map(std::path::Path::new) == Some(target)
        };

        if let Some(jid) = job_id {
            return Ok(self.get_job(jid)?.filter(path_matches_job));
        }

        let normalized = crate::catalog::normalize_display_path(target);
        let candidates: Vec<&str> = if normalized != media_path {
            vec![media_path, normalized.as_str()]
        } else {
            vec![media_path]
        };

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
                               AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                             ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1),
                            (SELECT ja.partial_path FROM job_attempts ja
                             WHERE ja.job_id = jobs.id AND ja.status = 'encoded'
                             ORDER BY ja.started_at DESC LIMIT 1)
                        ) AS active_staged_path,
                        (SELECT pi.staged_size FROM publish_intents pi
                         WHERE pi.job_id = jobs.id
                           AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                         ORDER BY pi.created_at DESC, pi.rowid DESC LIMIT 1) AS active_staged_size,
                        min_savings_mb,
                        encode_elapsed_secs
                 FROM jobs
                 WHERE source_path = ?1
                    OR destination_path = ?1
                    OR id IN (
                        SELECT pi.job_id FROM publish_intents pi
                        WHERE pi.staged_path = ?1
                          AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                    )
                    OR id IN (
                        SELECT ja.job_id FROM job_attempts ja
                        WHERE ja.partial_path = ?1
                          AND ja.status = 'encoded'
                    )
                 LIMIT 1",
            )
            .map_err(|e| e.to_string())?;

        for cand in candidates {
            let mut items = Self::collect_jobs(&mut stmt, params![cand])?;
            if let Some(job) = items.pop() {
                if path_matches_job(&job) {
                    return Ok(Some(job));
                }
            }
        }
        Ok(None)
    }

    /// Lightweight indexed existence check for whether `media_path` belongs to any job's
    /// `source_path`, `destination_path`, or (when `include_staged` is true) active staged output.
    pub fn is_authorized_job_media_path(
        &self,
        media_path: &str,
        include_staged: bool,
    ) -> Result<bool, String> {
        let target = std::path::Path::new(media_path);
        let normalized = crate::catalog::normalize_display_path(target);
        let candidates: Vec<&str> = if normalized != media_path {
            vec![media_path, normalized.as_str()]
        } else {
            vec![media_path]
        };

        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let sql = if include_staged {
            "SELECT EXISTS(
                SELECT 1 FROM jobs WHERE source_path = ?1 OR destination_path = ?1
                UNION ALL
                SELECT 1 FROM publish_intents
                 WHERE staged_path = ?1
                   AND state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review')
                UNION ALL
                SELECT 1 FROM job_attempts
                 WHERE partial_path = ?1
                   AND status = 'encoded'
                LIMIT 1
            )"
        } else {
            "SELECT EXISTS(
                SELECT 1 FROM jobs WHERE source_path = ?1 OR destination_path = ?1 LIMIT 1
            )"
        };
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        for cand in candidates {
            let found: i64 = stmt
                .query_row(params![cand], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            if found != 0 {
                return Ok(true);
            }
        }
        Ok(false)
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

    /// A delayed probe must not recreate an entry removed by a rescan or
    /// overwrite metadata after the source was relinked or the job started.
    pub(crate) fn write_background_probe(
        &self,
        job: &JobRecord,
        expected_status: JobStatus,
    ) -> Result<bool, String> {
        let encode = |err: serde_json::Error| err.to_string();
        let probe = job.probe.as_ref().map(serde_json::to_string).transpose().map_err(encode)?;
        let plan = job.plan.as_ref().map(serde_json::to_string).transpose().map_err(encode)?;
        let source = job.source_fingerprint.as_ref().map(serde_json::to_string).transpose().map_err(encode)?;
        let recipe = serde_json::to_string(&job.recipe).map_err(encode)?;
        let overrides = serde_json::to_string(&job.compat_overrides).map_err(encode)?;
        let (codec, width, height, duration, bitrate) = Self::extract_probe_summary(job.probe.as_ref());
        let conn = self.lock_conn()?;
        let changed = conn.execute(
            "UPDATE jobs SET status = ?1, status_reason = ?2, probe_json = ?3, plan_json = ?4,
                    error_stage = ?5, error_message = ?6, updated_at = ?7, video_codec = ?8,
                    video_width = ?9, video_height = ?10, duration_secs = ?11, bitrate_bps = ?12
             WHERE id = ?13 AND source_path = ?14 AND source_fingerprint_json IS ?15
               AND recipe_json = ?16 AND compat_overrides_json = ?17 AND status = ?18
               AND probe_json IS NULL AND error_message IS NULL",
            params![job.status.as_str(), job.status_reason, probe, plan,
                job.error_stage, job.error_message, job.updated_at, codec, width, height, duration,
                bitrate, job.id, job.source_path, source, recipe, overrides, expected_status.as_str()],
        ).map_err(|e| e.to_string())?;
        Ok(changed != 0)
    }

    pub fn upsert_jobs_batch(&self, jobs: &[JobRecord]) -> Result<(), String> {
        if jobs.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        Self::upsert_jobs_in(&tx, jobs)?;
        tx.commit().map_err(|e| e.to_string())
    }

    fn upsert_jobs_in(tx: &rusqlite::Transaction<'_>, jobs: &[JobRecord]) -> Result<(), String> {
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
        Ok(())
    }

    /// Publish a complete, prepared Forward plan or none of it. Do not hold
    /// the database lock during file identity reads, volume queries or probes.
    pub(crate) fn commit_forward(
        &self,
        source: &QueueTab,
        destination: &QueueTab,
        create: bool,
        selected: &[(String, String, Option<String>)],
        jobs: &[JobRecord],
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<(), String> {
        use rusqlite::OptionalExtension;
        use std::collections::HashMap;
        use std::sync::atomic::Ordering;

        let err = |e: rusqlite::Error| e.to_string();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(err)?;
        let checkpoint = || {
            if stop.load(Ordering::Relaxed) {
                Err("Forward stopped. Nothing was added.".to_string())
            } else {
                Ok(())
            }
        };
        checkpoint()?;
        for tab in std::iter::once(source).chain((!create).then_some(destination)) {
            let mode: Option<String> = tx.query_row(
                "SELECT tab_type FROM queues WHERE id=?1", [&tab.id], |row| row.get(0),
            ).optional().map_err(err)?;
            let expected = serde_json::to_string(&tab.tab_type).map_err(|e| e.to_string())?;
            if mode.as_deref() != Some(expected.trim_matches('"')) {
                return Err("A tab changed. Review the selection and forward again.".into());
            }
        }
        {
            let mut verify = tx.prepare(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE id=?1 AND queue_id=?2 AND source_path=?3
                 AND (?4 IS NULL OR (status='completed' AND destination_path=?4)))",
            ).map_err(err)?;
            for (id, source_path, encoded) in selected {
                checkpoint()?;
                let present: bool = verify.query_row(
                    params![id, source.id, source_path, encoded], |row| row.get(0),
                ).map_err(err)?;
                if !present {
                    return Err("A selected file changed. Review the selection and forward again.".into());
                }
            }
        }
        if create {
            Self::upsert_queue_locked(&tx, destination)?;
        }
        Self::upsert_jobs_in(&tx, jobs)?;
        // Workspace values are serialized as JSON inside a JSON string.
        // Read the latest value here so a concurrent tab edit is not lost.
        let raw: Option<String> = tx.query_row(
            "SELECT value_json FROM app_settings WHERE key='ws_tab_meta'", [], |row| row.get(0),
        ).optional().map_err(err)?;
        let mut metadata: HashMap<String, TabWorkspaceMeta> = match raw {
            Some(serialized) => {
                let json: String = serde_json::from_str(&serialized).map_err(|e| e.to_string())?;
                serde_json::from_str(&json).map_err(|e| e.to_string())?
            }
            None => HashMap::new(),
        };
        let meta = metadata.entry(destination.id.clone()).or_default();
        meta.forwarded_from = Some(source.name.clone());
        meta.resource_source.get_or_insert_with(|| format!("Forwarded from {}", source.name));
        let updated = serde_json::to_string(&metadata).map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT OR REPLACE INTO app_settings(key,value_json) VALUES ('ws_tab_meta',?1)",
            [serde_json::to_string(&updated).map_err(|e| e.to_string())?],
        ).map_err(err)?;
        // Never pull the user out of a tab they switched to during preparation.
        tx.execute(
            "UPDATE app_settings SET value_json=?1 WHERE key='active_queue_id' AND value_json=?2",
            params![
                serde_json::to_string(&destination.id).map_err(|e| e.to_string())?,
                serde_json::to_string(&source.id).map_err(|e| e.to_string())?,
            ],
        ).map_err(err)?;
        checkpoint()?;
        tx.commit().map_err(err)
    }

    pub(crate) fn commit_rescan_rows(
        &self,
        existing: &[JobRecord],
        prune: &HashSet<String>,
        upsert: &[JobRecord],
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<HashSet<String>, String> {
        use std::sync::atomic::Ordering;
        let mut removed = HashSet::new();
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            {
                let mut stmt = tx.prepare(
                    "DELETE FROM jobs WHERE id = ?1 AND source_path = ?2
                       AND status = ?3 AND destination_path = ?4
                       AND NOT EXISTS (SELECT 1 FROM publish_intents pi WHERE pi.job_id = jobs.id
                            AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review'))
                       AND NOT EXISTS (SELECT 1 FROM job_attempts ja WHERE ja.job_id = jobs.id
                            AND ja.status = 'encoded')",
                ).map_err(|e| e.to_string())?;
                for job in existing.iter().filter(|job| prune.contains(&job.id)) {
                    if stmt.execute(params![job.id, job.source_path, job.status.as_str(), job.destination_path])
                        .map_err(|e| e.to_string())? != 0
                    {
                        removed.insert(job.id.clone());
                    }
                }
            }
            Self::upsert_jobs_in(&tx, upsert)?;
            if cancel.load(Ordering::Relaxed) {
                return Err("Rescan canceled.".to_string());
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        for id in &removed {
            let _ = crate::cache::purge_owner(self, "job", id);
        }
        Ok(removed)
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
    pub is_replaced: bool,
    pub needs_probe: bool,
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

    pub fn effective_bytes(&self) -> u64 {
        if self.is_replaced {
            self.output_bytes.unwrap_or(self.input_bytes)
        } else {
            self.input_bytes
        }
    }

    pub fn bitrate_mbps(&self) -> Option<f64> {
        if let Some(br) = self.bitrate_bps {
            if br > 0 {
                return Some(br as f64 / 1_000_000.0);
            }
        }
        if let Some(dur) = self.duration_secs {
            let bytes = self.effective_bytes();
            if dur > 0.0 && bytes > 0 {
                return Some((bytes as f64 * 8.0) / (dur * 1_000_000.0));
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
                                OR EXISTS (SELECT 1 FROM publish_intents pi WHERE pi.job_id = jobs.id AND pi.state IN ('pending', 'failed', 'needs_attention', 'awaiting_confirmation', 'awaiting_exact_path_review'))
                                OR EXISTS (SELECT 1 FROM job_attempts ja WHERE ja.job_id = jobs.id AND ja.status = 'encoded' AND ja.partial_path IS NOT NULL)
                            ))
                        ) THEN 1 ELSE 0 END AS is_queued,
                        CASE WHEN cleanup_outcome = 'trashed' THEN 1 ELSE 0 END AS is_replaced,
                        CASE WHEN probe_json IS NULL
                             AND error_message IS NULL
                             AND status IN ('listed', 'ready', 'queued', 'probing')
                             AND source_path NOT LIKE 'mock://%'
                        THEN 1 ELSE 0 END AS needs_probe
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
                    is_replaced: r.get::<_, i64>(15)? != 0,
                    needs_probe: r.get::<_, i64>(16)? != 0,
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

    /// Fast check for whether another job in the same queue shares the exact same `input_bytes`.
    pub fn has_same_size_sibling_in_queue(
        &self,
        queue_id: &str,
        exclude_job_id: &str,
        input_bytes: u64,
    ) -> Result<bool, String> {
        if input_bytes == 0 {
            return Ok(false);
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let exists: i64 = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM jobs
                    WHERE queue_id = ?1 AND id != ?2 AND input_bytes = ?3
                    LIMIT 1
                 )",
                params![queue_id, exclude_job_id, input_bytes as i64],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(exists != 0)
    }
}

#[cfg(test)]
mod media_path_tests {
    use super::*;
    use uuid::Uuid;

    fn make_test_job(queue_id: &str, id: &str, src: &str, dst: &str) -> JobRecord {
        let now = Utc::now().timestamp();
        JobRecord {
            id: id.to_string(),
            queue_id: queue_id.to_string(),
            batch_id: "batch-1".to_string(),
            position: 0,
            source_path: src.to_string(),
            source_rel_path: "clip.mp4".to_string(),
            source_root: None,
            source_fingerprint: None,
            destination_path: dst.to_string(),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Completed,
            status_reason: None,
            probe: None,
            plan: None,
            input_bytes: 1024,
            output_bytes: Some(512),
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: false,
            min_savings_pct: 15.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: now,
            updated_at: now,
            completed_at: Some(now),
        }
    }

    #[test]
    fn find_job_by_media_path_matches_source_destination_and_staged() {
        let dir = std::env::temp_dir().join(format!("ms-db-media-path-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let db = Database::open(&dir).expect("open db");
        let queue = db.list_queues().expect("queues").remove(0);

        let src = dir.join("input.mp4");
        let dst = dir.join("output.mkv");
        let staged = dir.join("staged.mkv");
        std::fs::write(&src, b"src").expect("write src");
        std::fs::write(&dst, b"dst").expect("write dst");
        std::fs::write(&staged, b"staged").expect("write staged");

        let src_s = src.to_string_lossy().to_string();
        let dst_s = dst.to_string_lossy().to_string();
        let staged_s = staged.to_string_lossy().to_string();

        let job = make_test_job(&queue.id, "job-media-1", &src_s, &dst_s);
        db.upsert_job(&job).expect("upsert job");

        let now = Utc::now().timestamp();
        {
            let conn = db.lock_conn().expect("lock");
            conn.execute(
                "INSERT INTO publish_intents (
                    intent_id, job_id, attempt_id, staged_path, staged_volume_id,
                    staged_file_id, staged_size, final_path, state, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?9)",
                params![
                    "intent-1",
                    "job-media-1",
                    "attempt-1",
                    staged_s,
                    "vol-1",
                    "fid-1",
                    6i64,
                    dst_s,
                    now
                ],
            )
            .expect("insert publish intent");
        }

        // Source, destination, and active staged paths all resolve to the job.
        assert_eq!(
            db.find_job_by_media_path(&src_s, None).unwrap().map(|j| j.id),
            Some("job-media-1".to_string())
        );
        assert_eq!(
            db.find_job_by_media_path(&dst_s, None).unwrap().map(|j| j.id),
            Some("job-media-1".to_string())
        );
        assert_eq!(
            db.find_job_by_media_path(&staged_s, None).unwrap().map(|j| j.id),
            Some("job-media-1".to_string())
        );

        // Explicit job_id filter matches the right job and rejects a mismatched job_id.
        assert_eq!(
            db.find_job_by_media_path(&src_s, Some("job-media-1"))
                .unwrap()
                .map(|j| j.id),
            Some("job-media-1".to_string())
        );
        assert!(db
            .find_job_by_media_path(&src_s, Some("other-job"))
            .unwrap()
            .is_none());
        assert!(db
            .find_job_by_media_path("/nonexistent/unauthorized.mp4", None)
            .unwrap()
            .is_none());

        // Lightweight authorization helper respects include_staged.
        assert!(db.is_authorized_job_media_path(&src_s, false).unwrap());
        assert!(db.is_authorized_job_media_path(&dst_s, false).unwrap());
        assert!(!db.is_authorized_job_media_path(&staged_s, false).unwrap());
        assert!(db.is_authorized_job_media_path(&staged_s, true).unwrap());
        assert!(!db
            .is_authorized_job_media_path("/nonexistent/unauthorized.mp4", true)
            .unwrap());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn job_row_summary_needs_probe_matches_backend_predicate() {
        let dir = std::env::temp_dir().join(format!("ms-db-needs-probe-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let db = Database::open(&dir).expect("open db");
        let queue = db.list_queues().expect("queues").remove(0);

        // 1. Unprobed Listed local job without error -> needs_probe == true
        let mut j_pending = make_test_job(&queue.id, "job-pending", "/tmp/a.mp4", "/tmp/a.mkv");
        j_pending.status = JobStatus::Listed;
        j_pending.probe = None;
        j_pending.error_message = None;

        // 2. Unprobed NeedsAttention job with error -> needs_probe == false
        let mut j_failed = make_test_job(&queue.id, "job-failed", "/tmp/b.mp4", "/tmp/b.mkv");
        j_failed.status = JobStatus::NeedsAttention;
        j_failed.probe = None;
        j_failed.error_message = Some("ffprobe failed".to_string());

        // 3. Already probed Listed job with no video stream / no duration -> needs_probe == false
        let mut j_probed_empty = make_test_job(&queue.id, "job-probed-empty", "/tmp/c.mp4", "/tmp/c.mkv");
        j_probed_empty.status = JobStatus::Listed;
        j_probed_empty.probe = Some(ProbeResult {
            format: FormatInfo {
                format_name: "mp4".into(),
                format_long_name: None,
                duration_secs: None,
                size_bytes: None,
                bit_rate: None,
                tags: Default::default(),
            },
            streams: vec![],
            chapters: vec![],
        });

        // 4. Unprobed Completed job -> needs_probe == false
        let mut j_completed = make_test_job(&queue.id, "job-completed", "/tmp/d.mp4", "/tmp/d.mkv");
        j_completed.status = JobStatus::Completed;
        j_completed.probe = None;

        // 5. Unprobed Listed mock:// job -> needs_probe == false
        let mut j_mock = make_test_job(&queue.id, "job-mock", "mock://demo/e.mp4", "/tmp/e.mkv");
        j_mock.status = JobStatus::Listed;
        j_mock.probe = None;

        for j in [&j_pending, &j_failed, &j_probed_empty, &j_completed, &j_mock] {
            db.upsert_job(j).expect("upsert job");
        }

        let rows = db.list_job_rows_for_queue(&queue.id).expect("list rows");
        let by_id: std::collections::HashMap<_, _> = rows.into_iter().map(|r| (r.id.clone(), r)).collect();

        assert!(by_id["job-pending"].needs_probe);
        assert!(!by_id["job-failed"].needs_probe);
        assert!(!by_id["job-probed-empty"].needs_probe);
        assert!(!by_id["job-completed"].needs_probe);
        assert!(!by_id["job-mock"].needs_probe);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
