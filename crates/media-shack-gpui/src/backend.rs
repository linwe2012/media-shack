use crate::db::JobRowSummary;
use crate::models::*;
use crate::platform::{acquire_instance_lock, InstanceLock};
use crate::scheduler::Scheduler;
use crate::tasks::TaskManager;
use media_shack_core::AppService;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

pub use crate::tools::OptionalToolsInfo;
pub use media_shack_core::app_service::{
    AppUiSettings, DeltaScanReport, ImportPhase, ImportProgressSnapshot, ImportRealReport,
    UiMetaSnapshot,
};

#[derive(Debug, Clone)]
pub enum BackendEvent {
    SnapshotChanged,
    JobProgress(JobProgressEvent),
    Other(String, serde_json::Value),
}

#[derive(Debug, Clone)]
pub(crate) struct GpuiLiveMpvState {
    pub session_id: u64,
    pub job_id: String,
    pub seek_target_secs: Option<f64>,
    pub frame_seq: u64,
}

pub struct Backend {
    pub service: Arc<AppService>,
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
        let service = Arc::new(AppService::new_for_test(app_data_dir.clone())?);
        let scheduler = service.scheduler.clone();
        let task_manager = service.task_manager.clone();
        let (_tx, rx) = mpsc::channel();
        Ok(Self {
            service,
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
        let service = Arc::new(AppService::open(app_data_dir.clone())?);
        let scheduler = service.scheduler.clone();
        let task_manager = service.task_manager.clone();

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

        service.start_background_services(500);

        Ok(Arc::new(Self {
            service,
            scheduler,
            task_manager,
            app_data_dir,
            events_rx: Mutex::new(rx),
            _instance_lock: Mutex::new(Some(instance_lock)),
            frame_grabber: crate::mpv_player::MpvFrameGrabber::new(),
            gpui_live_state: Arc::new(Mutex::new(None)),
            gpui_live_session_seq: Arc::new(AtomicU64::new(0)),
        }))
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
        self.service.snapshot()
    }

    pub fn ui_meta_snapshot(&self) -> Result<UiMetaSnapshot, String> {
        self.service.ui_meta_snapshot()
    }

    pub fn load_tab_rows(&self, queue_id: &str) -> Result<Vec<JobRowSummary>, String> {
        self.service.load_tab_rows(queue_id)
    }

    pub fn load_tab_queued_jobs(&self, queue_id: &str) -> Result<Vec<JobRecord>, String> {
        self.service.load_tab_queued_jobs(queue_id)
    }

    pub fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        self.service.get_job(job_id)
    }

    pub fn recheck_tools(&self) -> ToolStatus {
        self.service.recheck_tools()
    }

    pub fn load_ui_settings(&self) -> AppUiSettings {
        self.service.load_ui_settings()
    }

    pub fn save_ui_settings(&self, settings: &AppUiSettings) -> Result<(), String> {
        self.service.save_ui_settings(settings)
    }

    pub fn detect_optional_tools(&self) -> OptionalToolsInfo {
        self.service.detect_optional_tools()
    }

    pub fn backup_catalog_snapshot(&self) -> Result<String, String> {
        self.service.backup_catalog_snapshot()
    }

    pub fn create_queue_tab(
        &self,
        name: Option<String>,
        tab_type: Option<TabType>,
    ) -> Result<QueueTab, String> {
        self.service.create_queue_tab(name, tab_type)
    }

    pub fn select_queue_tab(&self, queue_id: &str) -> Result<(), String> {
        self.service.select_queue_tab(queue_id)
    }

    pub fn delete_queue_tab(&self, queue_id: &str) -> Result<(), String> {
        self.service.delete_queue_tab(queue_id)
    }

    pub fn set_queue_tab_type(
        &self,
        queue_id: &str,
        tab_type: TabType,
    ) -> Result<QueueTab, String> {
        self.service.set_queue_tab_type(queue_id, tab_type)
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
        self.service.update_queue_recipe(
            queue_id,
            codec,
            container,
            crf,
            effort,
            ten_bit,
            cleanup_policy,
        )
    }

    pub fn update_queue_tab(&self, tab: &QueueTab) -> Result<QueueTab, String> {
        self.service.update_queue_tab(tab)
    }

    pub fn apply_profile_to_queue(
        &self,
        queue_id: &str,
        profile_id: Option<&str>,
    ) -> Result<QueueTab, String> {
        self.service.apply_profile_to_queue(queue_id, profile_id)
    }

    pub fn apply_named_preset_to_queue(
        &self,
        queue_id: &str,
        preset_id: &str,
    ) -> Result<QueueTab, String> {
        self.service
            .apply_named_preset_to_queue(queue_id, preset_id)
    }

    pub fn apply_recipe_to_waiting_jobs(&self, queue_id: &str) -> Result<usize, String> {
        self.service.apply_recipe_to_waiting_jobs(queue_id)
    }

    pub fn forward_resources_to_tab(
        &self,
        from_queue_id: &str,
        target_queue_id: Option<&str>,
        new_tab_mode: TabType,
        job_ids: &[String],
    ) -> Result<QueueTab, String> {
        self.service
            .forward_resources_to_tab(from_queue_id, target_queue_id, new_tab_mode, job_ids)
    }

    pub fn start_queue(
        &self,
        queue_id: &str,
        consent_confirmed: Option<bool>,
    ) -> Result<crate::queue_ops::StartQueueResponse, String> {
        self.service.start_queue(queue_id, consent_confirmed, None)
    }

    pub fn check_close_status(&self) -> Result<bool, String> {
        self.service.check_close_status()
    }

    pub fn suspended_job_count(&self) -> usize {
        self.service.suspended_job_count()
    }

    pub fn suspend_job_encode(&self, job_id: &str) -> Result<bool, String> {
        self.service.suspend_job_encode(job_id)
    }

    pub fn resume_job_encode(&self, job_id: &str) -> Result<bool, String> {
        self.service.resume_job_encode(job_id)
    }

    pub fn stop_for_quit(&self) -> Result<(), String> {
        self.service.stop_for_quit()
    }

    pub fn pause_after_current(&self, queue_id: &str) -> Result<(), String> {
        self.service.pause_after_current(queue_id)
    }

    pub fn cancel_current_file(&self) -> Result<(), String> {
        self.service.cancel_current_file()
    }

    pub fn cancel_job_file(&self, job_id: &str) -> Result<(), String> {
        self.service.cancel_job_file(job_id)
    }

    pub fn stop_all_queue_jobs(&self, queue_id: &str) -> Result<usize, String> {
        self.service.stop_all_queue_jobs(queue_id)
    }

    pub fn set_parallel_encode_limit(&self, limit: usize) -> Result<usize, String> {
        self.service.set_parallel_encode_limit(limit)
    }

    pub fn set_queue_recovery_settings(
        &self,
        auto_retry_interrupted: bool,
        auto_resume_queue: bool,
    ) -> Result<(bool, bool), String> {
        self.service
            .set_queue_recovery_settings(auto_retry_interrupted, auto_resume_queue)
    }

    pub fn set_job_decision(&self, job_id: &str, decision: &str) -> Result<(), String> {
        self.service.set_job_decision(job_id, decision)
    }

    /// Creates a synthetic mock tab (up to 250,000 videos, default 100,000) in the isolated
    /// database to benchmark native GPUI virtualized scrolling, filtering, and sorting with
    /// zero real user files.
    #[cfg(any(test, feature = "stress-tools"))]
    pub fn create_mock_stress_tab(
        &self,
        count: usize,
        select_tab: bool,
    ) -> Result<QueueTab, String> {
        use chrono::Utc;
        use std::collections::HashMap;
        use uuid::Uuid;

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
        let q = QueueTab {
            id: Uuid::new_v4().to_string(),
            name: tab_name,
            tab_order: next_order,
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
        };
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
            jobs.push(media_shack_core::app_service::build_mock_job(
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

    pub fn import_real_paths_to_tab(
        &self,
        queue_id: &str,
        paths: &[PathBuf],
    ) -> Result<ImportRealReport, String> {
        self.service.import_real_paths_to_tab(queue_id, paths)
    }

    pub fn import_real_paths_to_tab_with_progress(
        &self,
        queue_id: &str,
        paths: &[PathBuf],
        progress: Option<Arc<Mutex<ImportProgressSnapshot>>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<ImportRealReport, String> {
        self.service
            .import_real_paths_to_tab_with_progress(queue_id, paths, progress, cancel)
    }

    pub fn delta_rescan_tab(&self, queue_id: &str) -> Result<DeltaScanReport, String> {
        self.service.delta_rescan_tab(queue_id)
    }

    pub fn remove_tab_source(
        &self,
        queue_id: &str,
        source_path: &str,
        kind: &str,
    ) -> Result<usize, String> {
        self.service.remove_tab_source(queue_id, source_path, kind)
    }

    pub fn delta_rescan_tab_source(
        &self,
        queue_id: &str,
        target_source: Option<&str>,
    ) -> Result<DeltaScanReport, String> {
        self.service.delta_rescan_tab_source(queue_id, target_source)
    }

    pub fn extract_inline_preview_frame(
        &self,
        source_path: &str,
        timestamp_secs: f64,
    ) -> Result<PathBuf, String> {
        self.service
            .extract_inline_preview_frame(source_path, timestamp_secs)
    }

    pub fn cached_poster_path(&self, source_path: &str) -> Option<PathBuf> {
        self.service.cached_poster_path(source_path)
    }

    pub fn warm_poster_for_source_result(
        &self,
        source_path: &str,
        duration_secs: Option<f64>,
    ) -> Result<PathBuf, String> {
        self.service
            .warm_poster_for_source_result(source_path, duration_secs)
    }

    pub fn warm_poster_for_source(
        &self,
        source_path: &str,
        duration_secs: Option<f64>,
    ) -> Option<PathBuf> {
        self.service
            .warm_poster_for_source(source_path, duration_secs)
    }

    pub fn open_in_default_player(&self, source_path: &str) -> Result<(), String> {
        self.service.open_in_default_player(source_path)
    }

    pub fn reload_ffprobe_for_job(&self, job_id: &str) -> Result<(), String> {
        self.service.reload_ffprobe_for_job(job_id)
    }

    pub fn reload_ffprobe_for_tab(&self, queue_id: &str) -> Result<(usize, usize), String> {
        self.service.reload_ffprobe_for_tab(queue_id)
    }

    pub fn get_ocr_engine_status(
        &self,
    ) -> Result<media_shack_core::intelligence::OcrEngineStatus, String> {
        self.service.get_ocr_engine_status()
    }

    pub fn set_ocr_engine_mode(
        &self,
        mode: &str,
    ) -> Result<media_shack_core::intelligence::OcrEngineStatus, String> {
        self.service.set_ocr_engine_mode(mode)
    }

    pub fn download_ppocrv6_models(
        &self,
    ) -> Result<media_shack_core::intelligence::OcrEngineStatus, String> {
        self.service.download_ppocrv6_models()
    }

    pub fn get_cache_overview(&self) -> Result<crate::cache::CacheOverview, String> {
        self.service.get_cache_overview()
    }

    pub fn save_cache_preferences(
        &self,
        prefs: &crate::cache::CachePreferences,
    ) -> Result<crate::cache::CacheOverview, String> {
        self.service.save_cache_preferences(prefs)
    }

    pub fn clear_cache_category(
        &self,
        category_id: &str,
    ) -> Result<crate::cache::CacheClearResult, String> {
        self.service.clear_cache_category(category_id)
    }

    pub fn clear_all_caches(&self) -> Result<crate::cache::CacheClearResult, String> {
        self.service.clear_all_caches()
    }

    pub fn load_checked_jobs(&self, queue_id: &str) -> HashSet<String> {
        self.service.load_checked_jobs(queue_id)
    }

    pub fn save_checked_jobs(&self, queue_id: &str, ids: &HashSet<String>) {
        self.service.save_checked_jobs(queue_id, ids)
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
