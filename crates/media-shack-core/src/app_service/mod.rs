//! Shared application service façade for Media Shack frontends (GPUI & Tauri).
//!
//! Consolidates cross-cutting orchestration—queue/tab management, background probing,
//! stale-error healing, staged imports, delta rescanning, repair/integrity, dedupe/organize/AI,
//! catalog/tasks, tools/settings/cache/updates—so both frontends stay thin, mechanical bindings.

pub mod catalog_tasks;
pub mod duplicate_frames;
pub mod edit_queue;
pub mod edit_workspace;
pub mod import_probe;
pub mod organize_ai;
pub mod queue;
pub mod repair_integrity;
pub mod tools_settings;
pub mod video_ops;

use crate::db::Database;
use crate::models::*;
use crate::scheduler::Scheduler;
use crate::tasks::TaskManager;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

pub use import_probe::{
    enqueue_background_probes, heal_stale_ffprobe_errors, CommitImportItem, DeltaScanReport,
    ImportPhase, ImportProgressSnapshot, ImportRealReport, ProbeStatsProgress,
};
pub use organize_ai::{LiveExtractedTag, LiveFeedEntry, OrganizeOpKind, OrganizeOpProgress};
pub use queue::{
    BatchJobOutcomes, BatchResolveProgress, JobComparisonAvailability, QueueSettingsPatch,
    ReviewOriginalsProgress, UiMetaSnapshot,
};
pub use tools_settings::{AppUiSettings, DevSandboxState};

/// Central application façade owning the shared `Scheduler`, `TaskManager`, and active scan registry.
pub struct AppService {
    pub scheduler: Arc<Scheduler>,
    pub task_manager: Arc<TaskManager>,
    pub playground: Arc<crate::playground::PlaygroundManager>,
    pub app_data_dir: PathBuf,
    pub active_scans: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub(crate) edit_workers: Mutex<HashMap<String, Arc<AtomicBool>>>,
    active_forwards: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub active_video_ops: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub repair_items_lock: Arc<Mutex<()>>,
    pub(crate) permanent_replace_session: std::sync::atomic::AtomicBool,
    pub(crate) staged_copy_review: Mutex<Option<crate::queue_ops::copy_review::CopyReviewSnapshot>>,
}

impl AppService {
    pub fn new(
        app_data_dir: PathBuf,
        scheduler: Arc<Scheduler>,
        task_manager: Arc<TaskManager>,
    ) -> Self {
        let playground = Arc::new(crate::playground::PlaygroundManager::new_with_app_data_dir(
            scheduler.previews.preview_dir.clone(),
            app_data_dir.clone(),
        ));
        Self {
            scheduler,
            task_manager,
            playground,
            app_data_dir,
            active_scans: Arc::new(Mutex::new(HashMap::new())),
            edit_workers: Mutex::new(HashMap::new()),
            active_forwards: Mutex::new(HashMap::new()),
            active_video_ops: Arc::new(Mutex::new(HashMap::new())),
            repair_items_lock: Arc::new(Mutex::new(())),
            permanent_replace_session: std::sync::atomic::AtomicBool::new(false),
            staged_copy_review: Mutex::new(None),
        }
    }

    /// Opens the SQLite database, seeds built-in collections, reconciles interrupted tasks,
    /// constructs `TaskManager` and `Scheduler`, and starts the catalog reconciler.
    ///
    /// Callers may attach a frontend-specific event sink to `service.scheduler.set_event_sink(...)`
    /// before invoking [`AppService::start_background_services`].
    pub fn open(app_data_dir: PathBuf) -> Result<Self, String> {
        crate::ui_test_window::validate_startup_dir(&app_data_dir)?;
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

        let service = Self::new(app_data_dir, scheduler, task_manager);
        service.edit_reconcile_interrupted()?;
        crate::ui_test_window::seed(&service)?;
        Ok(service)
    }

    /// Starts the scheduler loop, heals stale ffprobe errors and resumes pending probes,
    /// and ensures at least one default queue tab exists.
    pub fn start_background_services(&self, probe_initial_delay_ms: u64) {
        self.scheduler.start_background_loop();
        let _ = self.resume_pending_probes(probe_initial_delay_ms);
        if self
            .scheduler
            .db
            .list_queues()
            .map(|q| q.is_empty())
            .unwrap_or(false)
        {
            let _ = self.create_queue_tab(Some("Queue 1".to_string()), Some(TabType::Encode));
        }
    }

    /// Lightweight constructor for isolated unit/integration tests without starting background loops.
    pub fn new_for_test(app_data_dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&app_data_dir)
            .map_err(|e| format!("Failed creating test data dir: {e}"))?;
        let database = Database::open(&app_data_dir)?;
        let task_manager = Arc::new(TaskManager::new(database.clone()));
        let scheduler = Arc::new(Scheduler::new(database));
        Ok(Self::new(app_data_dir, scheduler, task_manager))
    }

    pub fn tool_paths(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        self.scheduler
            .tool_status
            .lock()
            .ok()
            .and_then(|t| {
                t.capabilities.as_ref().map(|c| {
                    (
                        Some(PathBuf::from(&c.ffmpeg_path)),
                        Some(PathBuf::from(&c.ffprobe_path)),
                    )
                })
            })
            .unwrap_or((None, None))
    }

    pub fn playground_get_session(&self) -> Option<crate::playground::PlaygroundSession> {
        self.playground.get_session()
    }

    pub fn playground_list_sessions(&self) -> Vec<crate::playground::PlaygroundSession> {
        self.playground.list_sessions()
    }

    pub fn playground_get_config(&self) -> Result<crate::playground::PlaygroundSavedConfig, String> {
        self.scheduler.db.get_workspace_json("ws_playground_config")
    }

    pub fn playground_save_config(
        &self,
        config: &crate::playground::PlaygroundSavedConfig,
    ) -> Result<(), String> {
        if config.frame_cache_ram_pct.is_none() {
            if let Ok(existing) = self.playground_get_config() {
                if existing.frame_cache_ram_pct.is_some() {
                    let mut merged = config.clone();
                    merged.frame_cache_ram_pct = existing.frame_cache_ram_pct;
                    return self
                        .scheduler
                        .db
                        .set_workspace_json("ws_playground_config", &merged);
                }
            }
        }
        self.scheduler
            .db
            .set_workspace_json("ws_playground_config", config)
    }

    pub fn playground_cancel_run(&self) -> bool {
        self.playground.cancel_run()
    }

    pub fn playground_clear_cache(&self) -> Result<u64, String> {
        self.playground.clear_cache()
    }

    pub fn playground_probe_source(
        &self,
        source_path: &str,
    ) -> Result<crate::playground::PlaygroundSourceInfo, String> {
        let (_, ffprobe_opt) = self.tool_paths();
        crate::playground::PlaygroundManager::probe_source(ffprobe_opt.as_deref(), source_path)
    }

    pub fn playground_start_run<F>(
        &self,
        req: crate::playground::PlaygroundRunRequest,
        on_update: F,
    ) -> Result<crate::playground::PlaygroundSession, String>
    where
        F: Fn(&crate::playground::PlaygroundSession) + Send + Sync + 'static,
    {
        let (ffmpeg_opt, ffprobe_opt) = self.tool_paths();
        let ffmpeg_bin = ffmpeg_opt
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("ffmpeg"));
        self.playground
            .start_run(ffmpeg_bin, ffprobe_opt, req, on_update)
    }
}

pub(crate) fn new_default_tab(
    id: String,
    name: String,
    tab_order: i32,
    tab_type: TabType,
) -> QueueTab {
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
pub fn build_mock_job(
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
            sampled_blake3: None,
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
        original_probe: None,
        original_source_path: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use uuid::Uuid;

    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("ms-appsvc-test-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&p).expect("create tempdir");
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn app_service_create_rename_and_delete_queue_tab() {
        let tmp = TestDir::new();
        let svc = AppService::new_for_test(tmp.path().to_path_buf()).expect("svc");
        let mut queues = svc
            .scheduler
            .db
            .list_queues()
            .expect("seeded queue");
        assert_eq!(queues.len(), 1, "database seeds exactly one Queue 1");
        let q1 = queues.remove(0);
        let q2 = svc
            .create_queue_tab(Some("Second".to_string()), Some(TabType::Organize))
            .expect("q2");
        assert_eq!(q2.tab_type, TabType::Organize);

        svc.rename_queue_tab(&q2.id, "Renamed").expect("rename");
        assert_eq!(
            svc.scheduler.db.get_queue(&q2.id).unwrap().unwrap().name,
            "Renamed"
        );

        svc.delete_queue_tab(&q2.id).expect("delete q2");
        let err = svc.delete_queue_tab(&q1.id).unwrap_err();
        assert!(err.contains("At least one queue tab"));
    }

    #[test]
    fn app_service_heal_stale_ffprobe_errors_skips_when_tools_missing() {
        let tmp = TestDir::new();
        let svc = AppService::new_for_test(tmp.path().to_path_buf()).expect("svc");
        let mut jobs = vec![build_mock_job(
            "q1",
            "b1",
            0,
            "clip.mp4",
            "h264",
            1920,
            1080,
            10.0,
            1_000_000,
            1024,
            JobStatus::NeedsAttention,
            &EncodeRecipe::archive_balanced_default(),
            0,
        )];
        jobs[0].probe = None;
        jobs[0].error_stage = Some("probe".to_string());
        jobs[0].error_message = Some("ffprobe not configured yet.".to_string());
        // Force tool_status to unconfigured so heal_stale_ffprobe_errors is a safe no-op
        if let Ok(mut ts) = svc.scheduler.tool_status.lock() {
            ts.capabilities = None;
        }
        heal_stale_ffprobe_errors(&svc.scheduler, &mut jobs);
        assert_eq!(jobs[0].status, JobStatus::NeedsAttention);
    }

    #[test]
    fn app_service_commit_staged_import_persists_listed_jobs() {
        let tmp = TestDir::new();
        let svc = AppService::new_for_test(tmp.path().to_path_buf()).expect("svc");
        let q = svc
            .create_queue_tab(Some("Import".to_string()), Some(TabType::Encode))
            .expect("tab");
        let media = tmp.path().join("sample.mp4");
        std::fs::write(&media, b"fake video payload").expect("write");

        let added = svc
            .commit_staged_import(
                &q.id,
                &tmp.path().to_string_lossy(),
                EncodeRecipe::archive_balanced_default(),
                vec![CommitImportItem {
                    source_path: media.to_string_lossy().to_string(),
                    source_rel_path: "sample.mp4".to_string(),
                    source_root: Some(tmp.path().to_string_lossy().to_string()),
                    destination_path: tmp.path().join("out.mkv").to_string_lossy().to_string(),
                    input_bytes: 18,
                    probe: None,
                    plan: None,
                    unreadable_error: None,
                }],
            )
            .expect("commit");
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].status, JobStatus::Listed);
        assert!(added[0].source_fingerprint.is_some());
    }

    #[test]
    fn delta_rescan_prunes_deleted_duplicate_without_missing_file_error() {
        let tmp = TestDir::new();
        let svc = AppService::new_for_test(tmp.path().join("data")).expect("svc");
        let media_dir = tmp.path().join("videos");
        std::fs::create_dir_all(&media_dir).expect("mkdir");
        let keep_file = media_dir.join("keep.mp4");
        let gone_file = media_dir.join("gone.mp4");
        std::fs::write(&keep_file, vec![0x11u8; 4096]).expect("write keep");
        std::fs::copy(&keep_file, &gone_file).expect("copy duplicate");

        let q = svc
            .create_queue_tab(Some("Rescan".to_string()), Some(TabType::Encode))
            .expect("tab");
        let imported = svc.commit_staged_import(
            &q.id,
            &media_dir.to_string_lossy(),
            EncodeRecipe::archive_balanced_default(),
            vec![
                CommitImportItem {
                    source_path: keep_file.to_string_lossy().to_string(),
                    source_rel_path: "keep.mp4".to_string(),
                    source_root: Some(media_dir.to_string_lossy().to_string()),
                    destination_path: media_dir.join("keep.enc.mkv").to_string_lossy().to_string(),
                    input_bytes: 4096,
                    probe: None,
                    plan: None,
                    unreadable_error: None,
                },
                CommitImportItem {
                    source_path: gone_file.to_string_lossy().to_string(),
                    source_rel_path: "gone.mp4".to_string(),
                    source_root: Some(media_dir.to_string_lossy().to_string()),
                    destination_path: media_dir.join("gone.enc.mkv").to_string_lossy().to_string(),
                    input_bytes: 4096,
                    probe: None,
                    plan: None,
                    unreadable_error: None,
                },
            ],
        )
        .expect("commit");

        std::fs::remove_file(&gone_file).expect("delete gone");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let canceled = svc.delta_rescan_tab_source_with_control(&q.id, None, &cancel, |event| {
            if event.stage == "Probing changed videos" {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        assert!(canceled.is_err(), "the Stop request should cancel the rescan");
        assert!(svc.scheduler.db.get_job(&imported[1].id).unwrap().is_some(),
            "canceling before commit must not prune the deleted source's row");

        let staging = media_dir.join("review-output.mkv");
        std::fs::write(&staging, b"synthetic staged output").unwrap();
        let mut staged_job = svc.scheduler.db.get_job(&imported[1].id).unwrap().unwrap();
        staged_job.status = JobStatus::BelowSavingsTarget;
        svc.scheduler.db.upsert_job(&staged_job).unwrap();
        let stage_path = staging.to_string_lossy().into_owned();
        svc.scheduler.db.save_publish_intent(
            "rescan-staged", &staged_job.id, "synthetic-attempt", &stage_path,
            "synthetic-volume", "synthetic-file", 23, &staged_job.destination_path,
        ).unwrap();
        svc.scheduler.db.update_publish_intent_state("rescan-staged", "awaiting_confirmation", None).unwrap();
        let preserved = svc.delta_rescan_tab_source(&q.id, None).unwrap();
        assert_eq!(preserved.removed, 0);
        assert!(preserved.preserved_missing_job_ids.contains(&staged_job.id));
        assert_eq!(svc.scheduler.db.get_job(&staged_job.id).unwrap().unwrap().staged_path,
            Some(stage_path));
        assert!(staging.exists());

        // Simulate separately resolving/discarding the staged output before
        // testing retirement of the now-unneeded queue row.
        svc.scheduler.db.update_publish_intent_state("rescan-staged", "canceled", None).unwrap();
        staged_job.status = JobStatus::Listed;
        svc.scheduler.db.upsert_job(&staged_job).unwrap();
        std::fs::remove_file(&staging).unwrap();
        let report = svc
            .delta_rescan_tab(&q.id)
            .expect("rescan should succeed when tracked file was deleted");
        assert_eq!(report.removed, 1);
        let remaining = svc.scheduler.db.list_jobs_for_queue(&q.id).expect("jobs");
        assert_eq!(remaining.len(), 1, "remaining: {:?}; report: {report:?}", remaining.iter().map(|j| (&j.source_path, &j.status)).collect::<Vec<_>>());
        assert!(remaining[0].source_path.ends_with("keep.mp4"));

        let mut delayed_probe = imported[1].clone();
        let old_status = delayed_probe.status.clone();
        delayed_probe.error_message = Some("late synthetic probe".into());
        assert!(!svc.scheduler.db.write_background_probe(&delayed_probe, old_status).unwrap());
        assert!(svc.scheduler.db.get_job(&delayed_probe.id).unwrap().is_none());

        std::fs::remove_dir_all(&media_dir).unwrap();
        let report = svc.delta_rescan_tab_source(&q.id, Some(&media_dir.to_string_lossy())).unwrap();
        assert_eq!(report.removed, 1);
        assert!(report.skipped_paths.is_empty());
        assert!(svc.scheduler.db.list_jobs_for_queue(&q.id).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn delta_rescan_skips_broken_symlink_without_not_found_error() {
        let tmp = TestDir::new();
        let svc = AppService::new_for_test(tmp.path().join("data")).expect("svc");
        let media_dir = tmp.path().join("videos");
        std::fs::create_dir_all(&media_dir).expect("mkdir");
        let valid_file = media_dir.join("valid.mp4");
        std::fs::write(&valid_file, vec![0x44u8; 4096]).expect("write valid");
        let broken_link = media_dir.join("dangling.mp4");
        std::os::unix::fs::symlink(media_dir.join("does_not_exist.mp4"), &broken_link)
            .expect("symlink");

        let q = svc
            .create_queue_tab(Some("SymlinkScan".to_string()), Some(TabType::Encode))
            .expect("tab");
        svc.commit_staged_import(
            &q.id,
            &media_dir.to_string_lossy(),
            EncodeRecipe::archive_balanced_default(),
            vec![CommitImportItem {
                source_path: valid_file.to_string_lossy().to_string(),
                source_rel_path: "valid.mp4".to_string(),
                source_root: Some(media_dir.to_string_lossy().to_string()),
                destination_path: media_dir.join("valid.enc.mkv").to_string_lossy().to_string(),
                input_bytes: 4096,
                probe: None,
                plan: None,
                unreadable_error: None,
            }],
        )
        .expect("commit");

        let new_file = media_dir.join("added.mp4");
        std::fs::write(&new_file, vec![0x55u8; 4096]).expect("write added");

        let report = svc
            .delta_rescan_tab(&q.id)
            .expect("rescan should skip dangling symlink and discover new file");
        assert_eq!(report.added, 1);
        let jobs = svc.scheduler.db.list_jobs_for_queue(&q.id).expect("jobs");
        assert_eq!(jobs.len(), 2);
    }
}
