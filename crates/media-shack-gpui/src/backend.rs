use crate::models::*;
use crate::platform::{acquire_instance_lock, InstanceLock};
use crate::scheduler::Scheduler;
use crate::tasks::TaskManager;
use media_shack_core::AppService;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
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

impl Deref for Backend {
    type Target = AppService;

    fn deref(&self) -> &Self::Target {
        &self.service
    }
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

    fn event_receiver(scheduler: &Scheduler) -> Receiver<BackendEvent> {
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

        rx
    }

    /// Exercise the production event bridge in an isolated test, without
    /// starting background services or taking the user's instance lock.
    #[cfg(all(test, feature = "queue-benchmark"))]
    pub(crate) fn connect_test_events(&mut self) {
        self.events_rx = Mutex::new(Self::event_receiver(&self.scheduler));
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

        let rx = Self::event_receiver(&scheduler);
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

    pub fn start_queue(
        &self,
        queue_id: &str,
        reviewed_batch: Option<&str>,
    ) -> Result<crate::queue_ops::StartQueueResponse, String> {
        self.service.start_queue(queue_id, reviewed_batch, None)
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
}

pub fn resolve_app_data_dir() -> PathBuf {
    if let Some(path) = media_shack_core::ui_test_window::data_dir() {
        return path.to_path_buf();
    }
    #[cfg(target_os = "macos")]
    let default_base = std::env::var_os("HOME").map(|home| {
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("com.mediashack.gpui")
    });
    #[cfg(target_os = "windows")]
    let default_base =
        std::env::var_os("APPDATA").map(|appdata| PathBuf::from(appdata).join("com.mediashack.gpui"));
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let default_base = std::env::var_os("HOME").map(|home| {
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("com.mediashack.gpui")
    });
    media_shack_core::platform::resolve_app_data_dir(default_base.or_else(|| {
        Some(std::env::temp_dir().join("media-shack-gpui"))
    }))
}

pub const APP_DATA_DIR_NAME: &str = if cfg!(debug_assertions) {
    "com.mediashack.gpui-dev"
} else {
    "com.mediashack.gpui"
};
