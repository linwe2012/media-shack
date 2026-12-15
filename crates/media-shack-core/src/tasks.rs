use crate::db::Database;
use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceBudgets {
    pub cpu_workers: usize,
    pub gpu_concurrency: usize,
    pub memory_limit_mb: usize,
    pub disk_io_concurrency: usize,
    pub max_ffmpeg_processes: usize,
    pub cache_max_mb: usize,
    pub throttle_analysis_while_transcoding: bool,
}

impl Default for ResourceBudgets {
    fn default() -> Self {
        Self {
            cpu_workers: 4,
            gpu_concurrency: 1,
            memory_limit_mb: 4096,
            disk_io_concurrency: 2,
            max_ffmpeg_processes: 2,
            cache_max_mb: 2048,
            throttle_analysis_while_transcoding: true,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Central user policy for background/asynchronous task categories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundTaskPolicy {
    #[serde(default = "default_true")]
    pub previews_enabled: bool,
    #[serde(default)]
    pub previews_paused: bool,
    #[serde(default = "default_true")]
    pub probing_enabled: bool,
    #[serde(default)]
    pub probing_paused: bool,
    #[serde(default = "default_true")]
    pub analysis_enabled: bool,
    #[serde(default)]
    pub analysis_paused: bool,
    #[serde(default = "default_true")]
    pub ocr_enabled: bool,
    #[serde(default)]
    pub ocr_paused: bool,
    #[serde(default = "default_true")]
    pub scan_enabled: bool,
    #[serde(default)]
    pub scan_paused: bool,
}

impl Default for BackgroundTaskPolicy {
    fn default() -> Self {
        Self {
            previews_enabled: true,
            previews_paused: false,
            probing_enabled: true,
            probing_paused: false,
            analysis_enabled: true,
            analysis_paused: false,
            ocr_enabled: true,
            ocr_paused: false,
            scan_enabled: true,
            scan_paused: false,
        }
    }
}

impl BackgroundTaskPolicy {
    pub fn is_group_enabled(&self, group: &str) -> bool {
        match group {
            "previews" => self.previews_enabled,
            "probing" => self.probing_enabled,
            "analysis" => self.analysis_enabled,
            "ocr" => self.ocr_enabled,
            "scan" => self.scan_enabled,
            _ => true,
        }
    }

    pub fn is_group_paused(&self, group: &str) -> bool {
        match group {
            "previews" => self.previews_paused,
            "probing" => self.probing_paused,
            "analysis" => self.analysis_paused,
            "ocr" => self.ocr_paused,
            "scan" => self.scan_paused,
            _ => false,
        }
    }
}

pub fn policy_group_for_task(task_type: &str, category: &str) -> &'static str {
    // User-requested encryption is independent of both decoder prefetch and AI analysis.
    if task_type == "cache_encryption_migration" { return "cache"; }
    // A user-launched repair is not automatic visual analysis. Changing an
    // unrelated group must not pause/cancel it or suggest live controls.
    if task_type == "video_repair" { return "repair"; }
    if task_type == "duplicate_scan" || category == "duplicates" { return "analysis"; }
    let tt = task_type.to_ascii_lowercase();
    let cat = category.to_ascii_lowercase();
    if tt.contains("ocr") || cat.contains("ocr") {
        "ocr"
    } else if tt.contains("poster") || tt.contains("preview") || cat.contains("preview") {
        "previews"
    } else if tt.contains("probe") || cat.contains("probe") {
        "probing"
    } else if tt.contains("dedup")
        || tt.contains("similar")
        || tt.contains("visual")
        || cat.contains("visual")
        || cat.contains("analysis")
    {
        "analysis"
    } else if tt.contains("scan") || cat.contains("catalog") || cat.contains("scan") {
        "scan"
    } else {
        "analysis"
    }
}

fn default_attempt_generation() -> i64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub task_type: String,
    pub category: String,
    pub target_file_keys: Vec<String>,
    pub priority: i32,
    pub state: String, // queued | running | paused | interrupted | completed | partial | failed | canceled
    pub progress_pct: f64,
    pub throughput_label: Option<String>,
    pub retry_count: i32,
    pub max_retries: i32,
    #[serde(default = "default_attempt_generation")]
    pub attempt_generation: i64,
    pub resource_kind: String,
    pub payload_json: String,
    pub error_message: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
}

impl TaskRecord {
    pub fn is_active(&self) -> bool {
        matches!(self.state.as_str(), "running" | "queued" | "paused")
    }

    /// A launched, one-shot repair cannot be paused or killed safely. Before
    /// launch the scheduler can still hold it or remove it from the queue.
    pub fn is_controllable(&self) -> bool {
        self.is_active() && !(self.task_type == "video_repair" && self.state == "running")
    }

    pub fn has_measured_progress(&self) -> bool {
        self.state == "running" && self.progress_pct > 0.0
            && !matches!(self.task_type.as_str(), "video_repair" | "scan_library_root" | "duplicate_scan")
    }

    pub fn is_preview_conversion(&self) -> bool {
        self.task_type == "cache_encryption_migration"
    }

    pub fn preview_direction(&self) -> Option<bool> {
        if !self.is_preview_conversion() {
            return None;
        }
        let payload = serde_json::from_str::<serde_json::Value>(&self.payload_json).ok();
        if let Some(encrypt) = payload.as_ref().and_then(|p| p["encrypt"].as_bool()) {
            return Some(encrypt);
        }
        let hint = payload.as_ref().and_then(|p| p["label"].as_str())
            .or(self.throughput_label.as_deref()).unwrap_or_default().to_ascii_lowercase();
        if hint.starts_with("decrypt") { Some(false) }
        else if hint.starts_with("encrypt") { Some(true) }
        else { None }
    }

    pub fn display_name(&self) -> String {
        if self.is_preview_conversion() {
            return match (self.preview_direction(), self.state.as_str()) {
                (Some(true), "running") => "Encrypting preview cache",
                (Some(false), "running") => "Decrypting preview cache",
                (Some(true), _) => "Encrypt preview cache",
                (Some(false), _) => "Decrypt preview cache",
                _ => "Preview cache encryption",
            }.to_owned();
        }
        match self.task_type.as_str() {
            "duplicate_scan" | "duplicate_similarity_scan" => "Find duplicates".into(),
            "scan_library" | "scan_library_root" => "Scan library".into(),
            "integrity_verify" | "verify_integrity_batch" | "integrity_verification" => "Verify file integrity".into(),
            "ocr_watermark_analysis" => "Read text and watermarks".into(),
            "semantic_embedding_index" => "Index semantic search".into(),
            "video_repair" => "Repair video".into(),
            "face_analysis" | "face_grouping" => "Group faces".into(),
            other => other.replace('_', " "),
        }
    }
}

/// RAII resource permit guard that always releases its slot and wakes waiting workers on Drop.
pub struct ResourcePermitGuard {
    kind: String,
    active_permits: Arc<Mutex<std::collections::HashMap<String, usize>>>,
    wake_cond: Arc<(Mutex<()>, Condvar)>,
}

impl Drop for ResourcePermitGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.active_permits.lock() {
            if let Some(count) = map.get_mut(&self.kind) {
                *count = count.saturating_sub(1);
            }
        }
        let (lock, cvar) = &*self.wake_cond;
        let _g = lock.lock();
        cvar.notify_all();
    }
}

#[derive(Clone)]
pub struct TaskManager {
    pub db: Database,
    pub cancel_flags: Arc<Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>>,
    pub pause_flags: Arc<Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>>,
    pub active_hdd_volumes: Arc<Mutex<HashSet<String>>>,
    active_permits: Arc<Mutex<std::collections::HashMap<String, usize>>>,
    cached_budgets: Arc<RwLock<Option<ResourceBudgets>>>,
    cached_policy: Arc<RwLock<Option<BackgroundTaskPolicy>>>,
    wake_cond: Arc<(Mutex<()>, Condvar)>,
}

impl TaskManager {
    pub fn new(db: Database) -> Self {
        Self {
            db,
            cancel_flags: Arc::new(Mutex::new(std::collections::HashMap::new())),
            pause_flags: Arc::new(Mutex::new(std::collections::HashMap::new())),
            active_hdd_volumes: Arc::new(Mutex::new(HashSet::new())),
            active_permits: Arc::new(Mutex::new(std::collections::HashMap::new())),
            cached_budgets: Arc::new(RwLock::new(None)),
            cached_policy: Arc::new(RwLock::new(None)),
            wake_cond: Arc::new((Mutex::new(()), Condvar::new())),
        }
    }

    fn notify_waiters(&self) {
        let (lock, cvar) = &*self.wake_cond;
        let _g = lock.lock();
        cvar.notify_all();
    }

    pub fn get_budgets(&self) -> Result<ResourceBudgets, String> {
        if let Ok(guard) = self.cached_budgets.read() {
            if let Some(ref b) = *guard {
                return Ok(b.clone());
            }
        }
        let loaded = self
            .db
            .get_setting::<ResourceBudgets>("resource_budgets")?
            .unwrap_or_default();
        if let Ok(mut guard) = self.cached_budgets.write() {
            *guard = Some(loaded.clone());
        }
        Ok(loaded)
    }

    pub fn save_budgets(&self, mut b: ResourceBudgets) -> Result<ResourceBudgets, String> {
        b.cpu_workers = b.cpu_workers.clamp(1, 32);
        b.gpu_concurrency = b.gpu_concurrency.clamp(1, 8);
        b.memory_limit_mb = b.memory_limit_mb.clamp(512, 65536);
        b.disk_io_concurrency = b.disk_io_concurrency.clamp(1, 8);
        b.max_ffmpeg_processes = b.max_ffmpeg_processes.clamp(1, 8);
        b.cache_max_mb = b.cache_max_mb.clamp(128, 102400);
        self.db.set_setting("resource_budgets", &b)?;
        self.db.set_setting(
            "analysis_cache_budget_bytes",
            &((b.cache_max_mb as u64) * 1024 * 1024),
        )?;
        if let Ok(mut guard) = self.cached_budgets.write() {
            *guard = Some(b.clone());
        }
        self.notify_waiters();
        Ok(b)
    }

    pub fn get_background_policy(&self) -> Result<BackgroundTaskPolicy, String> {
        if let Ok(guard) = self.cached_policy.read() {
            if let Some(ref p) = *guard {
                return Ok(p.clone());
            }
        }
        let loaded = self
            .db
            .get_setting::<BackgroundTaskPolicy>("background_task_policy")?
            .unwrap_or_default();
        if let Ok(mut guard) = self.cached_policy.write() {
            *guard = Some(loaded.clone());
        }
        Ok(loaded)
    }

    pub fn save_background_policy(
        &self,
        policy: BackgroundTaskPolicy,
    ) -> Result<BackgroundTaskPolicy, String> {
        let previous = self.get_background_policy()?;
        self.db.set_setting("background_task_policy", &policy)?;
        if let Ok(mut guard) = self.cached_policy.write() {
            *guard = Some(policy.clone());
        }
        if let Ok(tasks) = self.list_tasks() {
            for t in tasks {
                if !matches!(t.state.as_str(), "queued" | "running" | "paused") {
                    continue;
                }
                let group = policy_group_for_task(&t.task_type, &t.category);
                // Editing a different group must not undo a manual Pause.
                if group == "cache" || !t.is_controllable()
                    || (policy.is_group_enabled(group) == previous.is_group_enabled(group)
                        && policy.is_group_paused(group) == previous.is_group_paused(group)) {
                    continue;
                }
                if !policy.is_group_enabled(group) {
                    let _ = self.cancel_task(&t.id);
                } else if policy.is_group_paused(group) && t.state != "paused" {
                    let _ = self.pause_task(&t.id);
                } else if !policy.is_group_paused(group) && t.state == "paused" {
                    let _ = self.resume_task(&t.id);
                }
            }
        }
        self.notify_waiters();
        Ok(policy)
    }

    pub fn cancel_tasks_for_group(&self, group: &str) -> Result<usize, String> {
        let tasks = self.list_tasks()?;
        let mut count = 0usize;
        for t in tasks {
            if matches!(t.state.as_str(), "queued" | "running" | "paused")
                && policy_group_for_task(&t.task_type, &t.category) == group
                && self.cancel_task(&t.id).is_ok()
            {
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn pause_all_tasks(&self) -> Result<usize, String> {
        let tasks = self.list_tasks()?;
        let mut count = 0usize;
        for t in tasks {
            if matches!(t.state.as_str(), "queued" | "running")
                && self.pause_task(&t.id).is_ok()
            {
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn resume_all_tasks(&self) -> Result<usize, String> {
        let policy = self.get_background_policy().unwrap_or_default();
        let tasks = self.list_tasks()?;
        let mut count = 0usize;
        for t in tasks {
            if t.state == "paused" {
                let group = policy_group_for_task(&t.task_type, &t.category);
                if policy.is_group_enabled(group)
                    && !policy.is_group_paused(group)
                    && self.resume_task(&t.id).is_ok()
                {
                    count += 1;
                }
            }
        }
        Ok(count)
    }

    pub fn enqueue_task(
        &self,
        task_type: &str,
        category: &str,
        target_file_keys: Vec<String>,
        priority: i32,
        resource_kind: &str,
        payload: serde_json::Value,
    ) -> Result<TaskRecord, String> {
        self.enqueue_task_internal(task_type, category, target_file_keys, priority, resource_kind, payload, false)
            .map(|(task, _created)| task)
    }

    /// Reuse an identical active task instead of scheduling duplicate work.
    /// The lookup and insert share the database lock so concurrent callers cannot race.
    pub fn enqueue_task_or_get(
        &self,
        task_type: &str,
        category: &str,
        target_file_keys: Vec<String>,
        priority: i32,
        resource_kind: &str,
        payload: serde_json::Value,
    ) -> Result<(TaskRecord, bool), String> {
        self.enqueue_task_internal(task_type, category, target_file_keys, priority, resource_kind, payload, true)
    }

    fn enqueue_task_internal(
        &self,
        task_type: &str,
        category: &str,
        target_file_keys: Vec<String>,
        priority: i32,
        resource_kind: &str,
        payload: serde_json::Value,
        reuse_identical_active: bool,
    ) -> Result<(TaskRecord, bool), String> {
        let group = policy_group_for_task(task_type, category);
        if let Ok(policy) = self.get_background_policy() {
            if !policy.is_group_enabled(group) {
                return Err(format!(
                    "Background task category '{group}' is disabled in Background Tasks."
                ));
            }
        }
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        let targets_json = serde_json::to_string(&target_file_keys).map_err(|e| e.to_string())?;
        let payload_json = payload.to_string();
        let conn = self.db.lock_conn()?;
        use rusqlite::OptionalExtension;
        if reuse_identical_active {
          if let Some(task) = conn
            .query_row(
                "SELECT id, task_type, category, target_file_keys_json, priority, state,
                        progress_pct, throughput_label, retry_count, max_retries, resource_kind,
                        payload_json, error_message, created_at, updated_at, completed_at,
                        COALESCE(attempt_generation, 1)
                 FROM analysis_jobs
                 WHERE task_type = ?1 AND category = ?2 AND target_file_keys_json = ?3
                   AND payload_json = ?4 AND state IN ('queued', 'running', 'paused')
                 ORDER BY created_at DESC LIMIT 1",
                params![task_type, category, targets_json, payload_json],
                Self::row_to_task,
            )
            .optional()
            .map_err(|e| e.to_string())?
        {
            return Ok((task, false));
          }
        }
        conn.execute(
            "INSERT INTO analysis_jobs (
                id, task_type, category, target_file_keys_json, priority, state,
                progress_pct, retry_count, max_retries, attempt_generation, resource_kind, payload_json, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, 'queued', 0.0, 0, 2, 1, ?6, ?7, ?8, ?8)",
            params![id, task_type, category, targets_json, priority, resource_kind, payload_json, now],
        )
        .map_err(|e| e.to_string())?;
        drop(conn);
        Ok((TaskRecord {
            id,
            task_type: task_type.to_string(),
            category: category.to_string(),
            target_file_keys,
            priority,
            state: "queued".to_string(),
            progress_pct: 0.0,
            throughput_label: None,
            retry_count: 0,
            max_retries: 2,
            attempt_generation: 1,
            resource_kind: resource_kind.to_string(),
            payload_json,
            error_message: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }, true))
    }

    /// Start a new attempt generation for a failed, canceled, or interrupted task.
    /// Any delayed updates from older generations are rejected by `update_task_progress_for_attempt`.
    pub fn retry_task(&self, task_id: &str) -> Result<TaskRecord, String> {
        let now = Utc::now().timestamp();
        {
            let conn = self.db.lock_conn()?;
            let changed = conn
                .execute(
                    "UPDATE analysis_jobs SET
                        state = 'queued',
                        attempt_generation = COALESCE(attempt_generation, 1) + 1,
                        retry_count = retry_count + 1,
                        progress_pct = 0.0,
                        throughput_label = NULL,
                        error_message = NULL,
                        completed_at = NULL,
                        updated_at = ?1
                     WHERE id = ?2
                       AND state IN ('failed', 'canceled', 'interrupted')",
                    params![now, task_id],
                )
                .map_err(|e| e.to_string())?;
            if changed == 0 {
                return Err(
                    "Task is not in a retryable state (failed, canceled, or interrupted)."
                        .to_string(),
                );
            }
        }
        self.notify_waiters();
        self.get_task(task_id)?
            .ok_or_else(|| "Task not found after retry".to_string())
    }

    /// Applies progress or completion ONLY if `attempt_generation` matches and the task is not terminal.
    /// Returns `Ok(true)` if the transition was applied, `Ok(false)` if rejected as stale.
    pub fn update_task_progress_for_attempt(
        &self,
        task_id: &str,
        expected_generation: i64,
        state: &str,
        progress_pct: f64,
        throughput_label: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<bool, String> {
        self.update_progress(task_id, Some(expected_generation), state, progress_pct, throughput_label, error_message)
    }

    fn update_progress(
        &self,
        task_id: &str,
        expected_generation: Option<i64>,
        state: &str,
        progress_pct: f64,
        throughput_label: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<bool, String> {
        let now = Utc::now().timestamp();
        let is_terminal = matches!(state, "completed" | "failed" | "partial" | "canceled" | "interrupted");
        let completed_at = if is_terminal { Some(now) } else { None };
        let conn = self.db.lock_conn()?;
        let changed = conn.execute(
            "UPDATE analysis_jobs SET
                state = CASE WHEN state='paused' AND ?1='running' THEN state ELSE ?1 END,
                progress_pct = ?2,
                throughput_label = COALESCE(?3, throughput_label),
                error_message = ?4,
                updated_at = ?5,
                completed_at = COALESCE(?6, completed_at)
             WHERE id = ?7
               AND (?8 IS NULL OR COALESCE(attempt_generation, 1) = ?8)
               AND state IN ('queued', 'running', 'paused')",
            params![
                state,
                progress_pct.clamp(0.0, 100.0),
                throughput_label,
                error_message,
                now,
                completed_at,
                task_id,
                expected_generation
            ],
        )
        .map_err(|e| e.to_string())?;
        if changed > 0 && is_terminal {
            if let Ok(mut cf) = self.cancel_flags.lock() {
                cf.remove(task_id);
            }
            if let Ok(mut pf) = self.pause_flags.lock() {
                pf.remove(task_id);
            }
            drop(conn);
            self.notify_waiters();
        }
        Ok(changed > 0)
    }

    pub fn update_task_progress(
        &self,
        task_id: &str,
        state: &str,
        progress_pct: f64,
        throughput_label: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<(), String> {
        self.update_progress(task_id, None, state, progress_pct, throughput_label, error_message)
            .map(|_| ())
    }

    /// Atomically arbitrate a queued repair against Pause and Stop. The worker
    /// may retry only while the queued operation still belongs to this attempt.
    pub fn begin_single_repair(&self, id: &str, generation: i64) -> Result<bool, String> {
        let conn = self.db.lock_conn()?;
        let changed = conn.execute(
            "UPDATE analysis_jobs SET state='running', throughput_label='Diagnosing and recovering…', updated_at=?1
             WHERE id=?2 AND task_type='video_repair' AND attempt_generation=?3 AND state='queued'",
            params![Utc::now().timestamp(), id, generation],
        ).map_err(|e| e.to_string())?;
        if changed > 0 { return Ok(true); }
        let paused = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM analysis_jobs WHERE id=?1 AND attempt_generation=?2
             AND task_type='video_repair' AND state='paused')", params![id, generation],
            |row| row.get::<_, bool>(0),
        ).map_err(|e| e.to_string())?;
        if paused { Ok(false) } else { Err("Repair is no longer queued.".into()) }
    }

    fn row_to_task(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRecord> {
        let tjson: String = r.get(3)?;
        Ok(TaskRecord {
            id: r.get(0)?,
            task_type: r.get(1)?,
            category: r.get(2)?,
            target_file_keys: serde_json::from_str(&tjson).unwrap_or_default(),
            priority: r.get(4)?,
            state: r.get(5)?,
            progress_pct: r.get(6)?,
            throughput_label: r.get(7)?,
            retry_count: r.get(8)?,
            max_retries: r.get(9)?,
            attempt_generation: r.get::<_, Option<i64>>(16)?.unwrap_or(1),
            resource_kind: r.get(10)?,
            payload_json: r.get(11)?,
            error_message: r.get(12)?,
            created_at: r.get(13)?,
            updated_at: r.get(14)?,
            completed_at: r.get(15)?,
        })
    }

    pub fn get_task(&self, task_id: &str) -> Result<Option<TaskRecord>, String> {
        use rusqlite::OptionalExtension;
        let conn = self.db.lock_conn()?;
        conn.query_row(
            "SELECT id, task_type, category, target_file_keys_json, priority, state,
                    progress_pct, throughput_label, retry_count, max_retries, resource_kind,
                    payload_json, error_message, created_at, updated_at, completed_at,
                    COALESCE(attempt_generation, 1)
             FROM analysis_jobs WHERE id = ?1",
            params![task_id],
            Self::row_to_task,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn list_tasks(&self) -> Result<Vec<TaskRecord>, String> {
        // Never let history paging hide a live job from its controls
        // (including Stop All). Keep the last preview conversion available
        // for Settings after restart, even behind a large unrelated backlog.
        let conn = self.db.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, task_type, category, target_file_keys_json, priority, state,
                    progress_pct, throughput_label, retry_count, max_retries, resource_kind,
                    payload_json, error_message, created_at, updated_at, completed_at,
                    COALESCE(attempt_generation, 1)
             FROM analysis_jobs
             WHERE state IN ('running','queued','paused')
                OR rowid IN (SELECT rowid FROM analysis_jobs
                             WHERE state NOT IN ('running','queued','paused')
                             ORDER BY created_at DESC, rowid DESC LIMIT 200)
                OR rowid = (SELECT rowid FROM analysis_jobs
                            WHERE task_type='cache_encryption_migration'
                            ORDER BY created_at DESC, rowid DESC LIMIT 1)
             ORDER BY CASE WHEN state IN ('running','queued','paused') THEN 0 ELSE 1 END,
                      created_at DESC, rowid DESC",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], Self::row_to_task).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn list_tasks_paged(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<TaskRecord>, usize), String> {
        let conn = self.db.lock_conn()?;
        let total: usize = conn
            .query_row("SELECT COUNT(*) FROM analysis_jobs", [], |r| {
                r.get::<_, i64>(0)
            })
            .map_err(|e| e.to_string())?
            .max(0) as usize;
        let lim = limit.clamp(1, 1000) as i64;
        let mut stmt = conn
            .prepare(
                "SELECT id, task_type, category, target_file_keys_json, priority, state,
                        progress_pct, throughput_label, retry_count, max_retries, resource_kind,
                        payload_json, error_message, created_at, updated_at, completed_at,
                        COALESCE(attempt_generation, 1)
                 FROM analysis_jobs
                 ORDER BY CASE state WHEN 'running' THEN 0 WHEN 'queued' THEN 1 WHEN 'paused' THEN 2 ELSE 3 END,
                          priority ASC, created_at DESC, id ASC
                 LIMIT ?1 OFFSET ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![lim, offset as i64], Self::row_to_task)
            .map_err(|e| e.to_string())?;
        let items = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok((items, total))
    }

    pub fn register_control_flags(&self, task_id: &str) -> (Arc<AtomicBool>, Arc<AtomicBool>) {
        self.register_worker_controls(task_id, None, None)
    }

    /// Register the flags the worker actually watches, including GUI-owned
    /// flags. A second, disconnected pair would only stop the task on paper.
    pub(crate) fn register_worker_controls(
        &self,
        task_id: &str,
        cancel: Option<Arc<AtomicBool>>,
        pause: Option<Arc<AtomicBool>>,
    ) -> (Arc<AtomicBool>, Arc<AtomicBool>) {
        let cancel = cancel.unwrap_or_default();
        let pause = pause.unwrap_or_default();
        // Lock order is always database -> flags. Keep this fence through
        // registration, Pause/Stop and terminal flag retirement: a Retry of
        // the same ID must not install a new pair under an old transition.
        // A command issued before registration must also take effect.
        let Ok(conn) = self.db.lock_conn() else {
            cancel.store(true, Ordering::Relaxed);
            return (cancel, pause);
        };
        let state = conn.query_row(
            "SELECT state FROM analysis_jobs WHERE id=?1",
            [task_id], |row| row.get::<_, String>(0),
        );
        match state.as_deref() {
            Ok("queued" | "running") => {}
            Ok("paused") => pause.store(true, Ordering::Relaxed),
            _ => {
                cancel.store(true, Ordering::Relaxed);
                return (cancel, pause);
            }
        }
        if let Ok(mut cf) = self.cancel_flags.lock() {
            cf.insert(task_id.to_string(), cancel.clone());
        }
        if let Ok(mut pf) = self.pause_flags.lock() {
            pf.insert(task_id.to_string(), pause.clone());
        }
        drop(conn);
        (cancel, pause)
    }

    pub fn pause_task(&self, task_id: &str) -> Result<(), String> {
        let conn = self.db.lock_conn()?;
        let changed = conn.execute(
            "UPDATE analysis_jobs SET state = 'paused', updated_at = ?1
             WHERE id = ?2 AND state IN ('queued', 'running')
               AND NOT (task_type='video_repair' AND state='running')",
            params![Utc::now().timestamp(), task_id],
        )
        .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("Task has finished or cannot be paused.".to_string());
        }
        if let Ok(pf) = self.pause_flags.lock() {
            if let Some(flag) = pf.get(task_id) {
                flag.store(true, Ordering::Relaxed);
            }
        }
        drop(conn);
        self.notify_waiters();
        Ok(())
    }

    pub fn resume_task(&self, task_id: &str) -> Result<(), String> {
        let conn = self.db.lock_conn()?;
        let changed = conn.execute(
            "UPDATE analysis_jobs SET state = CASE WHEN task_type='video_repair' THEN 'queued' ELSE 'running' END,
               updated_at = ?1 WHERE id = ?2 AND state = 'paused'",
            params![Utc::now().timestamp(), task_id],
        )
        .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("Task is not paused and cannot be resumed.".to_string());
        }
        if let Ok(pf) = self.pause_flags.lock() {
            if let Some(flag) = pf.get(task_id) {
                flag.store(false, Ordering::Relaxed);
            }
        }
        drop(conn);
        self.notify_waiters();
        Ok(())
    }

    pub fn cancel_task(&self, task_id: &str) -> Result<(), String> {
        let now = Utc::now().timestamp();
        let conn = self.db.lock_conn()?;
        let changed = conn.execute(
            "UPDATE analysis_jobs SET state = 'canceled', updated_at = ?1, completed_at = COALESCE(completed_at, ?1)
             WHERE id = ?2 AND state IN ('queued', 'running', 'paused', 'interrupted')
               AND NOT (task_type='video_repair' AND state='running')",
            params![now, task_id],
        )
        .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("Task has finished or can no longer be stopped.".to_string());
        }
        self.signal_stopped(task_id);
        drop(conn);
        self.notify_waiters();
        Ok(())
    }

    fn signal_stopped(&self, id: &str) {
        if let Ok(mut cf) = self.cancel_flags.lock() {
            if let Some(flag) = cf.remove(id) {
                flag.store(true, Ordering::Relaxed);
            }
        }
        if let Ok(mut pf) = self.pause_flags.lock() {
            pf.remove(id);
        }
    }

    pub fn cancel_all_tasks(&self) -> Result<usize, String> {
        // Notify only workers whose transition committed. A previous partial
        // result, interrupted job or now-running one-shot repair is not a target.
        let conn = self.db.lock_conn()?;
        let stopped = {
            let mut stmt = conn.prepare(
                "UPDATE analysis_jobs SET state='canceled', updated_at=?1, completed_at=?1
                 WHERE state IN ('queued','running','paused')
                   AND NOT (task_type='video_repair' AND state='running')
                 RETURNING id"
            ).map_err(|e| e.to_string())?;
            let ids = stmt.query_map([Utc::now().timestamp()], |row| row.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            ids.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
        };
        for id in &stopped {
            self.signal_stopped(id);
        }
        drop(conn);
        self.notify_waiters();
        Ok(stopped.len())
    }

    pub fn set_task_priority(&self, task_id: &str, priority: i32) -> Result<(), String> {
        let conn = self.db.lock_conn()?;
        conn.execute(
            "UPDATE analysis_jobs SET priority = ?1, updated_at = ?2 WHERE id = ?3",
            params![priority.clamp(1, 10), Utc::now().timestamp(), task_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Reconcile any background analysis tasks left `running`, `queued`, or `paused`
    /// on unexpected exit so no orphaned zombie rows remain without live workers.
    pub fn reconcile_interrupted_tasks_on_launch(&self) -> Result<usize, String> {
        let now = Utc::now().timestamp();
        let conn = self.db.lock_conn()?;
        let queued_updated = conn
            .execute(
                "UPDATE analysis_jobs SET state = 'interrupted', error_message = 'Did not start before previous exit — re-run from its workspace to start a fresh attempt', updated_at = ?1
                 WHERE state = 'queued'",
                params![now],
            )
            .map_err(|e| e.to_string())?;
        let active_updated = conn
            .execute(
                "UPDATE analysis_jobs SET state = 'interrupted', error_message = 'Interrupted by previous exit — re-run from its workspace to start a fresh attempt', updated_at = ?1
                 WHERE state IN ('running', 'paused')",
                params![now],
            )
            .map_err(|e| e.to_string())?;
        Ok(queued_updated + active_updated)
    }

    /// Acquire a per-volume HDD I/O lock if storage_kind is mechanical/unknown, serializing heavy random-access ops on HDDs.
    pub fn acquire_volume_io_guard(&self, volume_id: &str, storage_kind: &str) {
        if storage_kind == "ssd" {
            return;
        }
        let (lock, cvar) = &*self.wake_cond;
        loop {
            if let Ok(mut set) = self.active_hdd_volumes.lock() {
                if !set.contains(volume_id) {
                    set.insert(volume_id.to_string());
                    return;
                }
            }
            if let Ok(guard) = lock.lock() {
                let _ = cvar.wait_timeout(guard, std::time::Duration::from_millis(80));
            }
        }
    }

    pub fn release_volume_io_guard(&self, volume_id: &str) {
        if let Ok(mut set) = self.active_hdd_volumes.lock() {
            set.remove(volume_id);
        }
        self.notify_waiters();
    }

    /// Wait while transcoding is active and `throttle_analysis_while_transcoding` is enabled, or task is paused.
    pub fn wait_for_budget_or_pause(
        &self,
        scheduler: &crate::scheduler::Scheduler,
        pause_flag: Option<&Arc<AtomicBool>>,
        cancel_flag: Option<&Arc<AtomicBool>>,
    ) {
        let (lock, cvar) = &*self.wake_cond;
        loop {
            if cancel_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
            {
                return;
            }
            let paused = pause_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false);
            let transcode_active = scheduler.has_active_encode();
            let throttle = self.should_throttle_for_transcode(transcode_active);
            if !paused && !throttle {
                return;
            }
            if let Ok(guard) = lock.lock() {
                let _ = cvar.wait_timeout(guard, std::time::Duration::from_millis(150));
            }
        }
    }

    /// Check if heavy background analysis should throttle because transcoding is active
    pub fn should_throttle_for_transcode(&self, has_active_transcode: bool) -> bool {
        if !has_active_transcode {
            return false;
        }
        self.get_budgets()
            .map(|b| b.throttle_analysis_while_transcoding)
            .unwrap_or(true)
    }

    fn budget_limit_for_kind(&self, kind: &str) -> usize {
        let b = self.get_budgets().unwrap_or_default();
        match kind {
            "ffmpeg" => b.max_ffmpeg_processes.clamp(1, 8),
            "gpu" => b.gpu_concurrency.clamp(1, 8),
            "disk_io" => b.disk_io_concurrency.clamp(1, 8),
            _ => b.cpu_workers.clamp(1, 32),
        }
    }

    /// Acquire a bounded concurrency permit for `kind` (`"ffmpeg"`, `"cpu"`, `"gpu"`, `"disk_io"`).
    /// Blocks on `wake_cond` until capacity is available or `cancel_flag` is signaled.
    /// The returned guard releases the permit automatically on Drop (including errors/panics).
    pub fn acquire_resource_permit(
        &self,
        kind: &str,
        cancel_flag: Option<&Arc<AtomicBool>>,
    ) -> Option<ResourcePermitGuard> {
        let (lock, cvar) = &*self.wake_cond;
        loop {
            if cancel_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
            {
                return None;
            }
            let limit = self.budget_limit_for_kind(kind);
            if let Ok(mut map) = self.active_permits.lock() {
                let count = map.entry(kind.to_string()).or_insert(0);
                if *count < limit {
                    *count += 1;
                    return Some(ResourcePermitGuard {
                        kind: kind.to_string(),
                        active_permits: self.active_permits.clone(),
                        wake_cond: self.wake_cond.clone(),
                    });
                }
            }
            if let Ok(guard) = lock.lock() {
                let _ = cvar.wait_timeout(guard, std::time::Duration::from_millis(80));
            }
        }
    }

    pub fn active_permit_count(&self, kind: &str) -> usize {
        self.active_permits
            .lock()
            .ok()
            .and_then(|m| m.get(kind).copied())
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_manager() -> (TaskManager, PathBuf) {
        let dir = std::env::temp_dir().join(format!("media_shack_tasks_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        (TaskManager::new(db), dir)
    }

    #[test]
    fn legacy_progress_and_unrelated_preferences_cannot_resume_a_paused_job() {
        let (tm, dir) = temp_manager();
        let item = tm.enqueue_task("integrity_verification", "integrity", vec![], 4, "disk_io", serde_json::json!({})).unwrap();
        assert_eq!(item.display_name(), "Verify file integrity");
        let (cancel, pause) = tm.register_control_flags(&item.id);
        tm.pause_task(&item.id).unwrap();
        tm.update_task_progress(&item.id, "running", 25., Some("1/4 verified"), None).unwrap();
        let mut policy = tm.get_background_policy().unwrap();
        policy.previews_enabled = false;
        tm.save_background_policy(policy).unwrap();
        assert!(pause.load(Ordering::Relaxed));
        let waiting = tm.get_task(&item.id).unwrap().unwrap();
        assert_eq!((waiting.state.as_str(), waiting.progress_pct), ("paused", 25.));
        assert!(!waiting.has_measured_progress());
        tm.resume_task(&item.id).unwrap();
        assert!(tm.get_task(&item.id).unwrap().unwrap().has_measured_progress());
        tm.cancel_task(&item.id).unwrap();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(!tm.update_task_progress_for_attempt(&item.id, 1, "completed", 100., None, None).unwrap());
        assert!(tm.cancel_flags.lock().unwrap().is_empty());
        assert!(tm.pause_flags.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_all_preserves_partial_and_interrupted_outcomes_and_a_running_repair() {
        let (tm, dir) = temp_manager();
        let enqueue = |kind: &str| tm.enqueue_task(kind, "analysis", vec![], 2, "cpu", serde_json::json!({})).unwrap();
        let partial = enqueue("ocr_watermark_analysis");
        let interrupted = enqueue("semantic_embedding_index");
        tm.register_control_flags(&partial.id);
        assert!(tm.update_task_progress_for_attempt(&partial.id, 1, "partial", 100., None, Some("1 failed")).unwrap());
        assert!(tm.get_task(&partial.id).unwrap().unwrap().completed_at.is_some());
        assert_eq!(tm.reconcile_interrupted_tasks_on_launch().unwrap(), 1);
        let repair = enqueue("video_repair");
        let (repair_cancel, _) = tm.register_control_flags(&repair.id);
        assert!(repair.is_controllable());
        tm.pause_task(&repair.id).unwrap();
        assert!(!tm.begin_single_repair(&repair.id, 1).unwrap());
        tm.resume_task(&repair.id).unwrap();
        assert!(tm.begin_single_repair(&repair.id, 1).unwrap());
        let live = tm.get_task(&repair.id).unwrap().unwrap();
        assert!(!live.is_controllable() && !live.has_measured_progress());
        assert!(tm.pause_task(&repair.id).is_err());
        assert!(tm.cancel_task(&repair.id).is_err());
        assert_eq!(policy_group_for_task("duplicate_scan", "duplicates"), "analysis");
        assert_eq!(policy_group_for_task("video_repair", "repair"), "repair");
        let mut policy = tm.get_background_policy().unwrap();
        policy.analysis_enabled = false;
        tm.save_background_policy(policy).unwrap();
        let queued = enqueue("video_repair");
        let (queued_cancel, _) = tm.register_control_flags(&queued.id);
        assert_eq!(tm.cancel_all_tasks().unwrap(), 1);
        assert!(queued_cancel.load(Ordering::Relaxed));
        assert!(!repair_cancel.load(Ordering::Relaxed));
        assert!(tm.begin_single_repair(&queued.id, 1).is_err());
        assert_eq!(tm.cancel_all_tasks().unwrap(), 0);
        for (id, state) in [(&partial.id, "partial"), (&interrupted.id, "interrupted")] {
            tm.update_task_progress(id, "running", 20., None, None).unwrap();
            assert_eq!(tm.get_task(id).unwrap().unwrap().state, state);
        }
        assert!(tm.cancel_task(&partial.id).is_err());
        assert!(tm.update_task_progress_for_attempt(&repair.id, 1, "completed", 100., None, None).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_and_resume_preserve_progress_and_throughput() {
        let (tm, dir) = temp_manager();
        let task = tm
            .enqueue_task("scan", "catalog", vec![], 5, "cpu", serde_json::json!({}))
            .unwrap();
        tm.update_task_progress(&task.id, "running", 42.5, Some("120 MB/s"), None)
            .unwrap();

        tm.pause_task(&task.id).unwrap();
        let paused = tm
            .list_tasks()
            .unwrap()
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap();
        assert_eq!(paused.state, "paused");
        assert!((paused.progress_pct - 42.5).abs() < 0.01);
        assert_eq!(paused.throughput_label.as_deref(), Some("120 MB/s"));

        tm.resume_task(&task.id).unwrap();
        let resumed = tm
            .list_tasks()
            .unwrap()
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap();
        assert_eq!(resumed.state, "running");
        assert!((resumed.progress_pct - 42.5).abs() < 0.01);
        assert_eq!(resumed.throughput_label.as_deref(), Some("120 MB/s"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_worker_progress_cannot_overwrite_terminal_canceled_state() {
        let (tm, dir) = temp_manager();
        let task = tm
            .enqueue_task(
                "duplicate_scan",
                "duplicates",
                vec![],
                5,
                "cpu",
                serde_json::json!({}),
            )
            .unwrap();
        tm.update_task_progress(&task.id, "running", 60.0, Some("4 files/s"), None)
            .unwrap();

        tm.cancel_task(&task.id).unwrap();
        // Simulate a stale worker reporting running or completed after cancel
        tm.update_task_progress(&task.id, "running", 75.0, Some("5 files/s"), None)
            .unwrap();
        tm.update_task_progress(&task.id, "completed", 100.0, None, None)
            .unwrap();

        let rec = tm
            .list_tasks()
            .unwrap()
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap();
        assert_eq!(rec.state, "canceled");
        assert!((rec.progress_pct - 60.0).abs() < 0.01);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_interrupted_tasks_marks_interrupted_not_paused() {
        let (tm, dir) = temp_manager();
        let running = tm
            .enqueue_task("scan", "catalog", vec![], 5, "cpu", serde_json::json!({}))
            .unwrap();
        tm.update_task_progress(&running.id, "running", 30.0, None, None)
            .unwrap();
        let queued = tm
            .enqueue_task(
                "hash",
                "duplicates",
                vec![],
                5,
                "cpu",
                serde_json::json!({}),
            )
            .unwrap();

        let paused = tm
            .enqueue_task("ocr_analyze", "ocr", vec![], 5, "cpu", serde_json::json!({}))
            .unwrap();
        tm.update_task_progress(&paused.id, "running", 15.0, None, None)
            .unwrap();
        tm.pause_task(&paused.id).unwrap();

        let count = tm.reconcile_interrupted_tasks_on_launch().unwrap();
        assert_eq!(count, 3);

        let tasks = tm.list_tasks().unwrap();
        for id in [&running.id, &queued.id, &paused.id] {
            let rec = tasks.iter().find(|t| &t.id == id).unwrap();
            assert_eq!(rec.state, "interrupted");
            let msg = rec.error_message.as_deref().unwrap_or("");
            assert!(
                msg.contains("re-run from its workspace"),
                "expected honest recovery hint, got: {msg}"
            );
        }
        let queued_rec = tasks.iter().find(|t| t.id == queued.id).unwrap();
        assert!(queued_rec.error_message.as_deref().unwrap_or("").contains("Did not start"));

        // Invalid state transitions must return Err instead of silent Ok(())
        assert!(tm.pause_task(&running.id).is_err());
        assert!(tm.resume_task(&paused.id).is_err());
        tm.cancel_task(&running.id).unwrap();
        assert!(tm.cancel_task(&running.id).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_stop_retires_its_flags_before_the_same_id_can_retry() {
        for all in [false, true] {
            let (tm, dir) = temp_manager();
            let first = tm.enqueue_task("scan", "catalog", vec![], 5, "cpu", serde_json::json!({})).unwrap();
            tm.pause_task(&first.id).unwrap();
            let (old, paused) = tm.register_control_flags(&first.id);
            assert!(paused.load(Ordering::Relaxed));
            let lock = tm.cancel_flags.lock().unwrap();
            let observer = rusqlite::Connection::open(tm.db.db_path()).unwrap();
            let id = first.id.clone();
            let worker = tm.clone();
            let stop = std::thread::spawn(move || {
                if all {
                    assert_eq!(worker.cancel_all_tasks().unwrap(), 1);
                } else {
                    worker.cancel_task(&id).unwrap();
                }
            });
            // Observe the committed SQL via a second connection while the old
            // worker is deliberately parked just before signaling its flags.
            let start = std::time::Instant::now();
            loop {
                let state: String = observer.query_row(
                    "SELECT state FROM analysis_jobs WHERE id=?1", [&first.id], |r| r.get(0),
                ).unwrap();
                if state == "canceled" { break; }
                assert!(start.elapsed().as_secs() < 10);
                std::thread::yield_now();
            }
            assert!(matches!(tm.db.conn.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
            let worker = tm.clone();
            let id = first.id.clone();
            let retry = std::thread::spawn(move || {
                let second = worker.retry_task(&id).unwrap();
                let controls = worker.register_control_flags(&id);
                (second, controls)
            });
            drop(lock);
            stop.join().unwrap();
            let (second, (new, _)) = retry.join().unwrap();
            assert!(old.load(Ordering::Relaxed));
            assert_eq!(second.attempt_generation, 2);
            assert!(!new.load(Ordering::Relaxed));
            assert!(!tm.update_task_progress_for_attempt(&first.id, 1, "completed", 100., None, None).unwrap());
            tm.cancel_task(&second.id).unwrap();
            assert!(new.load(Ordering::Relaxed));
            let (late, _) = tm.register_control_flags(&second.id);
            assert!(late.load(Ordering::Relaxed));
            drop(observer);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn delayed_attempt_a_updates_rejected_after_retry_as_attempt_b() {
        let (tm, dir) = temp_manager();
        let attempt_a = tm
            .enqueue_task("scan", "catalog", vec![], 5, "cpu", serde_json::json!({}))
            .unwrap();
        assert_eq!(attempt_a.attempt_generation, 1);
        assert!(tm
            .update_task_progress_for_attempt(&attempt_a.id, 1, "running", 35.0, Some("10/s"), None)
            .unwrap());
        tm.cancel_task(&attempt_a.id).unwrap();

        // Retry starts generation 2 (attempt B)
        let attempt_b = tm.retry_task(&attempt_a.id).unwrap();
        assert_eq!(attempt_b.attempt_generation, 2);
        assert_eq!(attempt_b.state, "queued");
        assert!(tm
            .update_task_progress_for_attempt(
                &attempt_b.id,
                2,
                "running",
                12.0,
                Some("attempt B"),
                None
            )
            .unwrap());

        // Stale delayed progress and completion from attempt A (generation 1) MUST be rejected
        assert!(!tm
            .update_task_progress_for_attempt(
                &attempt_a.id,
                1,
                "running",
                95.0,
                Some("stale A"),
                None
            )
            .unwrap());
        assert!(!tm
            .update_task_progress_for_attempt(
                &attempt_a.id,
                1,
                "completed",
                100.0,
                Some("stale A done"),
                None
            )
            .unwrap());

        let cur = tm.get_task(&attempt_a.id).unwrap().unwrap();
        assert_eq!(cur.state, "running");
        assert_eq!(cur.attempt_generation, 2);
        assert!((cur.progress_pct - 12.0).abs() < 0.01);
        assert_eq!(cur.throughput_label.as_deref(), Some("attempt B"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_scan_controls_reach_the_frontend_worker_flags() {
        let (tm, dir) = temp_manager();
        let task = tm.enqueue_task("duplicate_scan", "duplicates", vec![], 2, "disk_io", serde_json::json!({})).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        tm.register_worker_controls(&task.id, Some(cancel.clone()), Some(pause.clone()));
        tm.pause_task(&task.id).unwrap();
        assert!(pause.load(Ordering::Relaxed));
        tm.update_task_progress_for_attempt(&task.id, task.attempt_generation, "running", 5.0, None, None).unwrap();
        assert_eq!(tm.get_task(&task.id).unwrap().unwrap().state, "paused");
        tm.resume_task(&task.id).unwrap();
        assert!(!pause.load(Ordering::Relaxed));
        tm.cancel_task(&task.id).unwrap();
        assert!(cancel.load(Ordering::Relaxed));
        drop(tm);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn active_tasks_and_last_preview_result_survive_a_large_backlog() {
        let (tm, dir) = temp_manager();
        let first = tm.enqueue_task(
            "cache_encryption_migration", "cache", vec![], 2, "disk_io",
            serde_json::json!({"encrypt": false}),
        ).unwrap();
        tm.update_task_progress(&first.id, "failed", 17., None, Some("disk full")).unwrap();
        let last = tm.enqueue_task(
            "cache_encryption_migration", "cache", vec![], 2, "disk_io",
            serde_json::json!({"encrypt": true}),
        ).unwrap();
        tm.pause_task(&last.id).unwrap();
        tm.update_task_progress_for_attempt(&last.id, 1, "running", 25., None, None).unwrap();
        tm.save_background_policy(BackgroundTaskPolicy { previews_enabled: false, ..Default::default() }).unwrap();
        let paused = tm.get_task(&last.id).unwrap().unwrap();
        assert_eq!(paused.state, "paused");
        assert_eq!(paused.preview_direction(), Some(true));
        tm.update_task_progress(&last.id, "failed", 25., None, Some("cache error")).unwrap();
        for i in 0..210 {
            let task = tm.enqueue_task("scan", "catalog", vec![], 5, "cpu", serde_json::json!({})).unwrap();
            tm.update_task_progress(&task.id, "completed", 100., None, None).unwrap();
            tm.enqueue_task("scan", "catalog", vec![], 5, "cpu", serde_json::json!({"i": i})).unwrap();
        }
        let tasks = tm.list_tasks().unwrap();
        assert_eq!(tasks.iter().filter(|t| t.is_active()).count(), 210);
        let result = tasks.iter().find(|t| t.is_preview_conversion()).unwrap();
        assert_eq!(result.id, last.id);
        assert_eq!(result.error_message.as_deref(), Some("cache error"));
        let mut legacy = first;
        legacy.payload_json = "{}".into();
        legacy.throughput_label = Some("Decrypting cached previews (3/10)".into());
        legacy.state = "running".into();
        assert_eq!(legacy.display_name(), "Decrypting preview cache");
        legacy.throughput_label = None;
        assert_eq!(legacy.display_name(), "Preview cache encryption");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_tasks_paged_paginates_beyond_200_rows() {
        let (tm, dir) = temp_manager();
        for i in 0..215 {
            tm.enqueue_task(
                "scan",
                "catalog",
                vec![],
                5,
                "cpu",
                serde_json::json!({ "i": i }),
            )
            .unwrap();
        }
        let (page1, total1) = tm.list_tasks_paged(0, 100).unwrap();
        let (page2, total2) = tm.list_tasks_paged(100, 100).unwrap();
        let (page3, total3) = tm.list_tasks_paged(200, 100).unwrap();
        assert_eq!(total1, 215);
        assert_eq!(total2, 215);
        assert_eq!(total3, 215);
        assert_eq!(page1.len(), 100);
        assert_eq!(page2.len(), 100);
        assert_eq!(page3.len(), 15);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ffmpeg_resource_permit_limits_concurrency_and_releases_on_cancel_and_error() {
        let (tm, dir) = temp_manager();
        let mut budgets = tm.get_budgets().unwrap();
        budgets.max_ffmpeg_processes = 1;
        tm.save_budgets(budgets).unwrap();

        let p1 = tm
            .acquire_resource_permit("ffmpeg", None)
            .expect("first permit");
        assert_eq!(tm.active_permit_count("ffmpeg"), 1);

        // Competing waiter cancels while waiting -> returns None and does not leak
        let cancel = Arc::new(AtomicBool::new(false));
        let tm_clone = tm.clone();
        let cancel_clone = cancel.clone();
        let waiter = std::thread::spawn(move || {
            tm_clone
                .acquire_resource_permit("ffmpeg", Some(&cancel_clone))
                .is_some()
        });
        std::thread::sleep(std::time::Duration::from_millis(30));
        cancel.store(true, Ordering::Relaxed);
        assert!(!waiter.join().unwrap());
        assert_eq!(tm.active_permit_count("ffmpeg"), 1);

        // Dropping p1 (e.g. error/finish) releases permit and wakes next waiter
        let tm_clone2 = tm.clone();
        let waiter2 = std::thread::spawn(move || {
            let g = tm_clone2
                .acquire_resource_permit("ffmpeg", None)
                .expect("second permit");
            assert_eq!(tm_clone2.active_permit_count("ffmpeg"), 1);
            drop(g);
        });
        std::thread::sleep(std::time::Duration::from_millis(25));
        drop(p1);
        waiter2.join().unwrap();
        assert_eq!(tm.active_permit_count("ffmpeg"), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn background_policy_persists_blocks_disabled_and_propagates_pause_resume() {
        let (tm, dir) = temp_manager();
        let def = tm.get_background_policy().unwrap();
        assert!(def.previews_enabled && !def.previews_paused);
        assert!(def.analysis_enabled && !def.analysis_paused);

        let t = tm
            .enqueue_task(
                "dedup_scan",
                "visual",
                vec![],
                5,
                "cpu",
                serde_json::json!({}),
            )
            .expect("analysis enabled");
        tm.update_task_progress(&t.id, "running", 0.0, None, None)
            .expect("transition task to running");

        let mut p = def.clone();
        p.analysis_paused = true;
        tm.save_background_policy(p.clone()).unwrap();
        assert_eq!(tm.get_task(&t.id).unwrap().unwrap().state, "paused");

        p.analysis_paused = false;
        tm.save_background_policy(p.clone()).unwrap();
        assert_eq!(tm.get_task(&t.id).unwrap().unwrap().state, "running");

        p.ocr_enabled = false;
        tm.save_background_policy(p.clone()).unwrap();
        assert!(tm
            .enqueue_task("ocr_index", "ocr", vec![], 5, "cpu", serde_json::json!({}))
            .is_err());

        p.analysis_enabled = false;
        tm.save_background_policy(p).unwrap();
        assert_eq!(tm.get_task(&t.id).unwrap().unwrap().state, "canceled");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
