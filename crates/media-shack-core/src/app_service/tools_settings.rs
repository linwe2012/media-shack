use super::AppService;
use crate::analysis::{clear_analysis_cache, evict_cache_to_budget, get_cache_stats, CacheStats};
use crate::cache::{
    clear_all_caches, clear_cache_category, get_cache_overview, save_cache_preferences,
    CacheClearResult, CacheOverview, CachePreferences,
};
use crate::models::{TabType, ToolStatus};
use crate::platform::{open_in_default_player, reveal_in_file_manager};
use crate::resources::{
    download_resource_with_progress, get_resource_catalog_status, ResourceCatalogStatus,
    ResourceDownloadOutcome,
};
use crate::tools::OptionalToolsInfo;
use crate::updater::{
    check_latest_release_for_product, download_release_asset, open_github_url,
    prepare_and_launch_self_update, UpdateCheckResult, UpdateDownloadProgress,
    UpdateDownloadResult, UpdateTargetProduct,
};
use chrono::Utc;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizeSizeScale {
    #[default]
    RelativeToLargest,
    ShareOfTotal,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppUiSettings {
    pub theme: String,
    pub interface_font: String,
    pub accent: String,
    pub window_material: String,
    pub glass_style: String,
    pub titlebar_alpha: u8,
    pub bg_alpha: u8,
    pub show_status_bar: bool,
    pub show_cpu_usage: bool,
    pub show_inline_preview: bool,
    pub preview_muted: bool,
    pub quick_enqueue_expanded: bool,
    pub confirm_replace_original: bool,
    pub playground_tradeoff_open: bool,
    pub replace_original_permanent_delete: bool,
    pub quit_on_close_when_idle: bool,
    pub confirm_replace_larger: bool,
    /// GPUI-specific preview player mode: "internal_mpv" | "external"
    pub preview_player: String,
    /// Configurable table font size in pixels (default 11px)
    pub table_font_size: u8,
    pub organize_size_scale: OrganizeSizeScale,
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
            interface_font: "inter".to_string(),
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
            show_cpu_usage: false,
            show_inline_preview: true,
            preview_muted: false,
            quick_enqueue_expanded: false,
            confirm_replace_original: true,
            playground_tradeoff_open: true,
            replace_original_permanent_delete: true,
            quit_on_close_when_idle: true,
            confirm_replace_larger: true,
            preview_player: "internal_mpv".to_string(),
            table_font_size: 11,
            organize_size_scale: OrganizeSizeScale::default(),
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

#[derive(Debug, Clone, serde::Serialize)]
pub struct DevSandboxState {
    pub is_dev_build: bool,
    pub sandbox_enabled: bool,
}

impl AppService {
    pub fn get_ui_filters(&self) -> Result<serde_json::Value, String> {
        self.scheduler.db.get_workspace_json("ws_ui_filters")
    }

    pub fn save_ui_filters(&self, section: &str, value: serde_json::Value) -> Result<(), String> {
        let mut all: serde_json::Map<String, serde_json::Value> =
            self.scheduler.db.get_workspace_json("ws_ui_filters")?;
        all.insert(section.to_string(), value);
        self.scheduler
            .db
            .set_workspace_json("ws_ui_filters", &serde_json::Value::Object(all))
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

    pub fn get_dev_sandbox_state(&self) -> Result<DevSandboxState, String> {
        let is_dev_build = cfg!(debug_assertions);
        if !is_dev_build {
            return Ok(DevSandboxState {
                is_dev_build: false,
                sandbox_enabled: false,
            });
        }
        let allow_external = self
            .scheduler
            .db
            .get_setting::<String>("dev_allow_external_files")?
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        Ok(DevSandboxState {
            is_dev_build: true,
            sandbox_enabled: !allow_external,
        })
    }

    pub fn set_dev_sandbox_enabled(&self, enabled: bool) -> Result<DevSandboxState, String> {
        let is_dev_build = cfg!(debug_assertions);
        if !is_dev_build {
            return Ok(DevSandboxState {
                is_dev_build: false,
                sandbox_enabled: false,
            });
        }
        let allow_val = if enabled { "0" } else { "1" }.to_string();
        self.scheduler
            .db
            .set_setting("dev_allow_external_files", &allow_val)?;
        Ok(DevSandboxState {
            is_dev_build: true,
            sandbox_enabled: enabled,
        })
    }

    pub fn recheck_tools(&self) -> ToolStatus {
        let status = self.scheduler.refresh_tools(true);
        self.scheduler.emit_snapshot_changed();
        status
    }

    pub fn detect_optional_tools(&self) -> OptionalToolsInfo {
        crate::tools::discover_optional_tools(&self.scheduler.db)
    }

    pub fn locate_ffmpeg_tools(
        &self,
        ffmpeg_path: Option<&str>,
        ffprobe_path: Option<&str>,
        tools_dir: Option<&str>,
        reset_to_auto: bool,
    ) -> Result<ToolStatus, String> {
        crate::tools::apply_tool_location_settings(
            &self.scheduler.db,
            ffmpeg_path,
            ffprobe_path,
            tools_dir,
            reset_to_auto,
        )?;
        let ts = self.scheduler.refresh_tools(true);
        self.scheduler.emit_snapshot_changed();
        Ok(ts)
    }

    pub fn reset_ffmpeg_tools_to_auto(&self) -> Result<ToolStatus, String> {
        self.locate_ffmpeg_tools(None, None, None, true)
    }

    pub fn ffmpeg_source_mode(&self) -> &'static str {
        let managed_dir = crate::tools::managed_tools_bin_dir(&self.scheduler.db.app_data_dir);
        let tools_dir: Option<String> = self.scheduler.db.get_setting("tools_dir").ok().flatten();
        let ff: Option<String> = self.scheduler.db.get_setting("ffmpeg_path").ok().flatten();
        let fp: Option<String> = self.scheduler.db.get_setting("ffprobe_path").ok().flatten();
        if let Some(ref dir) = tools_dir {
            if !dir.trim().is_empty() {
                if std::path::Path::new(dir.trim()) == managed_dir {
                    return "managed";
                }
                return "custom";
            }
        }
        if ff.as_deref().is_some_and(|s| !s.trim().is_empty())
            || fp.as_deref().is_some_and(|s| !s.trim().is_empty())
        {
            return "custom";
        }
        "auto"
    }

    pub fn use_managed_ffmpeg_tools(&self) -> Result<ToolStatus, String> {
        let managed_dir = crate::tools::managed_tools_bin_dir(&self.scheduler.db.app_data_dir);
        let dir_str = managed_dir.to_string_lossy().to_string();
        self.locate_ffmpeg_tools(None, None, Some(&dir_str), false)
    }

    pub fn set_volume_reserve(
        &self,
        volume_id: &str,
        mount_hint: &str,
        reserve_bytes: u64,
    ) -> Result<(), String> {
        self.scheduler
            .db
            .set_volume_reserve(volume_id, mount_hint, reserve_bytes)?;
        self.scheduler.recheck_volumes_and_resume();
        Ok(())
    }

    pub fn recheck_volumes(&self) {
        self.scheduler.recheck_volumes_and_resume();
    }

    pub fn backup_catalog_snapshot(&self) -> Result<String, String> {
        let backup_dir = self.scheduler.db.app_data_dir.join("backups");
        let ts = Utc::now().format("%Y%m%d-%H%M%S");
        let dest = backup_dir.join(format!("media_shack_backup_{ts}.db"));
        self.scheduler.db.backup_database(&dest)?;
        Ok(dest.to_string_lossy().to_string())
    }

    pub fn reveal_output(&self, path: &str) -> Result<(), String> {
        reveal_in_file_manager(Path::new(path))
    }

    pub fn reveal_folder(&self, path: &str) -> Result<(), String> {
        let p = Path::new(path);
        let target = if p.is_file() {
            p.parent().unwrap_or(p)
        } else {
            p
        };
        reveal_in_file_manager(target)
    }

    pub fn reveal_staged_file(&self, job_id: &str) -> Result<(), String> {
        let staged = crate::queue_ops::staged_path_for_reveal(&self.scheduler.db, job_id)?;
        if let Some(ref sp) = staged {
            let p = Path::new(sp);
            if p.exists() {
                return reveal_in_file_manager(p);
            }
            if let Some(parent) = p.parent() {
                if parent.exists() {
                    return reveal_in_file_manager(parent);
                }
            }
        }
        Err("Staged file no longer exists on disk.".to_string())
    }

    pub fn open_external_url(&self, url: &str) -> Result<(), String> {
        open_github_url(url)
    }

    pub fn open_in_default_player(&self, source_path: &str) -> Result<(), String> {
        if source_path.starts_with("mock://") {
            return Err("Mock video has no file on disk.".to_string());
        }
        open_in_default_player(Path::new(source_path))
    }

    pub fn clear_hash_cache(&self) -> Result<usize, String> {
        let deleted = self.scheduler.db.clear_hash_cache()?;
        self.scheduler.emit_snapshot_changed();
        Ok(deleted)
    }

    pub fn cache_get_stats(&self) -> Result<CacheStats, String> {
        get_cache_stats(&self.scheduler.db)
    }

    pub fn cache_evict(&self, max_bytes: u64) -> Result<u64, String> {
        let _lease = crate::cache_crypto::migration_lease(&self.scheduler.db)?;
        evict_cache_to_budget(&self.scheduler.db, max_bytes)
    }

    pub fn cache_clear(&self) -> Result<u64, String> {
        let _lease = crate::cache_crypto::migration_lease(&self.scheduler.db)?;
        clear_analysis_cache(&self.scheduler.db)
    }

    pub fn get_cache_overview(&self) -> Result<CacheOverview, String> {
        get_cache_overview(&self.scheduler.db)
    }

    pub fn save_cache_preferences(
        &self,
        prefs: &CachePreferences,
    ) -> Result<CacheOverview, String> {
        // A stale category toggle must never turn encryption off.
        let db = &self.scheduler.db;
        let _lease = crate::cache_crypto::migration_lease(db)?;
        let mut next = prefs.clone();
        next.encrypt_image_caches = crate::cache::checked_cache_preferences(db)?.encrypt_image_caches;
        save_cache_preferences(db, &next)?;
        get_cache_overview(db)
    }

    /// Explicit, repeatable action. Independent of the preview-generation policy.
    /// Inventory, key loading, crypto and filesystem I/O run on the task worker.
    pub fn set_cache_encryption(&self, encrypt: bool) -> Result<CachePreferences, String> {
        let db = self.scheduler.db.clone();
        let lease = crate::cache_crypto::migration_lease(&db)?;
        let mut prefs = crate::cache::checked_cache_preferences(&db)?;
        if prefs.encrypt_image_caches && !crate::cache_crypto::has_cache_key(&db.app_data_dir) {
            return Err("Preview encryption key missing. Restore the original .cache-key before continuing.".into());
        }
        if encrypt { crate::cache_crypto::get_or_create_cache_key(&db.app_data_dir)?; }
        prefs.encrypt_image_caches = encrypt;
        let label = if encrypt { "Encrypt preview cache" } else { "Decrypt preview cache" };
        let task = self.task_manager.enqueue_task(
            "cache_encryption_migration",
            "cache",
            Vec::new(),
            2,
            "disk_io",
            serde_json::json!({ "encrypt": encrypt, "label": label }),
        )?;
        let (cancel, pause) = self.task_manager.register_control_flags(&task.id);
        let tm = self.task_manager.clone();
        let sched = self.scheduler.clone();
        let tid = task.id.clone();
        let attempt_gen = task.attempt_generation;
        let fail = |error: String| {
            let _ = self.task_manager.update_task_progress_for_attempt(
                &task.id, attempt_gen, "failed", 0.0, None, Some(&error),
            );
            self.scheduler.emit_event("task_updated", serde_json::json!({ "task_id": task.id }));
            error
        };
        save_cache_preferences(&db, &prefs).map_err(&fail)?;
        sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        std::thread::Builder::new().name("preview-cache-migration".into()).spawn(move || {
            let _lease = lease;
            let notify = |state: &str, message: &str| {
                sched.emit_event("cache_migration", serde_json::json!({
                    "task_id": tid, "state": state, "message": message, "encrypt": encrypt,
                }));
                sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
            };
            let Some(_permit) = tm.acquire_resource_permit("disk_io", Some(&cancel)) else {
                let recorded = tm.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    "canceled",
                    0.0,
                    Some("Canceled before start"),
                    None,
                );
                if recorded == Ok(true) {
                    notify("canceled", "Preview conversion stopped. Retry in Settings.");
                } else {
                    sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                }
                return;
            };
            use crate::cache_crypto::migrate_previews;
            let mut last_pct = 0.0;
            let mut last_phase = None;
            let mut last_update = std::time::Instant::now();
            let result = migrate_previews(&db, encrypt, Some(&cancel), Some(&pause), |progress| {
                // Progress counts source bytes only after the verified copy, DB
                // commit and retirement of the old file. Avoid per-item DB writes.
                last_pct = progress.percent();
                let phase = progress.phase;
                if last_phase == Some(phase) && last_update.elapsed().as_millis() < 300 {
                    return;
                }
                last_phase = Some(phase);
                last_update = std::time::Instant::now();
                let msg = progress.summary();
                if tm.update_task_progress_for_attempt(
                    &tid, attempt_gen, "running", last_pct, Some(&msg), None,
                ) == Ok(true) {
                    notify("running", &msg);
                }
            });
            match result {
                Ok(rep) => {
                    let verb_past = if encrypt { "Encrypted" } else { "Decrypted" };
                    let summary = if rep.cancelled {
                        format!(
                            "Stopped after {} previews. Retry in Settings.",
                            rep.converted
                        )
                    } else if rep.converted == 0 {
                        "All cached previews already match the setting".to_string()
                    } else {
                        format!("{verb_past} {} cached preview{}", rep.converted, if rep.converted == 1 { "" } else { "s" })
                    };
                    let st = if rep.cancelled {
                        "canceled"
                    } else {
                        "completed"
                    };
                    let recorded = tm.update_task_progress_for_attempt(
                        &tid,
                        attempt_gen,
                        st,
                        if rep.cancelled { last_pct } else { 100.0 },
                        Some(&summary),
                        None,
                    );
                    // A concurrent Stop wins over a worker's late completion.
                    if recorded == Ok(true) {
                        notify(st, &summary);
                    } else {
                        sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                    }
                    sched.emit_snapshot_changed();
                }
                Err(e) => {
                    let recorded = tm.update_task_progress_for_attempt(
                        &tid,
                        attempt_gen,
                        "failed",
                        last_pct,
                        None,
                        Some(&e),
                    );
                    if recorded == Ok(true) {
                        notify("failed", &e);
                    } else {
                        sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                    }
                }
            }
        }).map_err(|e| fail(format!("Could not update cached previews: {e}")))?;
        Ok(prefs)
    }

    pub fn clear_cache_category(&self, category_id: &str) -> Result<CacheClearResult, String> {
        let _lease = crate::cache_crypto::migration_lease(&self.scheduler.db)?;
        let res = clear_cache_category(&self.scheduler.db, category_id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(res)
    }

    pub fn clear_all_caches(&self) -> Result<CacheClearResult, String> {
        let _lease = crate::cache_crypto::migration_lease(&self.scheduler.db)?;
        let res = clear_all_caches(&self.scheduler.db)?;
        self.scheduler.emit_snapshot_changed();
        Ok(res)
    }

    pub fn get_resource_catalog(&self) -> ResourceCatalogStatus {
        let cached = self.scheduler.tool_status.lock().ok().map(|g| g.clone());
        get_resource_catalog_status(&self.scheduler.db, cached.as_ref())
    }

    pub fn download_resource(
        &self,
        resource_id: &str,
        force: bool,
    ) -> Result<ResourceDownloadOutcome, String> {
        self.download_resource_with_progress(resource_id, force, None)
    }

    pub fn download_resource_with_progress(
        &self,
        resource_id: &str,
        force: bool,
        progress_cb: Option<&(dyn Fn(&crate::intelligence::ModelDownloadProgress) + Send + Sync)>,
    ) -> Result<ResourceDownloadOutcome, String> {
        let out = download_resource_with_progress(
            &self.scheduler.db,
            resource_id,
            force,
            progress_cb,
        )?;
        let _ = self.scheduler.refresh_tools(true);
        self.scheduler.emit_snapshot_changed();
        Ok(out)
    }

    pub fn check_for_updates(
        &self,
        current_version: &str,
        product: UpdateTargetProduct,
    ) -> Result<UpdateCheckResult, String> {
        if crate::ui_test_window::is_active() {
            return Err(crate::ui_test_window::TEST_ONLY.into());
        }
        check_latest_release_for_product(current_version, product)
    }

    pub fn download_and_install_update_with_callback<F>(
        &self,
        download_url: &str,
        asset_name: &str,
        auto_launch: bool,
        self_install: bool,
        wait_for_running: bool,
        on_progress: F,
    ) -> Result<UpdateDownloadResult, String>
    where
        F: Fn(UpdateDownloadProgress) + Send + Sync + 'static,
    {
        if crate::ui_test_window::is_active() {
            return Err(crate::ui_test_window::TEST_ONLY.into());
        }
        let res = if self_install {
            if !crate::updater::is_trusted_update_asset_url(download_url) {
                return Err("Refusing update download from untrusted URL.".to_string());
            }
            self.install_with_queue_drain(wait_for_running, &on_progress, || {
                prepare_and_launch_self_update(&self.app_data_dir, download_url, asset_name, &on_progress)
            })?
        } else {
            download_release_asset(
                &self.app_data_dir,
                download_url,
                asset_name,
                auto_launch,
                on_progress,
            )?
        };

        if !res.downloaded_path.trim().is_empty() {
            let _ = self
                .scheduler
                .db
                .set_setting("pending_update_installer_path", &res.downloaded_path);
        }
        Ok(res)
    }

    pub fn cancel_update_wait(&self) -> Result<(), String> {
        use crate::scheduler::UpdateDrain;
        let mut phase = self.scheduler.update_drain.lock().map_err(|e| e.to_string())?;
        if *phase != UpdateDrain::Waiting {
            return Err("The update is no longer waiting.".into());
        }
        *phase = UpdateDrain::Cancelled;
        Ok(())
    }

    fn install_with_queue_drain(
        &self,
        wait_for_running: bool,
        progress: &dyn Fn(UpdateDownloadProgress),
        install: impl FnOnce() -> Result<UpdateDownloadResult, String>,
    ) -> Result<UpdateDownloadResult, String> {
        use crate::scheduler::{UpdateDrain, UPDATE_RESUME_QUEUES};
        let sched = &self.scheduler;
        {
            let mut phase = sched.update_drain.lock().map_err(|e| e.to_string())?;
            if *phase != UpdateDrain::Idle {
                return Err("An update is already in progress.".into());
            }
            *phase = UpdateDrain::Waiting;
        }
        struct DrainGuard<'a> { sched: &'a crate::scheduler::Scheduler, handoff: bool, saved_resume: bool }
        impl Drop for DrainGuard<'_> {
            fn drop(&mut self) {
                if !self.handoff {
                    if self.saved_resume {
                        let _ = self.sched.db.delete_setting(UPDATE_RESUME_QUEUES);
                    }
                    if let Ok(mut phase) = self.sched.update_drain.lock() {
                        *phase = UpdateDrain::Idle;
                    }
                    self.sched.wake_scheduler();
                }
            }
        }
        let mut guard = DrainGuard { sched, handoff: false, saved_resume: false };
        if self.edit_queue_running(None) {
            return Err("Finish or stop active Edit work before updating.".into());
        }
        let active = || sched.has_active_encode()
            || sched.update_sample_running.load(std::sync::atomic::Ordering::Acquire);
        if !wait_for_running && (active() || sched.db.list_queues()?.iter().any(|q| {
            q.tab_type == TabType::Encode && q.is_running && !q.is_paused
        })) {
            return Err("An encode or queue is currently running.".into());
        }

        let mut announced = false;
        loop {
            {
                let mut phase = sched.update_drain.lock().map_err(|e| e.to_string())?;
                if *phase == UpdateDrain::Cancelled {
                    return Err("Update canceled. The queue can continue.".into());
                }
                if sched.active_suspend_flags.lock().map_err(|e| e.to_string())?.values()
                    .any(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
                {
                    return Err("Resume suspended encodes before updating.".into());
                }
                if !active() {
                    *phase = UpdateDrain::Installing;
                    break;
                }
            }
            if !announced {
                progress(UpdateDownloadProgress {
                    downloaded_bytes: 0, total_bytes: None, percent: None,
                    status: "waiting_for_queue".into(),
                });
                announced = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
        let queues: std::collections::HashSet<_> = sched.db.list_queues()?.into_iter()
            .filter(|q| q.tab_type == TabType::Encode && q.is_running && !q.is_paused && !q.pause_after_current)
            .map(|q| q.id).collect();
        sched.db.set_setting(UPDATE_RESUME_QUEUES, &queues)?;
        guard.saved_resume = true;
        progress(UpdateDownloadProgress {
            downloaded_bytes: 0, total_bytes: None, percent: None, status: "downloading".into(),
        });
        let outcome = install()?;
        guard.handoff = outcome.requires_restart;
        Ok(outcome)
    }

    pub fn download_and_install_update(
        &self,
        download_url: &str,
        asset_name: &str,
        wait_for_running: bool,
        progress_slot: Arc<Mutex<Option<UpdateDownloadProgress>>>,
    ) -> Result<UpdateDownloadResult, String> {
        self.download_and_install_update_with_callback(
            download_url,
            asset_name,
            true,
            true,
            wait_for_running,
            move |prog| {
                if let Ok(mut guard) = progress_slot.lock() {
                    *guard = Some(prog);
                }
            },
        )
    }
}

#[cfg(test)]
mod update_drain_tests {
    use super::*;
    use crate::app_service::CommitImportItem;
    use crate::models::{EncodeRecipe, JobStatus};
    use crate::scheduler::UPDATE_RESUME_QUEUES;
    use std::collections::HashSet;
    use std::sync::{atomic::Ordering, mpsc};
    use std::time::Duration;

    fn launch_receipt(restart: bool) -> UpdateDownloadResult {
        UpdateDownloadResult {
            downloaded_path: String::new(),
            launched: restart,
            self_updating: restart,
            requires_restart: restart,
            message: String::new(),
            platform_os: "synthetic".into(),
        }
    }

    #[test]
    fn update_waits_for_all_workers_then_one_restart_resumes_only_unpaused_pending_queues() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("synthetic.mp4");
        std::fs::write(&source, b"synthetic update fixture").unwrap();
        let svc = AppService::new_for_test(dir.path().join("profile")).unwrap();
        let mut queues = Vec::new();
        for paused in [false, true] {
            let mut q = svc.create_queue_tab(None, Some(TabType::Encode)).unwrap();
            let mut jobs = svc.commit_staged_import(
                &q.id, &dir.path().to_string_lossy(), EncodeRecipe::archive_balanced_default(),
                vec![CommitImportItem {
                    source_path: source.to_string_lossy().into_owned(),
                    source_rel_path: "synthetic.mp4".into(),
                    source_root: None,
                    destination_path: dir.path().join("synthetic-out.mkv").to_string_lossy().into_owned(),
                    input_bytes: 24, probe: None, plan: None,
                    unreadable_error: Some("No decoder should run in this fixture".into()),
                }],
            ).unwrap();
            jobs[0].status = JobStatus::Ready;
            svc.scheduler.db.upsert_job(&jobs[0]).unwrap();
            q.is_running = true;
            q.is_paused = paused;
            svc.scheduler.db.upsert_queue(&q).unwrap();
            queues.push((q.id, jobs.remove(0).id));
        }

        svc.scheduler.active_workers.store(2, Ordering::Release);
        std::thread::scope(|scope| {
            let (waiting, wait_observed) = mpsc::channel();
            let (launched, did_launch) = mpsc::channel();
            let service = &svc;
            let install = scope.spawn(move || service.install_with_queue_drain(
                true, &|p| { if p.status == "waiting_for_queue" { let _ = waiting.send(()); } },
                || { launched.send(()).unwrap(); Ok(launch_receipt(true)) },
            ));
            let observed = wait_observed.recv_timeout(Duration::from_secs(4));
            let held = svc.scheduler.update_holds_admissions();
            svc.scheduler.active_workers.store(1, Ordering::Release);
            let premature = did_launch.recv_timeout(Duration::from_millis(140)).is_ok();
            svc.scheduler.active_workers.store(0, Ordering::Release);
            assert!(observed.is_ok() && held && !premature);
            did_launch.recv_timeout(Duration::from_secs(4)).unwrap();
            assert!(install.join().unwrap().unwrap().requires_restart);
        });
        assert!(svc.scheduler.update_holds_admissions(), "no job may start before exit");
        drop(svc);
        let restarted = AppService::new_for_test(dir.path().join("profile")).unwrap();
        let db = &restarted.scheduler.db;
        assert!(db.get_queue(&queues[0].0).unwrap().unwrap().is_running);
        assert!(db.get_queue(&queues[1].0).unwrap().unwrap().is_paused);
        assert!(queues.iter().all(|(_, job)| db.get_job(job).unwrap().unwrap().status == JobStatus::Ready));
        assert_eq!(db.get_setting::<HashSet<String>>(UPDATE_RESUME_QUEUES).unwrap(), None);
        assert!(!restarted.scheduler.update_holds_admissions());
    }

    #[test]
    fn cancel_failure_and_manual_install_release_update_gate_without_resume_intent() {
        let dir = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(dir.path().join("profile")).unwrap();
        svc.scheduler.active_workers.store(1, Ordering::Release);
        std::thread::scope(|scope| {
            let (waiting, wait_observed) = mpsc::channel();
            let service = &svc;
            let install = scope.spawn(move || service.install_with_queue_drain(
                true, &|p| { if p.status == "waiting_for_queue" { let _ = waiting.send(()); } },
                || panic!("a canceled wait must not launch the installer"),
            ));
            let observed = wait_observed.recv_timeout(Duration::from_secs(4));
            let canceled = svc.cancel_update_wait();
            let result = install.join().unwrap();
            assert!(observed.is_ok() && canceled.is_ok());
            assert!(result.unwrap_err().starts_with("Update canceled."));
        });
        assert!(!svc.scheduler.update_holds_admissions());
        assert_eq!(svc.scheduler.active_workers.load(Ordering::Acquire), 1);
        svc.scheduler.active_workers.store(0, Ordering::Release);

        let failed = svc.install_with_queue_drain(true, &|_| {}, || Err("Synthetic failure".into()));
        assert_eq!(failed.unwrap_err(), "Synthetic failure");
        assert!(!svc.scheduler.update_holds_admissions());
        let manual = svc.install_with_queue_drain(true, &|_| {}, || Ok(launch_receipt(false))).unwrap();
        assert!(!manual.requires_restart && !svc.scheduler.update_holds_admissions());
        assert_eq!(svc.scheduler.db.get_setting::<HashSet<String>>(UPDATE_RESUME_QUEUES).unwrap(), None);
    }
}
