use crate::db::{Database, JobRowSummary};
use crate::models::*;
use crate::platform::{acquire_instance_lock, InstanceLock};
use crate::scheduler::Scheduler;
use crate::tasks::TaskManager;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum BackendEvent {
    SnapshotChanged,
    JobProgress(JobProgressEvent),
    Other(String, serde_json::Value),
}

#[derive(Debug, Clone)]
pub struct DeltaScanReport {
    pub scanned_dirs: usize,
    pub unchanged_dirs: usize,
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub unchanged_files: usize,
    pub probed_files: usize,
    pub elapsed_ms: f64,
    pub is_mock: bool,
    pub preserved_missing_job_ids: HashSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPhase {
    ScanningFiles,
    ProbingMetadata,
    SavingCatalog,
}

#[derive(Debug, Clone)]
pub struct ImportProgressSnapshot {
    pub queue_id: String,
    pub source_label: String,
    pub phase: ImportPhase,
    pub dirs_scanned: usize,
    pub files_found: usize,
    pub skipped_existing: usize,
    pub probed_done: usize,
    pub probed_total: usize,
    pub current_item: String,
    pub canceled: bool,
}

#[derive(Debug, Clone)]
pub struct ImportRealReport {
    pub added: usize,
    pub skipped_existing: usize,
    pub probed: usize,
    pub scanned_dirs: usize,
    pub elapsed_ms: f64,
    pub source_label: String,
    pub canceled: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppUiSettings {
    pub theme: String,
    pub accent: String,
    pub window_material: String,
    pub glass_style: String,
    pub titlebar_alpha: u8,
    pub bg_alpha: u8,
    pub show_status_bar: bool,
    pub show_inline_preview: bool,
    pub preview_muted: bool,
    pub confirm_replace_larger: bool,
    /// GPUI-specific preview player mode: "internal_mpv" | "external"
    pub preview_player: String,
    /// Configurable table font size in pixels (default 11px)
    pub table_font_size: u8,
    pub auto_update_check: bool,
    pub allow_external_files: bool,
    pub faces_enabled: bool,
    pub llm_enabled: bool,
    pub llm_provider: String,
    pub llm_endpoint: String,
    pub llm_model: String,
    pub ocr_aliases: Vec<(String, String)>,
}

impl Default for AppUiSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            accent: "sage".to_string(),
            window_material: if cfg!(target_os = "macos") {
                "blur".to_string()
            } else {
                "opaque".to_string()
            },
            glass_style: "regular".to_string(),
            titlebar_alpha: 65,
            bg_alpha: if cfg!(target_os = "macos") { 0 } else { 25 },
            show_status_bar: true,
            show_inline_preview: true,
            preview_muted: false,
            confirm_replace_larger: true,
            preview_player: "internal_mpv".to_string(),
            table_font_size: 11,
            auto_update_check: true,
            allow_external_files: !cfg!(debug_assertions),
            faces_enabled: false,
            llm_enabled: false,
            llm_provider: "ollama".to_string(),
            llm_endpoint: "http://localhost:11434".to_string(),
            llm_model: "qwen2.5:7b".to_string(),
            ocr_aliases: Vec::new(),
        }
    }
}

pub use crate::tools::OptionalToolsInfo;

/// Lightweight workspace chrome & metadata snapshot (zero `jobs` loaded!).
/// Runs in <1 ms even with 100k+ videos in SQLite; actual tab rows are fetched
/// separately via `load_tab_rows(queue_id)` and cached per-tab in memory.
#[derive(Debug, Clone)]
pub struct UiMetaSnapshot {
    pub queues: Vec<QueueTab>,
    pub active_queue_id: String,
    pub tab_job_summaries: HashMap<String, TabJobSummary>,
    pub tab_meta: HashMap<String, TabWorkspaceMeta>,
    pub job_decisions: HashMap<String, String>,
    pub protected_sources: Vec<String>,
    pub tab_dedupe_groups: HashMap<String, Vec<TabDedupeGroup>>,
    pub profiles: Vec<Profile>,
    pub named_presets: Vec<NamedPreset>,
    pub volumes: Vec<VolumeSpaceInfo>,
    pub tools: ToolStatus,
    pub active_progress: Option<JobProgressEvent>,
    pub active_progresses: Vec<JobProgressEvent>,
    pub suspended_job_ids: Vec<String>,
    pub active_speed_history: Vec<SpeedSample>,
    pub power_assertion_active: bool,
    pub parallel_encode_limit: usize,
    pub auto_retry_interrupted_jobs: bool,
    pub auto_resume_queue_on_launch: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct GpuiLiveMpvState {
    pub session_id: u64,
    pub job_id: String,
    pub seek_target_secs: Option<f64>,
    pub frame_seq: u64,
}

pub struct Backend {
    pub scheduler: Arc<Scheduler>,
    pub task_manager: Arc<TaskManager>,
    pub app_data_dir: PathBuf,
    events_rx: Mutex<Receiver<BackendEvent>>,
    _instance_lock: Mutex<Option<InstanceLock>>,
    pub(crate) frame_grabber: crate::mpv_player::MpvFrameGrabber,
    pub(crate) gpui_live_state: Arc<Mutex<Option<GpuiLiveMpvState>>>,
    pub(crate) gpui_live_session_seq: Arc<AtomicU64>,
}

impl Backend {
    #[cfg(test)]
    pub fn new_for_test(app_data_dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&app_data_dir)
            .map_err(|e| format!("Failed creating test data dir: {e}"))?;
        let database = Database::open(&app_data_dir)?;
        let task_manager = Arc::new(TaskManager::new(database.clone()));
        let scheduler = Arc::new(Scheduler::new(database));
        let (_tx, rx) = std::sync::mpsc::channel();
        Ok(Self {
            scheduler,
            task_manager,
            app_data_dir,
            events_rx: Mutex::new(rx),
            _instance_lock: Mutex::new(None),
            frame_grabber: crate::mpv_player::MpvFrameGrabber::new(),
            gpui_live_state: Arc::new(Mutex::new(None)),
            gpui_live_session_seq: Arc::new(AtomicU64::new(0)),
        })
    }

    pub fn acquire_startup_lock() -> Result<(PathBuf, InstanceLock), String> {
        let app_data_dir = resolve_app_data_dir();
        std::fs::create_dir_all(&app_data_dir)
            .map_err(|e| format!("Failed creating app data dir: {e}"))?;
        let instance_lock = acquire_instance_lock(&app_data_dir)?;
        Ok((app_data_dir, instance_lock))
    }

    pub fn start() -> Result<Arc<Self>, String> {
        let (app_data_dir, instance_lock) = Self::acquire_startup_lock()?;
        Self::start_with_lock(app_data_dir, instance_lock)
    }

    pub fn start_with_lock(
        app_data_dir: PathBuf,
        instance_lock: InstanceLock,
    ) -> Result<Arc<Self>, String> {
        std::fs::create_dir_all(&app_data_dir)
            .map_err(|e| format!("Failed creating app data dir: {e}"))?;

        let database = Database::open(&app_data_dir)?;
        let _ = crate::organize::seed_builtin_collections(&database);

        let task_manager = Arc::new(TaskManager::new(database.clone()));
        let _ = task_manager.reconcile_interrupted_tasks_on_launch();

        let scheduler = Arc::new(Scheduler::new(database.clone()));

        let sched_for_reconcile = scheduler.clone();
        crate::catalog::start_catalog_reconciler(
            database,
            Arc::new(move || {
                sched_for_reconcile.tool_status.lock().ok().and_then(|t| {
                    t.capabilities
                        .as_ref()
                        .map(|c| PathBuf::from(&c.ffprobe_path))
                })
            }),
        );

        let (tx, rx): (Sender<BackendEvent>, Receiver<BackendEvent>) = mpsc::channel();
        scheduler.set_event_sink(move |name, payload| {
            let ev = match name {
                "snapshot_changed" => BackendEvent::SnapshotChanged,
                "job_progress" => match serde_json::from_value::<JobProgressEvent>(payload.clone())
                {
                    Ok(prog) => BackendEvent::JobProgress(prog),
                    Err(_) => BackendEvent::Other(name.to_string(), payload),
                },
                other => BackendEvent::Other(other.to_string(), payload),
            };
            let _ = tx.send(ev);
        });

        scheduler.start_background_loop();
        crate::queue_ops::resume_pending_probes_in_scheduler(scheduler.clone(), 500);

        let backend = Arc::new(Self {
            scheduler,
            task_manager,
            app_data_dir,
            events_rx: Mutex::new(rx),
            _instance_lock: Mutex::new(Some(instance_lock)),
            frame_grabber: crate::mpv_player::MpvFrameGrabber::new(),
            gpui_live_state: Arc::new(Mutex::new(None)),
            gpui_live_session_seq: Arc::new(AtomicU64::new(0)),
        });

        // Ensure at least one clean empty queue tab exists without seeding mock/100k data
        if backend
            .scheduler
            .db
            .list_queues()
            .map(|q| q.is_empty())
            .unwrap_or(false)
        {
            let _ = backend.create_queue_tab(Some("Queue 1".to_string()), Some(TabType::Encode));
        }

        Ok(backend)
    }

    /// Explicitly drop the OS single-instance lock before self-update exit or teardown.
    pub fn release_instance_lock(&self) {
        if let Ok(mut guard) = self._instance_lock.lock() {
            *guard = None;
        }
    }

    pub fn drain_events(&self) -> Vec<BackendEvent> {
        let mut out = Vec::new();
        if let Ok(rx) = self.events_rx.lock() {
            while let Ok(ev) = rx.try_recv() {
                out.push(ev);
            }
        }
        out
    }

    pub fn snapshot(&self) -> Result<AppSnapshot, String> {
        self.scheduler.build_snapshot()
    }

    /// Lightweight metadata snapshot (<1 ms) without loading any `jobs` rows.
    pub fn ui_meta_snapshot(&self) -> Result<UiMetaSnapshot, String> {
        let db = &self.scheduler.db;
        let queues = db.list_queues()?;
        let mut active_queue_id: String = db.get_setting("active_queue_id")?.unwrap_or_default();
        if !queues.iter().any(|q| q.id == active_queue_id) {
            if let Some(first) = queues.first() {
                active_queue_id = first.id.clone();
                let _ = db.set_setting("active_queue_id", &active_queue_id);
            }
        }
        let tab_job_summaries = db.list_tab_job_summaries()?;
        let tab_meta: HashMap<String, TabWorkspaceMeta> = db.get_workspace_json("ws_tab_meta")?;
        let job_decisions: HashMap<String, String> = db.get_workspace_json("ws_job_decisions")?;
        let protected_sources: Vec<String> = db.get_workspace_json("ws_protected_sources")?;
        let active_is_organize = queues
            .iter()
            .find(|q| q.id == active_queue_id)
            .map(|q| q.tab_type == TabType::Organize)
            .unwrap_or(false);
        let mut tab_dedupe_groups: HashMap<String, Vec<TabDedupeGroup>> = HashMap::new();
        if active_is_organize {
            let mut all_dedupe: HashMap<String, Vec<TabDedupeGroup>> =
                db.get_workspace_json("ws_tab_dedupe_groups")?;
            if let Some(active_groups) = all_dedupe.remove(&active_queue_id) {
                tab_dedupe_groups.insert(active_queue_id.clone(), active_groups);
            }
        }
        let tools = self
            .scheduler
            .tool_status
            .lock()
            .map(|t| t.clone())
            .unwrap_or(ToolStatus {
                discovered: false,
                capabilities: None,
                error: None,
                repair_hint: None,
            });
        let (active_progress, active_progresses) = self.scheduler.active_progress_snapshot();
        let parallel_encode_limit = self.scheduler.get_parallel_encode_limit();
        let (auto_retry_interrupted_jobs, auto_resume_queue_on_launch) =
            self.scheduler.get_queue_recovery_settings();
        let power_assertion_active = self
            .scheduler
            .power_assertion
            .lock()
            .map(|p| p.is_some())
            .unwrap_or(false);

        let profiles = db.list_profiles().unwrap_or_default();
        let named_presets = db.list_named_presets().unwrap_or_default();
        let volumes = self.scheduler.collect_volume_infos(&queues, &[]);

        let active_speed_history = self
            .scheduler
            .active_speed_history
            .lock()
            .map(|h| h.clone())
            .unwrap_or_default();

        Ok(UiMetaSnapshot {
            queues,
            active_queue_id,
            tab_job_summaries,
            tab_meta,
            job_decisions,
            protected_sources,
            tab_dedupe_groups,
            profiles,
            named_presets,
            volumes,
            tools,
            active_progress,
            active_progresses,
            suspended_job_ids: self.scheduler.suspended_job_ids(),
            active_speed_history,
            power_assertion_active,
            parallel_encode_limit,
            auto_retry_interrupted_jobs,
            auto_resume_queue_on_launch,
        })
    }

    /// Loads scalar-only row summaries for a single tab (zero JSON deserialization).
    pub fn load_tab_rows(&self, queue_id: &str) -> Result<Vec<JobRowSummary>, String> {
        self.scheduler.db.list_job_rows_for_queue(queue_id)
    }

    /// Loads full `JobRecord` rows for non-listed queued/active/completed/failed items in a tab.
    pub fn load_tab_queued_jobs(&self, queue_id: &str) -> Result<Vec<JobRecord>, String> {
        self.scheduler.db.list_queued_jobs_for_queue(queue_id)
    }

    /// On-demand full `JobRecord` fetch when inspecting a specific item in detail.
    pub fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        self.scheduler.db.get_job(job_id)
    }

    pub fn recheck_tools(&self) -> ToolStatus {
        let status = self.scheduler.refresh_tools(true);
        self.scheduler.emit_snapshot_changed();
        status
    }

    pub fn load_ui_settings(&self) -> AppUiSettings {
        self.scheduler
            .db
            .get_setting::<AppUiSettings>("ui_settings")
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn save_ui_settings(&self, settings: &AppUiSettings) -> Result<(), String> {
        self.scheduler.db.set_setting("ui_settings", settings)
    }

    pub fn detect_optional_tools(&self) -> OptionalToolsInfo {
        crate::tools::discover_optional_tools(&self.scheduler.db)
    }

    pub fn backup_catalog_snapshot(&self) -> Result<String, String> {
        let backup_dir = self.scheduler.db.app_data_dir.join("backups");
        let ts = Utc::now().format("%Y%m%d-%H%M%S");
        let dest = backup_dir.join(format!("media_shack_backup_{ts}.db"));
        self.scheduler.db.backup_database(&dest)?;
        Ok(dest.to_string_lossy().to_string())
    }

    pub fn create_queue_tab(
        &self,
        name: Option<String>,
        tab_type: Option<TabType>,
    ) -> Result<QueueTab, String> {
        let queues = self.scheduler.db.list_queues()?;
        let next_order = queues.iter().map(|q| q.tab_order).max().unwrap_or(-1) + 1;
        let resolved_type = tab_type.unwrap_or(TabType::Encode);
        let tab_name = name.unwrap_or_else(|| match resolved_type {
            TabType::Explore => format!("Explore {}", queues.len() + 1),
            TabType::Organize => format!("Organize {}", queues.len() + 1),
            TabType::Repair => format!("Repair {}", queues.len() + 1),
            TabType::Encode => format!("Queue {}", queues.len() + 1),
        });
        let q = new_default_tab(
            Uuid::new_v4().to_string(),
            tab_name,
            next_order,
            resolved_type,
        );
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.db.set_setting("active_queue_id", &q.id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(q)
    }

    pub fn select_queue_tab(&self, queue_id: &str) -> Result<(), String> {
        // Persist active_queue_id without broadcasting SnapshotChanged: callers update
        // `meta.active_queue_id` locally and load rows via `ensure_tab_rows_loaded`, so
        // broadcasting would trigger a redundant 100k-row summary scan and forced reload.
        self.scheduler
            .db
            .set_setting("active_queue_id", &queue_id)?;
        Ok(())
    }

    pub fn delete_queue_tab(&self, queue_id: &str) -> Result<(), String> {
        let queues = self.scheduler.db.list_queues()?;
        if queues.len() <= 1 {
            return Err("At least one queue tab must remain open.".to_string());
        }
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        if jobs.iter().any(|j| {
            matches!(
                j.status,
                JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
            )
        }) {
            return Err("Stop or cancel active job before closing this queue tab.".to_string());
        }
        self.scheduler.db.delete_queue(queue_id)?;
        if let Ok(mut meta_map) = self
            .scheduler
            .db
            .get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta")
        {
            meta_map.remove(queue_id);
            let _ = self
                .scheduler
                .db
                .set_workspace_json("ws_tab_meta", &meta_map);
        }
        if let Ok(mut dedupe_map) = self
            .scheduler
            .db
            .get_workspace_json::<HashMap<String, Vec<TabDedupeGroup>>>("ws_tab_dedupe_groups")
        {
            dedupe_map.remove(queue_id);
            let _ = self
                .scheduler
                .db
                .set_workspace_json("ws_tab_dedupe_groups", &dedupe_map);
        }
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn set_queue_tab_type(
        &self,
        queue_id: &str,
        tab_type: TabType,
    ) -> Result<QueueTab, String> {
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue tab not found".to_string())?;
        q.tab_type = tab_type;
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(q)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_queue_recipe(
        &self,
        queue_id: &str,
        codec: VideoCodec,
        container: ContainerFormat,
        crf: u32,
        effort: String,
        ten_bit: bool,
        cleanup_policy: CleanupPolicy,
    ) -> Result<QueueTab, String> {
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue tab not found".to_string())?;
        let (min_crf, max_crf) = codec.crf_range();
        q.recipe.codec = codec;
        q.recipe.container = container;
        q.recipe.crf = crf.clamp(min_crf, max_crf);
        q.recipe.effort = effort;
        q.recipe.ten_bit = ten_bit;
        q.recipe.is_custom = !q.recipe.matches_builtin_defaults();
        q.cleanup_policy = cleanup_policy;
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(q)
    }

    pub fn update_queue_tab(&self, tab: &QueueTab) -> Result<QueueTab, String> {
        let mut q = tab.clone();
        let (min_crf, max_crf) = q.recipe.codec.crf_range();
        q.recipe.crf = q.recipe.crf.clamp(min_crf, max_crf);
        q.recipe.is_custom = !q.recipe.matches_builtin_defaults();
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(q)
    }

    pub fn apply_profile_to_queue(
        &self,
        queue_id: &str,
        profile_id: Option<&str>,
    ) -> Result<QueueTab, String> {
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue tab not found".to_string())?;
        if let Some(pid) = profile_id {
            let profiles = self.scheduler.db.list_profiles()?;
            let p = profiles
                .into_iter()
                .find(|p| p.id == pid)
                .ok_or_else(|| "Workflow profile not found".to_string())?;
            q.profile_id = Some(p.id);
            q.profile_name = Some(p.name);
            q.recipe = p.recipe;
            q.priority = p.priority;
            q.recursive_import = p.recursive_import;
            q.destination_root = p.destination_root;
            q.output_config = p.output_config;
            q.keep_awake = p.keep_awake;
            q.error_policy = p.error_policy;
            q.min_savings_enabled = p.min_savings_enabled;
            q.min_savings_pct = p.min_savings_pct;
            q.min_savings_mb = p.min_savings_mb;
            q.cleanup_policy = p.cleanup_policy;
            q.full_decode_verify = p.full_decode_verify;
        } else {
            q.profile_id = None;
            q.profile_name = None;
        }
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(q)
    }

    pub fn apply_named_preset_to_queue(
        &self,
        queue_id: &str,
        preset_id: &str,
    ) -> Result<QueueTab, String> {
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue tab not found".to_string())?;
        let presets = self.scheduler.db.list_named_presets()?;
        let preset = presets
            .into_iter()
            .find(|p| p.id == preset_id)
            .ok_or_else(|| "Saved preset not found".to_string())?;
        q.recipe = preset.recipe;
        q.recipe.preset_name = Some(preset.name);
        q.recipe.is_custom = !q.recipe.matches_builtin_defaults();
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(q)
    }

    pub fn apply_recipe_to_waiting_jobs(&self, queue_id: &str) -> Result<usize, String> {
        let q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue tab not found".to_string())?;
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let mut reserved = self.scheduler.db.list_all_destination_paths()?;
        let mut updated = 0usize;
        for mut job in jobs {
            if job.status.is_pending_editable() {
                reserved.remove(&job.destination_path.to_ascii_lowercase());
                job.recipe = q.recipe.clone();
                job.cleanup_policy = q.cleanup_policy;
                job.min_savings_enabled = q.min_savings_enabled;
                job.min_savings_pct = q.min_savings_pct;
                job.min_savings_mb = q.min_savings_mb;
                job.output_mode = q.output_config.mode;
                job.replace_behavior = q.output_config.replace_behavior;
                let src = Path::new(&job.source_path);
                let dest_root = q
                    .destination_root
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        src.parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf()
                    });
                if let Ok(new_dest) =
                    media_shack_core::planner::resolve_destination_path_with_config(
                        src,
                        Path::new(&job.source_rel_path),
                        &dest_root,
                        &job.recipe,
                        &q.output_config,
                        &mut reserved,
                    )
                {
                    job.destination_path = new_dest.to_string_lossy().to_string();
                }
                self.scheduler.db.upsert_job(&job)?;
                updated += 1;
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok(updated)
    }

    pub fn forward_resources_to_tab(
        &self,
        from_queue_id: &str,
        target_queue_id: Option<&str>,
        new_tab_mode: TabType,
        job_ids: &[String],
    ) -> Result<QueueTab, String> {
        if job_ids.is_empty() {
            return Err("Select at least one item to forward.".to_string());
        }
        let from_q = self
            .scheduler
            .db
            .get_queue(from_queue_id)?
            .ok_or_else(|| "Source tab not found".to_string())?;

        let dest_tab = if let Some(tid) = target_queue_id {
            self.scheduler
                .db
                .get_queue(tid)?
                .ok_or_else(|| "Destination tab not found".to_string())?
        } else {
            let queues = self.scheduler.db.list_queues()?;
            let next_order = queues.iter().map(|q| q.tab_order).max().unwrap_or(-1) + 1;
            let name = format!("{} -> {:?}", from_q.name, new_tab_mode);
            let q = new_default_tab(Uuid::new_v4().to_string(), name, next_order, new_tab_mode);
            self.scheduler.db.upsert_queue(&q)?;
            q
        };

        let mut meta_map: HashMap<String, TabWorkspaceMeta> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_meta")
            .unwrap_or_default();
        let entry = meta_map.entry(dest_tab.id.clone()).or_default();
        entry.forwarded_from = Some(from_q.name.clone());
        if entry.resource_source.is_none() {
            entry.resource_source = Some(format!("Forwarded from {}", from_q.name));
        }
        let _ = self
            .scheduler
            .db
            .set_workspace_json("ws_tab_meta", &meta_map);

        let existing = self.scheduler.db.list_jobs_for_queue(&dest_tab.id)?;
        let dest_recipe_json = serde_json::to_string(&dest_tab.recipe).unwrap_or_default();
        let mut existing_keys: HashSet<String> = existing
            .iter()
            .map(|j| {
                if dest_tab.tab_type == TabType::Encode {
                    format!(
                        "{}|{}",
                        j.source_path.to_ascii_lowercase(),
                        serde_json::to_string(&j.recipe).unwrap_or_default()
                    )
                } else {
                    j.source_path.to_ascii_lowercase()
                }
            })
            .collect();
        let mut next_pos = self.scheduler.db.next_job_position(&dest_tab.id)?;
        let now = Utc::now().timestamp();
        let batch_id = Uuid::new_v4().to_string();

        let mut to_insert = Vec::new();
        for jid in job_ids {
            let Some(src_job) = self.scheduler.db.get_job(jid)? else {
                continue;
            };
            let dedup_key = if dest_tab.tab_type == TabType::Encode {
                format!(
                    "{}|{}",
                    src_job.source_path.to_ascii_lowercase(),
                    dest_recipe_json
                )
            } else {
                src_job.source_path.to_ascii_lowercase()
            };
            if !existing_keys.insert(dedup_key) {
                continue;
            }
            let mut cloned = src_job.clone();
            cloned.id = Uuid::new_v4().to_string();
            cloned.queue_id = dest_tab.id.clone();
            cloned.batch_id = batch_id.clone();
            cloned.position = next_pos;
            cloned.status = JobStatus::Listed;
            cloned.cleanup_policy = dest_tab.cleanup_policy;
            cloned.recipe = dest_tab.recipe.clone();
            cloned.created_at = now;
            cloned.updated_at = now;
            next_pos += 1;
            to_insert.push(cloned);
        }
        if !to_insert.is_empty() {
            self.scheduler.db.upsert_jobs_batch(&to_insert)?;
        }

        self.scheduler
            .db
            .set_setting("active_queue_id", &dest_tab.id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(dest_tab)
    }

    pub fn start_queue(
        &self,
        queue_id: &str,
        consent_confirmed: Option<bool>,
    ) -> Result<crate::queue_ops::StartQueueResponse, String> {
        crate::queue_ops::start_queue_in_scheduler(
            &self.scheduler,
            queue_id,
            consent_confirmed,
            None,
        )
    }

    pub fn check_close_status(&self) -> Result<bool, String> {
        crate::queue_ops::check_close_status_in_scheduler(&self.scheduler)
    }

    pub fn suspended_job_count(&self) -> usize {
        crate::queue_ops::suspended_job_count_in_scheduler(&self.scheduler)
    }

    pub fn suspend_job_encode(&self, job_id: &str) -> Result<bool, String> {
        crate::queue_ops::suspend_job_in_scheduler(&self.scheduler, job_id)
    }

    pub fn resume_job_encode(&self, job_id: &str) -> Result<bool, String> {
        crate::queue_ops::resume_job_in_scheduler(&self.scheduler, job_id)
    }

    pub fn stop_for_quit(&self) -> Result<(), String> {
        crate::queue_ops::stop_all_queues_for_quit(&self.scheduler)
    }

    pub fn pause_after_current(&self, queue_id: &str) -> Result<(), String> {
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let has_active = self
            .scheduler
            .db
            .list_jobs_for_queue(queue_id)?
            .iter()
            .any(|j| matches!(j.status, JobStatus::Encoding | JobStatus::Verifying));
        if has_active {
            if q.pause_after_current {
                q.pause_after_current = false;
                q.waiting_reason = None;
            } else {
                q.pause_after_current = true;
                q.waiting_reason = Some("Pausing after current file".to_string());
            }
        } else {
            q.is_paused = true;
            q.pause_after_current = false;
            q.waiting_reason = Some("Paused by you".to_string());
        }
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn cancel_current_file(&self) -> Result<(), String> {
        self.scheduler.cancel_active_job(None);
        Ok(())
    }

    pub fn cancel_job_file(&self, job_id: &str) -> Result<(), String> {
        crate::queue_ops::stop_job_in_scheduler(&self.scheduler, job_id)
    }

    pub fn stop_all_queue_jobs(&self, queue_id: &str) -> Result<usize, String> {
        crate::queue_ops::stop_all_queue_jobs_in_scheduler(&self.scheduler, queue_id)
    }

    pub fn set_parallel_encode_limit(&self, limit: usize) -> Result<usize, String> {
        self.scheduler.set_parallel_encode_limit(limit)
    }

    pub fn set_queue_recovery_settings(
        &self,
        auto_retry_interrupted: bool,
        auto_resume_queue: bool,
    ) -> Result<(bool, bool), String> {
        self.scheduler
            .set_queue_recovery_settings(auto_retry_interrupted, auto_resume_queue)
    }

    pub fn set_job_decision(&self, job_id: &str, decision: &str) -> Result<(), String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| "Resource item not found".to_string())?;
        let mut dec_map: HashMap<String, String> = self
            .scheduler
            .db
            .get_workspace_json_strict("ws_job_decisions")?;
        if decision == "unreviewed" {
            dec_map.remove(job_id);
        } else {
            dec_map.insert(job_id.to_string(), decision.to_string());
        }
        self.scheduler
            .db
            .set_workspace_json("ws_job_decisions", &dec_map)?;
        crate::cleanup::sync_protection_entry(
            &self.scheduler.db,
            Path::new(&job.source_path),
            decision == "protected",
            Some(job_id),
        )?;
        let _ = self
            .scheduler
            .db
            .invalidate_reviewed_plans_for_queue(&job.queue_id);
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    /// Creates a synthetic mock tab (up to 250,000 videos, default 100,000) in the isolated
    /// database to benchmark native GPUI virtualized scrolling, filtering, and sorting with
    /// zero real user files.
    pub fn create_mock_stress_tab(
        &self,
        count: usize,
        select_tab: bool,
    ) -> Result<QueueTab, String> {
        let total = count.clamp(100, 250_000);
        let queues = self.scheduler.db.list_queues()?;
        let next_order = queues.iter().map(|q| q.tab_order).max().unwrap_or(-1) + 1;
        let label = if total >= 1_000 && total.is_multiple_of(1_000) {
            format!("{}k", total / 1_000)
        } else {
            total.to_string()
        };
        let tab_name = if total == 100_000 {
            "100k Perf Test".to_string()
        } else {
            format!("Mock Stress ({label})")
        };
        let q = new_default_tab(
            Uuid::new_v4().to_string(),
            tab_name,
            next_order,
            TabType::Encode,
        );
        let now = Utc::now().timestamp();
        let batch_id = Uuid::new_v4().to_string();
        let folders = [
            "2024/Drone_4K",
            "2024/Studio_A",
            "2025/Field_Cam",
            "2025/Archive_Raw",
            "2026/Exports",
            "2026/Screen_Captures",
        ];
        let codecs = ["h264", "hevc", "h264", "av1", "prores", "h264"];
        let tiers: [(u32, u32, u64); 4] = [
            (3840, 2160, 32_000_000),
            (2560, 1440, 18_500_000),
            (1920, 1080, 10_200_000),
            (1280, 720, 4_600_000),
        ];

        let mut rng: u64 = 0x5EED_50A0_CAFE_BABEu64 ^ (now as u64);
        let mut next_u64 = || -> u64 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };

        let mut jobs = Vec::with_capacity(total);
        for pos in 0..total {
            let folder = folders[(next_u64() as usize) % folders.len()];
            let codec = codecs[(next_u64() as usize) % codecs.len()];
            let (w, h, base_br) = tiers[(next_u64() as usize) % tiers.len()];
            let dur = 18.0 + (next_u64() % 1800) as f64;
            let br = base_br + (next_u64() % 6_000_000);
            let bytes = ((br as f64 * dur) / 8.0).max(4_000_000.0) as u64;
            let rel = format!("{folder}/CLIP_{pos:06}.mp4");
            let status = match pos % 17 {
                0 => JobStatus::Completed,
                1 => JobStatus::Ready,
                2 => JobStatus::NeedsAttention,
                _ => JobStatus::Listed,
            };
            jobs.push(build_mock_job(
                &q.id, &batch_id, pos, &rel, codec, w, h, dur, br, bytes, status, &q.recipe, now,
            ));
        }

        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.db.upsert_jobs_batch(&jobs)?;

        let mut meta_map: HashMap<String, TabWorkspaceMeta> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_meta")
            .unwrap_or_default();
        meta_map.insert(
            q.id.clone(),
            TabWorkspaceMeta {
                resource_source: Some(format!("mock://stress-suite ({total} synthetic videos)")),
                ..TabWorkspaceMeta::default()
            },
        );
        let _ = self
            .scheduler
            .db
            .set_workspace_json("ws_tab_meta", &meta_map);
        if select_tab {
            self.scheduler.db.set_setting("active_queue_id", &q.id)?;
        }
        self.scheduler.emit_snapshot_changed();
        Ok(q)
    }

    /// Incremental delta rescan for a tab's attached folder (or isolated mock tab).
    /// - On real folders: compares each directory's `mtime_ns` against `dir_scan_cache` and each
    ///   file's `(size_bytes, mtime_ns)` against existing DB rows so unchanged files incur 0 `ffprobe` calls.
    /// - On `mock://` tabs: validates all cached rows and appends 3 synthetic newly-arrived delta clips
    ///   without touching any real user folders.
    ///
    /// Imports real local video files or recursively scans real local folders (read-only)
    /// into the isolated dev SQLite database, probing metadata in parallel with `ffprobe`
    /// and populating `dir_scan_cache` so subsequent delta rescans work immediately.
    pub fn import_real_paths_to_tab(
        &self,
        queue_id: &str,
        paths: &[PathBuf],
    ) -> Result<ImportRealReport, String> {
        self.import_real_paths_to_tab_with_progress(queue_id, paths, None, None)
    }

    pub fn import_real_paths_to_tab_with_progress(
        &self,
        queue_id: &str,
        paths: &[PathBuf],
        progress: Option<Arc<Mutex<ImportProgressSnapshot>>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<ImportRealReport, String> {
        use rayon::prelude::*;

        let is_canceled = || {
            cancel
                .as_ref()
                .map(|c| c.load(Ordering::Relaxed))
                .unwrap_or(false)
        };

        let started = std::time::Instant::now();
        let queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Tab not found".to_string())?;
        if paths.is_empty() {
            return Err("No files or folders selected.".to_string());
        }

        let existing_rows = self.scheduler.db.list_job_rows_for_queue(queue_id)?;
        let mut existing_paths: HashSet<String> = existing_rows
            .iter()
            .map(|r| r.source_path.to_ascii_lowercase())
            .collect();

        let single_root_dir = if paths.len() == 1 && paths[0].is_dir() {
            Some(paths[0].clone())
        } else {
            None
        };

        let source_label = if let Some(ref dir) = single_root_dir {
            dir.to_string_lossy().to_string()
        } else if paths.len() == 1 {
            paths[0].to_string_lossy().to_string()
        } else {
            format!("{} local files", paths.len())
        };

        if let Some(ref prog) = progress {
            if let Ok(mut p) = prog.lock() {
                p.queue_id = queue_id.to_string();
                p.source_label = source_label.clone();
                p.phase = ImportPhase::ScanningFiles;
                p.dirs_scanned = 0;
                p.files_found = 0;
                p.skipped_existing = 0;
                p.probed_done = 0;
                p.probed_total = 0;
                p.current_item = source_label.clone();
                p.canceled = false;
            }
        }

        let mut dir_mtimes: Vec<(String, i64)> = Vec::new();
        let mut candidates: Vec<(PathBuf, Option<PathBuf>, u64)> = Vec::new();
        let mut skipped_existing = 0usize;
        let mut scanned_dirs = 0usize;

        'walk: for input in paths {
            if is_canceled() {
                break 'walk;
            }
            if input.is_dir() {
                let root = input.clone();
                let mut stack = vec![root.clone()];
                while let Some(dir) = stack.pop() {
                    if is_canceled() {
                        break 'walk;
                    }
                    scanned_dirs += 1;
                    let dir_key = dir.to_string_lossy().to_string();
                    let dir_rel = dir
                        .strip_prefix(&root)
                        .ok()
                        .map(|p| p.to_string_lossy().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            dir.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&dir_key)
                                .to_string()
                        });
                    if let Some(ref prog) = progress {
                        if let Ok(mut p) = prog.lock() {
                            p.dirs_scanned = scanned_dirs;
                            p.files_found = candidates.len();
                            p.skipped_existing = skipped_existing;
                            p.current_item = dir_rel;
                        }
                    }
                    let dir_mtime = std::fs::metadata(&dir)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos() as i64)
                        .unwrap_or(0);
                    dir_mtimes.push((dir_key, dir_mtime));

                    let Ok(entries) = std::fs::read_dir(&dir) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        if is_canceled() {
                            break 'walk;
                        }
                        let p = entry.path();
                        let Ok(meta) = std::fs::symlink_metadata(&p) else {
                            continue;
                        };
                        if meta.file_type().is_symlink() {
                            continue;
                        }
                        if meta.is_dir() {
                            if queue.recursive_import
                                && !crate::scanner::is_app_staging_or_partial(&p)
                            {
                                stack.push(p);
                            }
                        } else if meta.is_file() && crate::planner::is_video_hint_ext(&p) {
                            let key = p.to_string_lossy().to_ascii_lowercase();
                            if existing_paths.insert(key) {
                                candidates.push((p, Some(root.clone()), meta.len()));
                                if candidates.len().is_multiple_of(16) {
                                    if let Some(ref prog) = progress {
                                        if let Ok(mut pr) = prog.lock() {
                                            pr.files_found = candidates.len();
                                            pr.skipped_existing = skipped_existing;
                                        }
                                    }
                                }
                            } else {
                                skipped_existing += 1;
                            }
                        }
                    }
                }
            } else if input.is_file() {
                if let Ok(meta) = std::fs::metadata(input) {
                    let key = input.to_string_lossy().to_ascii_lowercase();
                    if existing_paths.insert(key) {
                        candidates.push((
                            input.clone(),
                            input.parent().map(Path::to_path_buf),
                            meta.len(),
                        ));
                    } else {
                        skipped_existing += 1;
                    }
                }
            }
        }

        if is_canceled() {
            if let Some(ref prog) = progress {
                if let Ok(mut p) = prog.lock() {
                    p.canceled = true;
                }
            }
            return Ok(ImportRealReport {
                added: 0,
                skipped_existing,
                probed: 0,
                scanned_dirs,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                source_label,
                canceled: true,
            });
        }

        candidates.sort_by(|a, b| a.0.cmp(&b.0));
        let total_candidates = candidates.len();

        if let Some(ref prog) = progress {
            if let Ok(mut p) = prog.lock() {
                p.phase = ImportPhase::ProbingMetadata;
                p.dirs_scanned = scanned_dirs;
                p.files_found = total_candidates;
                p.skipped_existing = skipped_existing;
                p.probed_done = 0;
                p.probed_total = total_candidates;
                p.current_item = if total_candidates > 0 {
                    "Starting ffprobe workers…".to_string()
                } else {
                    "No new videos found".to_string()
                };
            }
        }

        let ffprobe_path = self.scheduler.tool_status.lock().ok().and_then(|t| {
            t.capabilities
                .as_ref()
                .map(|c| PathBuf::from(&c.ffprobe_path))
        });

        let base_pos = self.scheduler.db.next_job_position(queue_id)?;
        let now = Utc::now().timestamp();
        let batch_id = Uuid::new_v4().to_string();
        let probed_done_counter = Arc::new(AtomicUsize::new(0));
        let progress_for_probe = progress.clone();
        let cancel_for_probe = cancel.clone();
        let fingerprint_error = Arc::new(Mutex::new(None::<String>));
        let fingerprint_error_for_probe = fingerprint_error.clone();

        let probed_results: Vec<(JobRecord, bool)> = candidates
            .par_iter()
            .enumerate()
            .filter_map(|(idx, (path, root_opt, size_bytes))| {
                if cancel_for_probe
                    .as_ref()
                    .map(|c| c.load(Ordering::Relaxed))
                    .unwrap_or(false)
                {
                    return None;
                }
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("video")
                    .to_string();
                let rel = root_opt
                    .as_deref()
                    .and_then(|r| path.strip_prefix(r).ok())
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| fname.clone());
                let probe = ffprobe_path
                    .as_deref()
                    .and_then(|fp| crate::planner::probe_file(fp, path).ok());
                let did_probe = probe.is_some();
                let plan = probe.as_ref().map(|pr| {
                    crate::planner::build_track_plan(
                        path,
                        pr,
                        &queue.recipe,
                        &CompatOverrides::default(),
                    )
                });
                let done = probed_done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(ref prog) = progress_for_probe {
                    if let Ok(mut p) = prog.lock() {
                        p.probed_done = done;
                        p.current_item = fname;
                    }
                }
                let dest_root = queue
                    .destination_root
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        path.parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf()
                    });
                let mut local_reserved = std::collections::HashSet::new();
                let computed_dest =
                    media_shack_core::planner::resolve_destination_path_with_config(
                        path,
                        Path::new(&rel),
                        &dest_root,
                        &queue.recipe,
                        &queue.output_config,
                        &mut local_reserved,
                    )
                    .unwrap_or_else(|_| {
                        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
                        dest_root.join(format!(
                            "{stem}.{}.{}",
                            queue.recipe.filename_tag(),
                            queue.recipe.container.ext()
                        ))
                    });
                let source_fingerprint = media_shack_core::capture_file_identity_with_hash_cache(
                    &self.scheduler.db,
                    path,
                    cancel_for_probe.as_deref(),
                    None,
                );
                let source_fingerprint = match source_fingerprint {
                    Ok(fingerprint) => fingerprint,
                    Err(error) => {
                        if let Ok(mut prior) = fingerprint_error_for_probe.lock() {
                            prior.get_or_insert(error);
                        }
                        return None;
                    }
                };
                let job = JobRecord {
                    id: Uuid::new_v4().to_string(),
                    queue_id: queue_id.to_string(),
                    batch_id: batch_id.clone(),
                    position: base_pos + idx as i64,
                    source_path: path.to_string_lossy().to_string(),
                    source_rel_path: rel,
                    source_root: root_opt.as_ref().map(|r| r.to_string_lossy().to_string()),
                    source_fingerprint: Some(source_fingerprint),
                    destination_path: computed_dest.to_string_lossy().to_string(),
                    dest_volume_id: None,
                    output_mode: queue.output_config.mode,
                    replace_behavior: queue.output_config.replace_behavior,
                    staged_path: None,
                    staged_bytes: None,
                    recipe: queue.recipe.clone(),
                    compat_overrides: CompatOverrides::default(),
                    status: JobStatus::Listed,
                    status_reason: None,
                    probe,
                    plan,
                    input_bytes: *size_bytes,
                    output_bytes: None,
                    output_fingerprint: None,
                    error_stage: None,
                    error_message: None,
                    diagnostics: None,
                    cleanup_policy: queue.cleanup_policy,
                    cleanup_outcome: CleanupOutcome::None,
                    cleanup_error: None,
                    consent_id: None,
                    full_decode_verified: false,
                    min_savings_enabled: queue.min_savings_enabled,
                    min_savings_pct: queue.min_savings_pct,
                    min_savings_mb: queue.min_savings_mb,
                    tool_versions: None,
                    current_attempt_id: None,
                    encode_elapsed_secs: None,
                    created_at: now,
                    updated_at: now,
                    completed_at: None,
                };
                Some((job, did_probe))
            })
            .collect();
        if is_canceled() {
            if let Some(ref prog) = progress {
                if let Ok(mut p) = prog.lock() {
                    p.canceled = true;
                }
            }
            return Ok(ImportRealReport {
                added: 0,
                skipped_existing,
                probed: 0,
                scanned_dirs,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                source_label,
                canceled: true,
            });
        }
        if let Some(error) = fingerprint_error.lock().ok().and_then(|mut error| error.take()) {
            return Err(error);
        }

        let probed_count = probed_results.iter().filter(|(_, ok)| *ok).count();
        let new_jobs: Vec<JobRecord> = probed_results.into_iter().map(|(j, _)| j).collect();
        let added_count = new_jobs.len();

        if let Some(ref prog) = progress {
            if let Ok(mut p) = prog.lock() {
                p.phase = ImportPhase::SavingCatalog;
                p.probed_done = total_candidates;
                p.current_item = format!("Saving {} video(s) to catalog…", added_count);
            }
        }

        if !new_jobs.is_empty() {
            self.scheduler.db.upsert_jobs_batch(&new_jobs)?;
        }
        if !dir_mtimes.is_empty() {
            let _ = self
                .scheduler
                .db
                .upsert_dir_scan_cache(queue_id, &dir_mtimes);
        }

        let mut meta_map: HashMap<String, TabWorkspaceMeta> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_meta")
            .unwrap_or_default();
        let entry = meta_map.entry(queue_id.to_string()).or_default();
        if single_root_dir.is_some()
            || entry.resource_source.is_none()
            || entry
                .resource_source
                .as_deref()
                .map(|s| s.starts_with("mock://"))
                .unwrap_or(false)
        {
            entry.resource_source = Some(source_label.clone());
        }
        let _ = self
            .scheduler
            .db
            .set_workspace_json("ws_tab_meta", &meta_map);
        self.scheduler.emit_snapshot_changed();

        Ok(ImportRealReport {
            added: added_count,
            skipped_existing,
            probed: probed_count,
            scanned_dirs,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            source_label,
            canceled: false,
        })
    }

    pub fn delta_rescan_tab(&self, queue_id: &str) -> Result<DeltaScanReport, String> {
        self.delta_rescan_tab_source(queue_id, None)
    }

    pub fn remove_tab_source(
        &self,
        queue_id: &str,
        source_path: &str,
        kind: &str,
    ) -> Result<usize, String> {
        let target = source_path.trim();
        let is_folder = kind == "folder";
        if target.is_empty() {
            return Ok(0);
        }
        let db = &self.scheduler.db;
        let existing_jobs = db.list_jobs_for_queue(queue_id)?;
        let target_p = Path::new(target);
        let mut to_remove_ids: Vec<String> = Vec::new();
        let mut remaining_roots: Vec<String> = Vec::new();
        for j in &existing_jobs {
            let matches_target = if is_folder {
                j.source_root.as_deref().map(str::trim) == Some(target)
                    || Path::new(&j.source_path).starts_with(target_p)
            } else {
                j.source_path == target
            };
            let is_busy = matches!(
                j.status,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            );
            if matches_target && !is_busy {
                to_remove_ids.push(j.id.clone());
            } else if let Some(ref sr) = j.source_root {
                let s = sr.trim();
                if !s.is_empty() && !remaining_roots.iter().any(|r| r == s) {
                    remaining_roots.push(s.to_string());
                }
            }
        }
        if to_remove_ids.is_empty() {
            return Ok(0);
        }
        db.delete_jobs_batch(&to_remove_ids)?;
        if is_folder {
            if let Ok(prev_mtimes) = db.get_tab_dir_mtimes(queue_id) {
                let kept: HashMap<String, i64> = prev_mtimes
                    .into_iter()
                    .filter(|(dir_str, _)| !Path::new(dir_str).starts_with(target_p))
                    .collect();
                let _ = db.replace_tab_dir_mtimes(queue_id, &kept);
            }
        }
        if let Ok(mut meta_map) =
            db.get_workspace_json::<HashMap<String, TabWorkspaceMeta>>("ws_tab_meta")
        {
            if let Some(m) = meta_map.get_mut(queue_id) {
                if m.resource_source.as_deref().map(str::trim) == Some(target) {
                    m.resource_source = remaining_roots.into_iter().next();
                    let _ = db.set_workspace_json("ws_tab_meta", &meta_map);
                }
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok(to_remove_ids.len())
    }

    pub fn delta_rescan_tab_source(
        &self,
        queue_id: &str,
        target_source: Option<&str>,
    ) -> Result<DeltaScanReport, String> {
        let started = std::time::Instant::now();
        let queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Tab not found".to_string())?;
        let existing_rows = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let meta_map: HashMap<String, TabWorkspaceMeta> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_meta")
            .unwrap_or_default();
        let source_str = target_source.map(str::to_string).unwrap_or_else(|| {
            meta_map
                .get(queue_id)
                .and_then(|m| m.resource_source.clone())
                .unwrap_or_default()
        });

        // Real folder delta scan path
        let real_root = if !source_str.is_empty() && !source_str.starts_with("mock://") {
            let p = PathBuf::from(&source_str);
            if p.is_dir() {
                Some(p)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(root_dir) = real_root {
            let dir_cache = self.scheduler.db.get_dir_scan_cache(queue_id)?;
            let mut existing_by_path: HashMap<String, (String, u64)> =
                HashMap::with_capacity(existing_rows.len());
            let mut listed_by_path: HashMap<String, String> = HashMap::new();
            for r in &existing_rows {
                if target_source.is_some() && !Path::new(&r.source_path).starts_with(&root_dir) {
                    continue;
                }
                let norm = media_shack_core::catalog::normalize_display_path(Path::new(&r.source_path));
                if r.status == JobStatus::Listed {
                    listed_by_path.entry(norm.clone()).or_insert_with(|| r.id.clone());
                }
                existing_by_path.insert(norm, (r.id.clone(), r.input_bytes));
            }

            let mut updated_dirs: Vec<(String, i64)> = Vec::new();
            let mut new_or_mod_files: Vec<(PathBuf, u64)> = Vec::new();
            let mut scanned_dirs = 0usize;
            let mut unchanged_dirs = 0usize;

            let mut stack = vec![root_dir.clone()];
            while let Some(dir) = stack.pop() {
                scanned_dirs += 1;
                let dir_key = dir.to_string_lossy().to_string();
                let dir_mtime = std::fs::metadata(&dir)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i64)
                    .unwrap_or(0);
                if dir_cache.get(&dir_key).copied() == Some(dir_mtime) && dir_mtime > 0 {
                    unchanged_dirs += 1;
                }
                updated_dirs.push((dir_key, dir_mtime));

                let entries = std::fs::read_dir(&dir)
                    .map_err(|e| format!("Could not scan {}: {e}", dir.display()))?;
                for entry in entries {
                    let entry = entry
                        .map_err(|e| format!("Could not read entries in {}: {e}", dir.display()))?;
                    let path = entry.path();
                    let meta = std::fs::symlink_metadata(&path)
                        .map_err(|e| format!("Could not inspect {}: {e}", path.display()))?;
                    if meta.file_type().is_symlink() {
                        continue;
                    }
                    if meta.is_dir() {
                        if queue.recursive_import
                            && !crate::scanner::is_app_staging_or_partial(&path)
                        {
                            stack.push(path);
                        }
                    } else if meta.is_file() && crate::planner::is_video_hint_ext(&path) {
                        let size_bytes = meta.len();
                        new_or_mod_files.push((path, size_bytes));
                    }
                }
            }

            let discovered_paths: Vec<PathBuf> =
                new_or_mod_files.iter().map(|(path, _)| path.clone()).collect();
            let identity = media_shack_core::reconcile_queue_rescan_identities(
                &self.scheduler.db,
                queue_id,
                std::slice::from_ref(&root_dir),
                &discovered_paths,
                None,
                None,
            )?;
            let modified_count = identity.content_changed_paths.len();
            let unchanged_files = identity.suppress_new_import_paths.len();
            new_or_mod_files.retain(|(path, _)| {
                !identity
                    .suppress_new_import_paths
                    .contains(&media_shack_core::catalog::normalize_display_path(path))
            });

            // Probe & insert newly added / modified files in parallel
            let ffprobe_path = self.scheduler.tool_status.lock().ok().and_then(|t| {
                t.capabilities
                    .as_ref()
                    .map(|c| PathBuf::from(&c.ffprobe_path))
            });
            let probed_counter = std::sync::atomic::AtomicUsize::new(0);
            let probed_entries: Vec<(&PathBuf, u64, Option<ProbeResult>, Option<TrackPlan>)> = {
                use rayon::prelude::*;
                new_or_mod_files
                    .par_iter()
                    .map(|(path, size_bytes)| {
                        let probe = ffprobe_path.as_deref().and_then(|fp| {
                            probed_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            crate::planner::probe_file(fp, path).ok()
                        });
                        let plan = probe.as_ref().map(|pr| {
                            crate::planner::build_track_plan(
                                path,
                                pr,
                                &queue.recipe,
                                &CompatOverrides::default(),
                            )
                        });
                        (path, *size_bytes, probe, plan)
                    })
                    .collect()
            };
            let probed_files = probed_counter.load(std::sync::atomic::Ordering::Relaxed);
            let start_pos = self.scheduler.db.next_job_position(queue_id)?;
            let now = Utc::now().timestamp();
            let batch_id = Uuid::new_v4().to_string();
            let mut new_jobs = Vec::with_capacity(probed_entries.len());
            let mut local_reserved: std::collections::HashSet<String> = existing_rows
                .iter()
                .map(|r| r.destination_path.to_ascii_lowercase())
                .collect();

            for (next_pos, (path, size_bytes, probe, plan)) in (start_pos..).zip(probed_entries) {
                let rel = path
                    .strip_prefix(&root_dir)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .to_string();
                let path_key = media_shack_core::catalog::normalize_display_path(path);
                let source_fingerprint = identity
                    .fingerprints_by_path
                    .get(&path_key)
                    .cloned()
                    .ok_or_else(|| format!("Could not fingerprint {} during rescan", path.display()))?;
                let job_id = if identity.content_changed_paths.contains(&path_key) {
                    // Update an existing Listed row in place instead of creating a duplicate Listed row.
                    listed_by_path
                        .get(&path_key)
                        .cloned()
                        .unwrap_or_else(|| Uuid::new_v4().to_string())
                } else {
                    existing_by_path
                        .get(&path_key)
                        .map(|(id, _)| id.clone())
                        .unwrap_or_else(|| Uuid::new_v4().to_string())
                };
                let dest_root = queue
                    .destination_root
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        path.parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf()
                    });
                let computed_dest =
                    media_shack_core::planner::resolve_destination_path_with_config(
                        path,
                        Path::new(&rel),
                        &dest_root,
                        &queue.recipe,
                        &queue.output_config,
                        &mut local_reserved,
                    )
                    .unwrap_or_else(|_| {
                        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
                        dest_root.join(format!(
                            "{stem}.{}.{}",
                            queue.recipe.filename_tag(),
                            queue.recipe.container.ext()
                        ))
                    });
                new_jobs.push(JobRecord {
                    id: job_id,
                    queue_id: queue_id.to_string(),
                    batch_id: batch_id.clone(),
                    position: next_pos,
                    source_path: path_key.clone(),
                    source_rel_path: rel,
                    source_root: Some(media_shack_core::catalog::normalize_display_path(&root_dir)),
                    source_fingerprint: Some(source_fingerprint),
                    destination_path: computed_dest.to_string_lossy().to_string(),
                    dest_volume_id: None,
                    output_mode: queue.output_config.mode,
                    replace_behavior: queue.output_config.replace_behavior,
                    staged_path: None,
                    staged_bytes: None,
                    recipe: queue.recipe.clone(),
                    compat_overrides: CompatOverrides::default(),
                    status: JobStatus::Listed,
                    status_reason: None,
                    probe,
                    plan,
                    input_bytes: size_bytes,
                    output_bytes: None,
                    output_fingerprint: None,
                    error_stage: None,
                    error_message: None,
                    diagnostics: None,
                    cleanup_policy: queue.cleanup_policy,
                    cleanup_outcome: CleanupOutcome::None,
                    cleanup_error: None,
                    consent_id: None,
                    full_decode_verified: false,
                    min_savings_enabled: queue.min_savings_enabled,
                    min_savings_pct: queue.min_savings_pct,
                    min_savings_mb: queue.min_savings_mb,
                    tool_versions: None,
                    current_attempt_id: None,
                    encode_elapsed_secs: None,
                    created_at: now,
                    updated_at: now,
                    completed_at: None,
                });
            }
            if !new_jobs.is_empty() {
                self.scheduler.db.upsert_jobs_batch(&new_jobs)?;
            }
            let mut reprobed_stale = 0usize;
            if !identity.stale_probe_job_ids.is_empty() {
                if let Some(fp) = ffprobe_path.as_deref() {
                    let stale_jobs: Vec<JobRecord> = identity
                        .stale_probe_job_ids
                        .iter()
                        .filter_map(|jid| self.scheduler.db.get_job(jid).ok().flatten())
                        .filter(|j| !j.source_path.starts_with("mock://") && Path::new(&j.source_path).is_file())
                        .collect();
                    use rayon::prelude::*;
                    let refreshed: Vec<JobRecord> = stale_jobs
                        .into_par_iter()
                        .filter_map(|mut j| {
                            let p = Path::new(&j.source_path);
                            let pr = crate::planner::probe_file(fp, p).ok()?;
                            let pl = crate::planner::build_track_plan(p, &pr, &j.recipe, &j.compat_overrides);
                            if j.status != JobStatus::Completed {
                                if let Ok(meta) = std::fs::metadata(p) {
                                    j.input_bytes = meta.len();
                                }
                            }
                            j.probe = Some(pr);
                            j.plan = Some(pl);
                            j.updated_at = now;
                            Some(j)
                        })
                        .collect();
                    reprobed_stale = refreshed.len();
                    if !refreshed.is_empty() {
                        self.scheduler.db.upsert_jobs_batch(&refreshed)?;
                    }
                }
            }
            let _ = self
                .scheduler
                .db
                .upsert_dir_scan_cache(queue_id, &updated_dirs);
            self.scheduler.emit_snapshot_changed();

            let added_count = new_or_mod_files.len().saturating_sub(modified_count);
            return Ok(DeltaScanReport {
                scanned_dirs,
                unchanged_dirs,
                added: added_count,
                modified: modified_count + reprobed_stale,
                removed: 0,
                unchanged_files,
                probed_files: probed_files + reprobed_stale,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                is_mock: false,
                preserved_missing_job_ids: identity.preserved_missing_job_ids,
            });
        }

        if !source_str.starts_with("mock://") {
            return Err("No folder is attached to this tab to rescan.".to_string());
        }

        // Isolated mock:// tab delta rescan (verifies all existing rows and ingests 3 new synthetic delta clips)
        let unchanged_files = existing_rows.len();
        let next_pos = self.scheduler.db.next_job_position(queue_id)?;
        let now = Utc::now().timestamp();
        let batch_id = Uuid::new_v4().to_string();
        let delta_specs = [
            (
                "h264",
                3840u32,
                2160u32,
                248.0,
                44_200_000u64,
                1_370_200_000u64,
            ),
            ("prores", 2560, 1440, 95.0, 92_000_000, 1_092_500_000),
            ("hevc", 1920, 1080, 412.0, 8_400_000, 432_600_000),
        ];
        let mut new_jobs = Vec::with_capacity(delta_specs.len());
        for (offset, (codec, w, h, dur, br, bytes)) in delta_specs.into_iter().enumerate() {
            let pos = next_pos + offset as i64;
            let rel = format!("2026/New_Delta/DELTA_{:06}.mp4", pos);
            new_jobs.push(build_mock_job(
                queue_id,
                &batch_id,
                pos.max(0) as usize,
                &rel,
                codec,
                w,
                h,
                dur,
                br,
                bytes,
                JobStatus::Ready,
                &queue.recipe,
                now,
            ));
        }
        self.scheduler.db.upsert_jobs_batch(&new_jobs)?;
        self.scheduler.emit_snapshot_changed();

        Ok(DeltaScanReport {
            scanned_dirs: 24,
            unchanged_dirs: 23,
            added: new_jobs.len(),
            modified: 0,
            removed: 0,
            unchanged_files,
            probed_files: new_jobs.len(),
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            is_mock: true,
            preserved_missing_job_ids: HashSet::new(),
        })
    }

    pub fn extract_inline_preview_frame(
        &self,
        source_path: &str,
        timestamp_secs: f64,
    ) -> Result<PathBuf, String> {
        if source_path.starts_with("mock://") {
            return Err(
                "Synthetic mock video (virtual filesystem — no disk media to play).".to_string(),
            );
        }
        let src = Path::new(source_path);
        if !src.is_file() {
            return Err("Source file not found on disk.".to_string());
        }
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif") {
            return Ok(src.to_path_buf());
        }
        let ffmpeg_bin = self
            .scheduler
            .tool_status
            .lock()
            .ok()
            .and_then(|t| {
                t.capabilities
                    .as_ref()
                    .map(|c| PathBuf::from(&c.ffmpeg_path))
            })
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("ffmpeg"));

        let cache_posters = crate::cache::get_cache_preferences(&self.scheduler.db).posters;
        let cache_dir = crate::cache::posters_dir(&self.scheduler.db);
        let _ = std::fs::create_dir_all(&cache_dir);
        let source_meta =
            std::fs::metadata(src).map_err(|e| format!("Cannot inspect preview source: {e}"))?;
        let source_mtime = source_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let ds = (timestamp_secs.max(0.0) * 10.0).round() as u64;
        let ds_str = ds.to_string();
        let bytes_str = source_meta.len().to_string();
        let mtime_str = source_mtime.to_string();
        let cache_key = crate::cache::cache_key_hex(&[
            "gpui_frame_v2",
            source_path,
            &bytes_str,
            &mtime_str,
            &ds_str,
        ]);
        let out_path = if cache_posters {
            cache_dir.join(format!("gpui_{cache_key}.jpg"))
        } else {
            cache_dir.join("_live_frame.jpg")
        };
        if cache_posters
            && out_path.is_file()
            && std::fs::metadata(&out_path)
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        {
            let bytes = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
            crate::cache::register_cache_entry(
                &self.scheduler.db,
                &cache_key,
                "posters",
                &out_path,
                Some("source"),
                Some(source_path),
                bytes,
            );
            return Ok(out_path);
        }
        let mut cmd = std::process::Command::new(&ffmpeg_bin);
        cmd.args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{:.2}", timestamp_secs.max(0.0)),
            "-i",
            source_path,
            "-frames:v",
            "1",
            "-vf",
            "scale=640:-2",
            "-q:v",
            "5",
        ])
        .arg(&out_path);
        crate::analysis::apply_no_window(&mut cmd);
        let out = cmd
            .output()
            .map_err(|e| format!("Failed to run ffmpeg: {e}"))?;
        if !out.status.success() || !out_path.is_file() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                "Unable to decode video frame.".to_string()
            } else {
                stderr
            });
        }
        if cache_posters {
            let bytes = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
            crate::cache::register_cache_entry(
                &self.scheduler.db,
                &cache_key,
                "posters",
                &out_path,
                Some("source"),
                Some(source_path),
                bytes,
            );
        }
        Ok(out_path)
    }

    /// Look up an already-cached poster thumbnail on disk using the shared `media-shack-core`
    /// poster cache key (`poster_480w_v2`) without spawning ffmpeg. Works offline when drives are dismounted.
    pub fn cached_poster_path(&self, source_path: &str) -> Option<PathBuf> {
        if source_path.is_empty() || source_path.starts_with("mock://") {
            return None;
        }
        let src = Path::new(source_path);
        if media_shack_core::preview::is_image_source_path(src) && src.is_file() {
            return Some(src.to_path_buf());
        }
        media_shack_core::preview::try_get_cached_poster_offline(
            &self.scheduler.db,
            &self.scheduler.previews.preview_dir,
            None,
            src,
            None,
            None,
        )
        .map(|info| info.abs_path)
    }

    /// Return cached poster or extract a smart multi-point non-black poster frame into the
    /// shared poster cache (`previews/posters/poster_<hash>.jpg`), returning the concrete error on failure.
    pub fn warm_poster_for_source_result(
        &self,
        source_path: &str,
        duration_secs: Option<f64>,
    ) -> Result<PathBuf, String> {
        if source_path.is_empty() || source_path.starts_with("mock://") {
            return Err("Mock media has no poster image.".to_string());
        }
        let src = Path::new(source_path);
        if media_shack_core::preview::is_image_source_path(src) && src.is_file() {
            return Ok(src.to_path_buf());
        }
        if let Some(p) = self.cached_poster_path(source_path) {
            return Ok(p);
        }
        let ffmpeg_bin = self
            .scheduler
            .tool_status
            .lock()
            .ok()
            .and_then(|t| {
                t.capabilities
                    .as_ref()
                    .map(|c| PathBuf::from(&c.ffmpeg_path))
            })
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("ffmpeg"));
        let cache_posters = crate::cache::get_cache_preferences(&self.scheduler.db).posters;
        let info = media_shack_core::preview::ensure_smart_poster_cached(
            &ffmpeg_bin,
            &self.scheduler.previews.preview_dir,
            src,
            duration_secs,
            cache_posters,
            &|| false,
        )?;
        if cache_posters {
            crate::cache::register_cache_entry(
                &self.scheduler.db,
                &info.cache_key,
                "posters",
                &info.abs_path,
                Some("source"),
                Some(source_path),
                info.size_bytes,
            );
        }
        Ok(info.abs_path)
    }

    /// Return cached poster or extract a smart multi-point non-black poster frame into the
    /// shared poster cache (`previews/posters/poster_<hash>.jpg`), identical to Tauri UI.
    pub fn warm_poster_for_source(
        &self,
        source_path: &str,
        duration_secs: Option<f64>,
    ) -> Option<PathBuf> {
        self.warm_poster_for_source_result(source_path, duration_secs)
            .ok()
    }

    pub fn open_in_default_player(&self, source_path: &str) -> Result<(), String> {
        if source_path.starts_with("mock://") {
            return Err("Mock video has no file on disk.".to_string());
        }
        media_shack_core::platform::open_in_default_player(Path::new(source_path))
    }

    pub fn reload_ffprobe_for_job(&self, job_id: &str) -> Result<(), String> {
        let _ = self.scheduler.refresh_tools(true);
        let Some(mut job) = self.scheduler.db.get_job(job_id)? else {
            return Err("Job not found.".to_string());
        };
        if job.source_path.starts_with("mock://") {
            return Err("Cannot probe synthetic mock video.".to_string());
        }
        let ffprobe_bin = self
            .scheduler
            .tool_status
            .lock()
            .ok()
            .and_then(|t| {
                t.capabilities
                    .as_ref()
                    .map(|c| PathBuf::from(&c.ffprobe_path))
            })
            .ok_or_else(|| "ffprobe is not configured.".to_string())?;
        let probe =
            media_shack_core::planner::probe_file(&ffprobe_bin, Path::new(&job.source_path))?;
        job.probe = Some(probe);
        job.error_stage = None;
        job.error_message = None;
        job.updated_at = chrono::Utc::now().timestamp();
        self.scheduler.db.upsert_job(&job)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn reload_ffprobe_for_tab(&self, queue_id: &str) -> Result<(usize, usize), String> {
        use rayon::prelude::*;

        let _ = self.scheduler.refresh_tools(true);
        let ffprobe_bin = self
            .scheduler
            .tool_status
            .lock()
            .ok()
            .and_then(|t| {
                t.capabilities
                    .as_ref()
                    .map(|c| PathBuf::from(&c.ffprobe_path))
            })
            .ok_or_else(|| "ffprobe is not configured.".to_string())?;
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let real_jobs: Vec<JobRecord> = jobs
            .into_iter()
            .filter(|j| !j.source_path.starts_with("mock://"))
            .collect();
        if real_jobs.is_empty() {
            return Err(
                "No real local videos in this tab to probe (synthetic mock clips are skipped)."
                    .to_string(),
            );
        }
        let now = Utc::now().timestamp();
        let results: Vec<Result<JobRecord, ()>> = real_jobs
            .into_par_iter()
            .map(|mut job| {
                match media_shack_core::planner::probe_file(
                    &ffprobe_bin,
                    Path::new(&job.source_path),
                ) {
                    Ok(probe) => {
                        job.plan = Some(media_shack_core::planner::build_track_plan(
                            Path::new(&job.source_path),
                            &probe,
                            &job.recipe,
                            &job.compat_overrides,
                        ));
                        job.probe = Some(probe);
                        job.error_stage = None;
                        job.error_message = None;
                        job.updated_at = now;
                        Ok(job)
                    }
                    Err(_) => Err(()),
                }
            })
            .collect();
        let mut updated = Vec::new();
        let mut failed = 0usize;
        for r in results {
            match r {
                Ok(j) => updated.push(j),
                Err(()) => failed += 1,
            }
        }
        let ok_count = updated.len();
        if !updated.is_empty() {
            self.scheduler.db.upsert_jobs_batch(&updated)?;
            self.scheduler.emit_snapshot_changed();
        }
        Ok((ok_count, failed))
    }

    pub fn get_ocr_engine_status(
        &self,
    ) -> Result<media_shack_core::intelligence::OcrEngineStatus, String> {
        media_shack_core::intelligence::get_ocr_engine_status(&self.scheduler.db)
    }

    pub fn set_ocr_engine_mode(
        &self,
        mode: &str,
    ) -> Result<media_shack_core::intelligence::OcrEngineStatus, String> {
        media_shack_core::intelligence::set_ocr_engine_mode(&self.scheduler.db, mode)
    }

    pub fn download_ppocrv6_models(
        &self,
    ) -> Result<media_shack_core::intelligence::OcrEngineStatus, String> {
        media_shack_core::intelligence::download_ppocrv6_models(&self.scheduler.db)
    }

    pub fn get_cache_overview(&self) -> Result<crate::cache::CacheOverview, String> {
        crate::cache::get_cache_overview(&self.scheduler.db)
    }

    pub fn save_cache_preferences(
        &self,
        prefs: &crate::cache::CachePreferences,
    ) -> Result<crate::cache::CacheOverview, String> {
        crate::cache::save_cache_preferences(&self.scheduler.db, prefs)?;
        crate::cache::get_cache_overview(&self.scheduler.db)
    }

    pub fn clear_cache_category(
        &self,
        category_id: &str,
    ) -> Result<crate::cache::CacheClearResult, String> {
        let res = crate::cache::clear_cache_category(&self.scheduler.db, category_id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(res)
    }

    pub fn clear_all_caches(&self) -> Result<crate::cache::CacheClearResult, String> {
        let res = crate::cache::clear_all_caches(&self.scheduler.db)?;
        self.scheduler.emit_snapshot_changed();
        Ok(res)
    }

    pub fn load_checked_jobs(&self, queue_id: &str) -> HashSet<String> {
        let map: HashMap<String, Vec<String>> = self
            .scheduler
            .db
            .get_workspace_json("ws_checked_jobs")
            .unwrap_or_default();
        map.get(queue_id)
            .map(|v| v.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn save_checked_jobs(&self, queue_id: &str, ids: &HashSet<String>) {
        if queue_id.is_empty() {
            return;
        }
        let mut map: HashMap<String, Vec<String>> = self
            .scheduler
            .db
            .get_workspace_json("ws_checked_jobs")
            .unwrap_or_default();
        if ids.is_empty() {
            map.remove(queue_id);
        } else {
            map.insert(queue_id.to_string(), ids.iter().cloned().collect());
        }
        let _ = self
            .scheduler
            .db
            .set_workspace_json("ws_checked_jobs", &map);
    }
}

fn new_default_tab(id: String, name: String, tab_order: i32, tab_type: TabType) -> QueueTab {
    QueueTab {
        id,
        name,
        tab_order,
        tab_type,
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

#[allow(clippy::too_many_arguments)]
fn build_mock_job(
    queue_id: &str,
    batch_id: &str,
    pos: usize,
    rel_path: &str,
    codec: &str,
    w: u32,
    h: u32,
    dur_secs: f64,
    bit_rate: u64,
    input_bytes: u64,
    status: JobStatus,
    recipe: &EncodeRecipe,
    now: i64,
) -> JobRecord {
    let source_path = format!("mock://demo-library/{rel_path}");
    let probe = ProbeResult {
        format: FormatInfo {
            format_name: "mov,mp4,m4a,3gp,3g2,mj2".to_string(),
            format_long_name: Some("Synthetic Test Media".to_string()),
            duration_secs: Some(dur_secs),
            size_bytes: Some(input_bytes),
            bit_rate: Some(bit_rate),
            tags: HashMap::new(),
        },
        streams: vec![StreamInfo {
            index: 0,
            codec_type: "video".to_string(),
            codec_name: codec.to_string(),
            codec_long_name: None,
            profile: None,
            width: Some(w),
            height: Some(h),
            sample_aspect_ratio: None,
            display_aspect_ratio: None,
            pix_fmt: Some("yuv420p".to_string()),
            bit_depth: Some(if codec == "hevc" || codec == "av1" {
                10
            } else {
                8
            }),
            color_range: None,
            color_space: None,
            color_transfer: None,
            color_primaries: None,
            field_order: None,
            r_frame_rate: Some("30/1".to_string()),
            avg_frame_rate: Some("30/1".to_string()),
            is_vfr: false,
            time_base: None,
            duration_secs: Some(dur_secs),
            bit_rate: Some(bit_rate),
            channels: None,
            channel_layout: None,
            sample_rate: None,
            nb_frames: None,
            language: None,
            title: None,
            rotation: None,
            side_data_types: Vec::new(),
            disposition: DispositionInfo::default(),
            tags: HashMap::new(),
        }],
        chapters: Vec::new(),
    };
    let output_bytes = if status == JobStatus::Completed {
        Some((input_bytes as f64 * 0.42) as u64)
    } else {
        None
    };

    JobRecord {
        id: format!("mock-{}-{pos:06}", &queue_id[..queue_id.len().min(8)]),
        queue_id: queue_id.to_string(),
        batch_id: batch_id.to_string(),
        position: pos as i64,
        source_path: source_path.clone(),
        source_rel_path: rel_path.to_string(),
        source_root: Some("mock://demo-library".to_string()),
        source_fingerprint: Some(SourceFingerprint {
            volume_id: "mock-vol-0".to_string(),
            file_id: format!("mock-ino-{pos:07}"),
            size_bytes: input_bytes,
            mtime_ns: now * 1_000_000_000,
            head_hash: format!("mock-hh-{pos:06}"),
            link_count: 1,
            full_blake3: Some(format!("mock-b3-{pos:06}")),
        }),
        destination_path: format!("{source_path}.hevc.mkv"),
        dest_volume_id: None,
        output_mode: OutputMode::TemplateFolder,
        replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
        staged_path: None,
        staged_bytes: None,
        recipe: recipe.clone(),
        compat_overrides: CompatOverrides::default(),
        status,
        status_reason: None,
        probe: Some(probe),
        plan: None,
        input_bytes,
        output_bytes,
        output_fingerprint: None,
        error_stage: None,
        error_message: if status == JobStatus::NeedsAttention {
            Some(
                "Audio stream requires AAC fallback for MP4 container (or switch to MKV)"
                    .to_string(),
            )
        } else {
            None
        },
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
        completed_at: if status == JobStatus::Completed {
            Some(now)
        } else {
            None
        },
    }
}

pub fn resolve_app_data_dir() -> PathBuf {
    if let Some(custom) = std::env::var_os("MEDIA_SHACK_DATA_DIR") {
        let p = PathBuf::from(custom);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if exe_dir.join("portable.flag").is_file()
                || exe_dir.join("portable.txt").is_file()
                || exe_dir.join("data").is_dir()
            {
                return exe_dir.join("data");
            }
        }
    }
    // Debug builds use an isolated dev database; release builds use the production GPUI data folder.
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(APP_DATA_DIR_NAME);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join(APP_DATA_DIR_NAME);
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join(APP_DATA_DIR_NAME);
    }
    std::env::temp_dir().join(if cfg!(debug_assertions) {
        "media-shack-gpui-dev"
    } else {
        "media-shack-gpui"
    })
}

pub const APP_DATA_DIR_NAME: &str = if cfg!(debug_assertions) {
    "com.mediashack.gpui-dev"
} else {
    "com.mediashack.gpui"
};
