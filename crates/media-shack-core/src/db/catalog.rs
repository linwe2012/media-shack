#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

use super::Database;
use crate::models::*;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

impl Database {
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

    /// Both switches are one preference. Read a single SQLite snapshot and
    /// publish both values in one statement, even when replacing existing rows.
    pub(crate) fn read_queue_recovery(&self) -> Result<(bool, bool), String> {
        let (retry, resume): (String, String) = self
            .lock_conn()?
            .query_row(
                "SELECT COALESCE((SELECT value_json FROM app_settings WHERE key='auto_retry_interrupted_jobs'), 'false'),
                        COALESCE((SELECT value_json FROM app_settings WHERE key='auto_resume_queue_on_launch'), 'false')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        Ok((
            serde_json::from_str(&retry).map_err(|e| e.to_string())?,
            serde_json::from_str(&resume).map_err(|e| e.to_string())?,
        ))
    }

    pub(crate) fn write_queue_recovery(&self, retry: bool, resume: bool) -> Result<(), String> {
        self.lock_conn()?
            .execute(
                "INSERT OR REPLACE INTO app_settings (key, value_json) VALUES
                 ('auto_retry_interrupted_jobs', ?1), ('auto_resume_queue_on_launch', ?2)",
                params![retry.to_string(), resume.to_string()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) fn reset_permanent_replace_confirmations(&self) -> Result<(), String> {
        self.lock_conn()?.execute(
            "DELETE FROM app_settings WHERE substr(key, 1, length(?1)) = ?1",
            params!["replace_permanent_confirmation_v1:"],
        ).map_err(|e| e.to_string())?;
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
                "SELECT id, name, recipe_json, created_at, playground_only FROM named_presets ORDER BY name ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let name: String = r.get(1)?;
                let rjson: String = r.get(2)?;
                let created_at: i64 = r.get(3)?;
                let playground_only: bool = r.get::<_, i64>(4).unwrap_or(0) != 0;
                let recipe: EncodeRecipe = serde_json::from_str(&rjson)
                    .unwrap_or_else(|_| EncodeRecipe::archive_balanced_default());
                Ok(NamedPreset {
                    id,
                    name,
                    recipe,
                    created_at,
                    playground_only,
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
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Preset name cannot be empty.".to_string());
        }
        let existing_playground_only: bool = {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                "SELECT playground_only FROM named_presets WHERE name = ?1",
                params![trimmed],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .map(|v| v != 0)
            .unwrap_or(false)
        };
        self.save_named_preset_with_options(None, trimmed, recipe, existing_playground_only)
    }

    pub fn save_named_preset_with_options(
        &self,
        id: Option<&str>,
        name: &str,
        recipe: &EncodeRecipe,
        playground_only: bool,
    ) -> Result<NamedPreset, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Preset name cannot be empty.".to_string());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        let pg_flag: i64 = if playground_only { 1 } else { 0 };
        let mut saved_recipe = recipe.clone();
        saved_recipe.preset_name = Some(trimmed.to_string());
        let rjson = serde_json::to_string(&saved_recipe).map_err(|e| e.to_string())?;

        if let Some(existing_id) = id.map(str::trim).filter(|s| !s.is_empty()) {
            let found: Option<i64> = conn
                .query_row(
                    "SELECT created_at FROM named_presets WHERE id = ?1",
                    params![existing_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if let Some(created_at) = found {
                let conflict: Option<String> = conn
                    .query_row(
                        "SELECT id FROM named_presets WHERE lower(name) = lower(?1) AND id != ?2",
                        params![trimmed, existing_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?;
                if conflict.is_some() {
                    return Err(format!("A preset named '{trimmed}' already exists."));
                }
                conn.execute(
                    "UPDATE named_presets SET name = ?1, recipe_json = ?2, playground_only = ?3 WHERE id = ?4",
                    params![trimmed, rjson, pg_flag, existing_id],
                )
                .map_err(|e| e.to_string())?;
                return Ok(NamedPreset {
                    id: existing_id.to_string(),
                    name: trimmed.to_string(),
                    recipe: saved_recipe,
                    created_at,
                    playground_only,
                });
            }
        }

        let existing: Option<(String, i64)> = conn
            .query_row(
                "SELECT id, created_at FROM named_presets WHERE name = ?1",
                params![trimmed],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let (final_id, created_at) = existing.unwrap_or_else(|| (Uuid::new_v4().to_string(), now));
        conn.execute(
            "INSERT OR REPLACE INTO named_presets(id, name, recipe_json, created_at, playground_only) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![final_id, trimmed, rjson, created_at, pg_flag],
        )
        .map_err(|e| e.to_string())?;
        Ok(NamedPreset {
            id: final_id,
            name: trimmed.to_string(),
            recipe: saved_recipe,
            created_at,
            playground_only,
        })
    }

    pub fn set_named_preset_playground_only(
        &self,
        id: &str,
        playground_only: bool,
    ) -> Result<NamedPreset, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let pg_flag: i64 = if playground_only { 1 } else { 0 };
        let changed = conn
            .execute(
                "UPDATE named_presets SET playground_only = ?1 WHERE id = ?2",
                params![pg_flag, id],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("Preset not found.".to_string());
        }
        conn.query_row(
            "SELECT id, name, recipe_json, created_at, playground_only FROM named_presets WHERE id = ?1",
            params![id],
            |r| {
                let rid: String = r.get(0)?;
                let name: String = r.get(1)?;
                let rjson: String = r.get(2)?;
                let created_at: i64 = r.get(3)?;
                let pg: bool = r.get::<_, i64>(4).unwrap_or(0) != 0;
                let recipe: EncodeRecipe = serde_json::from_str(&rjson)
                    .unwrap_or_else(|_| EncodeRecipe::archive_balanced_default());
                Ok(NamedPreset {
                    id: rid,
                    name,
                    recipe,
                    created_at,
                    playground_only: pg,
                })
            },
        )
        .map_err(|e| e.to_string())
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
        self.save_publish_intent_with_hash(
            intent_id,
            job_id,
            attempt_id,
            staged_path,
            staged_volume_id,
            staged_file_id,
            staged_size,
            final_path,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_publish_intent_with_hash(
        &self,
        intent_id: &str,
        job_id: &str,
        attempt_id: &str,
        staged_path: &str,
        staged_volume_id: &str,
        staged_file_id: &str,
        staged_size: u64,
        final_path: &str,
        staged_head_hash: Option<&str>,
    ) -> Result<(), String> {
        self.save_encode_intent(intent_id, job_id, attempt_id, staged_path, staged_volume_id,
            staged_file_id, staged_size, final_path, staged_head_hash, false)
    }

    // Insert review-only stages as non-pending in a single transaction. Even
    // a crash before upserting the job must never authorize auto-publication.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn save_encode_intent(
        &self,
        intent_id: &str,
        job_id: &str,
        attempt_id: &str,
        staged_path: &str,
        staged_volume_id: &str,
        staged_file_id: &str,
        staged_size: u64,
        final_path: &str,
        staged_head_hash: Option<&str>,
        review_only: bool,
    ) -> Result<(), String> {
        self.save_encode_intent_with_state(
            intent_id, job_id, attempt_id, staged_path, staged_volume_id,
            staged_file_id, staged_size, final_path, staged_head_hash,
            if review_only { "needs_attention" } else { "pending" },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn save_encode_intent_with_state(
        &self,
        intent_id: &str,
        job_id: &str,
        attempt_id: &str,
        staged_path: &str,
        staged_volume_id: &str,
        staged_file_id: &str,
        staged_size: u64,
        final_path: &str,
        staged_head_hash: Option<&str>,
        state: &'static str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT OR REPLACE INTO publish_intents (
                intent_id, job_id, attempt_id, staged_path, staged_volume_id,
                staged_file_id, staged_size, final_path, state, staged_head_hash, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?11, ?9, ?10, ?10)",
            params![
                intent_id,
                job_id,
                attempt_id,
                staged_path,
                staged_volume_id,
                staged_file_id,
                staged_size as i64,
                final_path,
                staged_head_hash,
                now,
                state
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
                        staged_file_id, staged_size, final_path, state, staged_head_hash
                 FROM publish_intents WHERE state IN ('pending', 'awaiting_exact_path_review')",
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
                    staged_head_hash: r.get(9)?,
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
                    staged_file_id, staged_size, final_path, state, staged_head_hash
             FROM publish_intents
             WHERE job_id = ?1
             ORDER BY created_at DESC, rowid DESC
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
                    staged_head_hash: r.get(9)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    #[must_use]
    #[deny(unused_must_use, clippy::let_underscore_must_use)]
    pub(crate) fn save_cleanup_consent(
        &self,
        consent_id: &str,
        queue_id: &str,
        batch_id: &str,
        source_manifest_json: &str,
        total_bytes: u64,
        jobs: &[&JobRecord],
    ) -> Result<(), String> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        tx.execute(
            "INSERT INTO cleanup_consents (consent_id, queue_id, batch_id, source_manifest_json, total_bytes, approved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![consent_id, queue_id, batch_id, source_manifest_json, i64::try_from(total_bytes).map_err(|e| e.to_string())?, now],
        )
        .map_err(|e| e.to_string())?;
        {
            // Compare parsed identities and recipes, not raw JSON strings:
            // equivalent older catalogs can omit newly defaulted fields.
            let mut read = tx.prepare(
                "SELECT source_fingerprint_json, recipe_json, compat_overrides_json
                 FROM jobs WHERE id = ?1 AND queue_id = ?2 AND source_path = ?3
                 AND input_bytes = ?4 AND status = ?5 AND consent_id IS ?6
                 AND COALESCE(output_mode, 'template_folder') = ?7
                 AND COALESCE(replace_behavior, 'auto_delete_original') = ?8",
            ).map_err(|e| e.to_string())?;
            let mut apply = tx.prepare(
                "UPDATE jobs SET batch_id = ?1, consent_id = ?2,
                 cleanup_policy = 'trash_after_each_file' WHERE id = ?3 AND queue_id = ?4",
            ).map_err(|e| e.to_string())?;
            for job in jobs {
                let row: Option<(Option<String>, Option<String>, Option<String>)> = read.query_row(
                    params![job.id, queue_id, job.source_path, job.input_bytes, job.status.as_str(),
                        job.consent_id, job.output_mode.as_str(), job.replace_behavior.as_str()],
                    |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<String>>(2)?,
                        ))
                    },
                ).optional().map_err(|e| e.to_string())?;
                let (fp_opt, recipe_opt, overrides_opt) =
                    row.ok_or("A reviewed job changed or vanished. Review cleanup again.")?;
                let fp_str = fp_opt.ok_or(
                    "A reviewed job is missing its source fingerprint. Review cleanup again.",
                )?;
                let db_fp = serde_json::from_str::<SourceFingerprint>(&fp_str).map_err(|_| {
                    "A reviewed job has an invalid source fingerprint. Review cleanup again."
                        .to_string()
                })?;
                let recipe_str = recipe_opt.ok_or(
                    "A reviewed job is missing its recipe. Review cleanup again.",
                )?;
                let db_recipe = serde_json::from_str::<EncodeRecipe>(&recipe_str).map_err(|_| {
                    "A reviewed job has an invalid recipe. Review cleanup again.".to_string()
                })?;
                let overrides_str = overrides_opt.ok_or(
                    "A reviewed job is missing its compatibility overrides. Review cleanup again.",
                )?;
                let db_overrides = serde_json::from_str::<CompatOverrides>(&overrides_str)
                    .map_err(|_| {
                        "A reviewed job has invalid compatibility overrides. Review cleanup again."
                            .to_string()
                    })?;
                if job.source_fingerprint.as_ref() != Some(&db_fp)
                    || db_recipe != job.recipe
                    || db_overrides != job.compat_overrides
                {
                    return Err("A reviewed source or recipe changed. Review cleanup again.".to_string());
                }
                if apply.execute(params![batch_id, consent_id, job.id, queue_id]).map_err(|e| e.to_string())? != 1 {
                    return Err("Could not bind cleanup to every reviewed job.".to_string());
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())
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
    pub staged_head_hash: Option<String>,
}

impl PublishIntentRecord {
    // A copied final output can have a new ID. A file still occupying the
    // staged path cannot: the saved size and head are not substitutes for it.
    pub(crate) fn matches_staged_file(&self, fp: &crate::models::SourceFingerprint) -> bool {
        !self.staged_file_id.is_empty()
            && !self.staged_volume_id.is_empty()
            && self.staged_file_id == fp.file_id
            && self.staged_volume_id == fp.volume_id
            && self.staged_size == fp.size_bytes
            && match self.staged_head_hash.as_deref() {
                Some(hash) => !hash.is_empty() && hash == fp.head_hash,
                None => !matches!(self.state.as_str(), "awaiting_exact_path_review" | "stopped_partial"),
            }
    }

    pub(crate) fn matches_job_attempt(&self, job: &crate::models::JobRecord) -> bool {
        self.job_id == job.id
            && !self.attempt_id.is_empty()
            && if self.state == "stopped_partial" {
                job.status == crate::models::JobStatus::Canceled
                    && job.current_attempt_id.as_ref() == Some(&self.attempt_id)
            } else {
                job.current_attempt_id.as_ref().is_none_or(|id| id == &self.attempt_id)
            }
    }

    pub(crate) fn unresolved(&self) -> bool {
        matches!(self.state.as_str(),
            "pending" | "failed" | "needs_attention" | "awaiting_confirmation"
                | "awaiting_exact_path_review" | "uncertain" | "stopped_partial"
        )
    }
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

