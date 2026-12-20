use super::{new_default_tab, AppService};
use crate::cleanup::{build_cleanup_candidates, build_cleanup_candidates_for_jobs};
use crate::db::JobRowSummary;
use crate::models::*;
use crate::planner::{
    apply_output_regex_to_stem, build_recipe_preview_command, build_track_plan,
    derive_destination_root_from_job, probe_file, resolve_destination_path_with_config,
};
use crate::platform::{disk_space_for_path, TabDriveStatus};
use crate::queue_ops::{
    batch_resolve_staged_publish_in_scheduler, build_staged_output_info,
    check_close_status_in_scheduler, check_queue_preflight_in_db, delete_job_outputs_in_scheduler,
    delete_job_sources_in_scheduler, dequeue_jobs_in_db, dequeue_jobs_with_cleanup_in_db,
    enqueue_jobs_in_db_with_start, execute_single_job_resolution, rename_job_source_in_scheduler,
    replace_original_with_completed_output_in_db_with_options,
    replace_original_with_completed_output_in_db_with_backup_options,
    requeue_job_with_recipe_in_scheduler, resume_job_in_scheduler,
    retry_job_with_preset_in_scheduler, retry_jobs_in_scheduler, retry_jobs_tolerant_in_scheduler,
    revert_jobs_to_original_in_scheduler, start_all_ready_queues_in_scheduler,
    start_queue_in_scheduler, stop_all_queue_jobs_in_scheduler, stop_all_queues_for_quit,
    stop_job_in_scheduler, suspend_job_in_scheduler, suspended_job_count_in_scheduler,
    trash_selected_originals_in_scheduler, update_pending_job_in_scheduler, BatchResolveResult,
    PendingJobPatch, StartQueueResponse,
};
use crate::scheduler::PendingSampleRequest;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use uuid::Uuid;

struct ForwardGuard<'a> {
    service: &'a AppService,
    queue: &'a str,
    stop: Arc<AtomicBool>,
}

impl Drop for ForwardGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut runs) = self.service.active_forwards.lock() {
            runs.remove(self.queue);
        }
    }
}

fn forward_key(path: &str, recipe: &EncodeRecipe, mode: TabType) -> Result<(String, String), String> {
    // Case-distinct names can denote different files on Unix volumes.
    let path = if cfg!(windows) { path.to_ascii_lowercase() } else { path.to_string() };
    let recipe = if mode == TabType::Encode {
        serde_json::to_string(recipe).map_err(|e| e.to_string())?
    } else {
        String::new()
    };
    Ok((path, recipe))
}

pub type BatchJobOutcomes = Vec<(String, Result<String, String>)>;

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
    pub jobs_revision: u64,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct QueueSettingsPatch {
    pub recipe: EncodeRecipe,
    pub priority: ProcessPriority,
    pub recursive_import: bool,
    pub destination_root: Option<String>,
    #[serde(default)]
    pub output_config: OutputConfig,
    pub keep_awake: bool,
    pub error_policy: ErrorPolicy,
    pub min_savings_enabled: bool,
    pub min_savings_pct: f64,
    #[serde(default)]
    pub min_savings_mb: f64,
    pub cleanup_policy: CleanupPolicy,
    pub full_decode_verify: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct JobComparisonAvailability {
    pub job_id: String,
    pub job_status: String,
    pub is_encoding: bool,
    pub source_path: String,
    pub encoded_path: Option<String>,
    pub original_available: bool,
    pub encoded_available: bool,
    pub can_compare: bool,
    pub duration_secs: f64,
    pub reason: Option<String>,
}

/// Item progress remains independent. Invalidate expensive queue snapshots
/// at most four times per second plus a final flush. Mark before the operation:
/// an error may still follow an already-committed write on a previous row.
struct ReviewSnapshots<'a> {
    scheduler: &'a crate::scheduler::Scheduler,
    last: std::time::Instant,
    dirty: bool,
}

impl ReviewSnapshots<'_> {
    fn flush(&mut self) {
        if self.dirty {
            self.scheduler.emit_snapshot_changed();
            self.last = std::time::Instant::now();
            self.dirty = false;
        }
    }
}

impl Drop for ReviewSnapshots<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ReviewOriginalsProgress {
    pub total: usize,
    pub done: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub current_file: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BatchResolveProgress {
    pub total: usize,
    pub done: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub current_file: String,
    pub phase: String,
}

/// Canonical propagation of a tab's queue config onto an individual pending job.
pub fn apply_queue_config_to_job(
    q: &QueueTab,
    job: &mut JobRecord,
    reserved: &mut HashSet<String>,
    ffprobe_opt: Option<&PathBuf>,
    force_ready_on_ok: bool,
    preserve_existing_dest_reservation: bool,
) -> Result<(), String> {
    if !preserve_existing_dest_reservation {
        reserved.remove(&job.destination_path.to_ascii_lowercase());
    }
    job.recipe = q.recipe.clone();
    job.output_mode = q.output_config.mode;
    job.replace_behavior = q.output_config.replace_behavior;
    job.min_savings_enabled = q.min_savings_enabled;
    job.min_savings_pct = q.min_savings_pct;
    job.min_savings_mb = q.min_savings_mb;
    // Applying settings requires fresh cleanup consent if policy changed
    job.cleanup_policy = q.cleanup_policy;
    job.consent_id = None;

    let dest_root = q
        .destination_root
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            derive_destination_root_from_job(
                Path::new(&job.destination_path),
                Path::new(&job.source_rel_path),
            )
        });
    let new_dest = resolve_destination_path_with_config(
        Path::new(&job.source_path),
        Path::new(&job.source_rel_path),
        &dest_root,
        &job.recipe,
        &q.output_config,
        reserved,
    )?;
    job.destination_path = new_dest.to_string_lossy().to_string();
    if let Some(dp) = Path::new(&job.destination_path).parent() {
        if let Ok(vs) = disk_space_for_path(dp) {
            job.dest_volume_id = Some(vs.volume_id);
        }
    }

    // Recompute stream plan using cached probe when available (avoids stalling network shares)
    let probe_res = if let Some(cached) = job.probe.clone() {
        Ok(cached)
    } else if let Some(fp_bin) = ffprobe_opt {
        probe_file(fp_bin, Path::new(&job.source_path))
    } else {
        Err("ffprobe not available".to_string())
    };
    match probe_res {
        Ok(probe) => {
            let plan = build_track_plan(
                Path::new(&job.source_path),
                &probe,
                &job.recipe,
                &job.compat_overrides,
            );
            if plan.is_ready {
                let was_queued = job.status == JobStatus::Queued;
                job.status = if force_ready_on_ok {
                    JobStatus::Ready
                } else if was_queued {
                    JobStatus::Queued
                } else {
                    JobStatus::Ready
                };
                job.status_reason = None;
                job.error_stage = None;
                job.error_message = None;
            } else {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("planning".to_string());
                job.error_message = plan.issues.first().map(|i| i.summary.clone());
            }
            job.probe = Some(probe);
            job.plan = Some(plan);
        }
        Err(e) => {
            if ffprobe_opt.is_some() {
                job.status = JobStatus::NeedsAttention;
                job.error_stage = Some("preflight".to_string());
                job.error_message = Some(e);
            }
        }
    }
    Ok(())
}

impl AppService {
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
        let tab_job_summaries = self.scheduler.cached_tab_job_summaries()?;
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

        let active_speed_history = self.scheduler.active_speed_history_snapshot();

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
            jobs_revision: self.scheduler.snapshot_revision(),
        })
    }

    pub fn load_tab_rows(&self, queue_id: &str) -> Result<Vec<JobRowSummary>, String> {
        self.scheduler.db.list_job_rows_for_queue(queue_id)
    }

    pub fn load_tab_queued_jobs(&self, queue_id: &str) -> Result<Vec<JobRecord>, String> {
        self.scheduler.db.list_queued_jobs_for_queue(queue_id)
    }

    pub fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        self.scheduler.db.get_job(job_id)
    }

    pub fn get_tab_jobs_page(
        &self,
        queue_id: &str,
        sort_by: Option<&str>,
        sort_desc: bool,
        search: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<TabJobsPage, String> {
        let sort_col = sort_by.unwrap_or("position");
        let lim = limit.clamp(1, 1000);
        let (items, total_count, total_bytes) = self.scheduler.db.list_jobs_for_queue_page(
            queue_id, sort_col, sort_desc, search, offset, lim,
        )?;
        Ok(TabJobsPage {
            queue_id: queue_id.to_string(),
            total_count,
            total_bytes,
            offset,
            limit: lim,
            items,
        })
    }

    pub fn get_tab_job_rows_page(
        &self,
        queue_id: &str,
        sort_by: Option<&str>,
        sort_desc: bool,
        search: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<TabJobRowsPage, String> {
        let sort_col = sort_by.unwrap_or("position");
        let lim = limit.clamp(1, 5000);
        let (items, total_count, total_bytes) = self.scheduler.db.list_job_rows_for_queue_page(
            queue_id, sort_col, sort_desc, search, offset, lim,
        )?;
        Ok(TabJobRowsPage {
            queue_id: queue_id.to_string(),
            total_count,
            total_bytes,
            offset,
            limit: lim,
            items,
        })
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
            TabType::Playground => format!("Playground {}", queues.len() + 1),
            TabType::Edit => format!("Edit {}", queues.len() + 1),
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
        self.scheduler
            .db
            .set_setting("active_queue_id", &queue_id)?;
        Ok(())
    }

    pub fn rename_queue_tab(&self, queue_id: &str, name: &str) -> Result<(), String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Tab name cannot be empty.".to_string());
        }
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        q.name = trimmed.to_string();
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn reorder_queue_tabs(&self, ordered_queue_ids: &[String]) -> Result<(), String> {
        self.scheduler.db.reorder_queues(ordered_queue_ids)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn delete_queue_tab(&self, queue_id: &str) -> Result<(), String> {
        let edit_workers = self.edit_workers.lock().map_err(|e| e.to_string())?;
        if edit_workers.contains_key(queue_id) {
            return Err("Stop the active edit before closing this tab.".into());
        }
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
        drop(edit_workers);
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
        self.scheduler.db.set_queue_tab_type(queue_id, tab_type)?;
        let saved = self.scheduler.db.get_queue(queue_id)?
            .ok_or_else(|| "Queue tab not found".to_string())?;
        self.scheduler.emit_queue_meta_changed(queue_id);
        Ok(saved)
    }

    pub fn set_tab_workspace_meta(
        &self,
        queue_id: &str,
        meta: TabWorkspaceMeta,
    ) -> Result<TabWorkspaceMeta, String> {
        let mut map: HashMap<String, TabWorkspaceMeta> =
            self.scheduler.db.get_workspace_json("ws_tab_meta")?;
        map.insert(queue_id.to_string(), meta.clone());
        self.scheduler.db.set_workspace_json("ws_tab_meta", &map)?;
        self.scheduler.emit_snapshot_changed();
        Ok(meta)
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
        apply_output_regex_to_stem("check", &tab.output_config)?;
        let mut q = self
            .scheduler
            .db
            .get_queue(&tab.id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let mut recipe = tab.recipe.clone();
        if recipe.family == PresetFamily::Archive {
            let (min_crf, max_crf) = recipe.codec.crf_range();
            recipe.crf = recipe.crf.clamp(min_crf, max_crf);
        }
        recipe.is_custom = !recipe.matches_builtin_defaults();
        let next_min_pct = tab.min_savings_pct.clamp(0.0, 95.0);
        let next_min_mb = tab.min_savings_mb.clamp(0.0, 100_000.0);
        let settings_changed = q.recipe != recipe
            || q.priority != tab.priority
            || q.recursive_import != tab.recursive_import
            || q.destination_root != tab.destination_root
            || q.output_config != tab.output_config
            || q.keep_awake != tab.keep_awake
            || q.error_policy != tab.error_policy
            || q.min_savings_enabled != tab.min_savings_enabled
            || (q.min_savings_pct - next_min_pct).abs() > f64::EPSILON
            || (q.min_savings_mb - next_min_mb).abs() > f64::EPSILON
            || q.cleanup_policy != tab.cleanup_policy
            || q.full_decode_verify != tab.full_decode_verify;
        q.name = tab.name.clone();
        // Preserve DB `q.tab_type`: mode switches go through `set_queue_tab_type`,
        // so delayed/debounced settings saves with a stale `QueueTab` clone must
        // never revert a tab back from Playground/Explore/etc. to Encode.
        q.recipe = recipe;
        q.priority = tab.priority;
        q.recursive_import = tab.recursive_import;
        q.destination_root = tab.destination_root.clone();
        q.output_config = tab.output_config.clone();
        q.keep_awake = tab.keep_awake;
        q.error_policy = tab.error_policy;
        q.min_savings_enabled = tab.min_savings_enabled;
        q.min_savings_pct = next_min_pct;
        q.min_savings_mb = next_min_mb;
        q.cleanup_policy = tab.cleanup_policy;
        q.full_decode_verify = tab.full_decode_verify;
        if settings_changed {
            q.profile_id = None;
            q.profile_name = None;
        }
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.apply_priority_for_queue(&q.id, q.priority);
        self.scheduler.emit_snapshot_changed();
        Ok(q)
    }

    pub fn update_queue_settings(
        &self,
        queue_id: &str,
        patch: QueueSettingsPatch,
    ) -> Result<QueueTab, String> {
        apply_output_regex_to_stem("check", &patch.output_config)?;
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let mut recipe = patch.recipe;
        if recipe.family == PresetFamily::Archive {
            let (min_crf, max_crf) = recipe.codec.crf_range();
            recipe.crf = recipe.crf.clamp(min_crf, max_crf);
        }
        recipe.is_custom = !recipe.matches_builtin_defaults();
        let next_min_pct = patch.min_savings_pct.clamp(0.0, 95.0);
        let next_min_mb = patch.min_savings_mb.clamp(0.0, 100_000.0);
        let dest_changed = q.destination_root != patch.destination_root;
        let settings_changed = q.recipe != recipe
            || q.priority != patch.priority
            || q.recursive_import != patch.recursive_import
            || dest_changed
            || q.output_config != patch.output_config
            || q.keep_awake != patch.keep_awake
            || q.error_policy != patch.error_policy
            || q.min_savings_enabled != patch.min_savings_enabled
            || (q.min_savings_pct - next_min_pct).abs() > f64::EPSILON
            || (q.min_savings_mb - next_min_mb).abs() > f64::EPSILON
            || q.cleanup_policy != patch.cleanup_policy
            || q.full_decode_verify != patch.full_decode_verify;
        q.recipe = recipe;
        q.priority = patch.priority;
        q.recursive_import = patch.recursive_import;
        q.destination_root = patch.destination_root;
        q.output_config = patch.output_config;
        q.keep_awake = patch.keep_awake;
        q.error_policy = patch.error_policy;
        q.min_savings_enabled = patch.min_savings_enabled;
        q.min_savings_pct = next_min_pct;
        q.min_savings_mb = next_min_mb;
        q.cleanup_policy = patch.cleanup_policy;
        q.full_decode_verify = patch.full_decode_verify;
        if settings_changed {
            q.profile_id = None;
            q.profile_name = None;
        }
        self.scheduler.db.upsert_queue(&q)?;
        if dest_changed {
            self.scheduler.invalidate_volume_info_cache();
        }
        self.scheduler.apply_priority_for_queue(&q.id, q.priority);
        self.scheduler.emit_queue_meta_changed(&q.id);
        Ok(q)
    }

    /// Returns the live FFmpeg CLI preview command for the queue's active recipe,
    /// optionally anchored to a specific job's path, probe, and compatibility overrides.
    pub fn preview_ffmpeg_command(
        &self,
        queue_id: &str,
        job_id: Option<&str>,
    ) -> Result<String, String> {
        let q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let job = match job_id {
            Some(jid) if !jid.trim().is_empty() => self.scheduler.db.get_job(jid)?,
            _ => None,
        };
        let input_path = job.as_ref().map(|j| Path::new(j.source_path.as_str()));
        let probe = job.as_ref().and_then(|j| j.probe.as_ref());
        let overrides = job.as_ref().map(|j| &j.compat_overrides);
        Ok(build_recipe_preview_command(
            &q.recipe,
            input_path,
            probe,
            overrides,
        ))
    }

    /// Computes live destination path, track plan, and FFmpeg command for a Listed job
    /// using the queue's current setup (recipe + output_config + destination_root).
    pub fn preview_listed_job(
        &self,
        queue_id: &str,
        job_id: &str,
    ) -> Result<LiveJobPreview, String> {
        let q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| "Job not found".to_string())?;
        let src_path = Path::new(&job.source_path);
        let dest_root = q
            .destination_root
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let derived = derive_destination_root_from_job(
                    Path::new(&job.destination_path),
                    Path::new(&job.source_rel_path),
                );
                if derived.as_os_str().is_empty() {
                    src_path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .to_path_buf()
                } else {
                    derived
                }
            });
        let mut reserved = HashSet::new();
        let destination_path = resolve_destination_path_with_config(
            src_path,
            Path::new(&job.source_rel_path),
            &dest_root,
            &q.recipe,
            &q.output_config,
            &mut reserved,
        )
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| job.destination_path.clone());
        let plan = job
            .probe
            .as_ref()
            .map(|pr| build_track_plan(src_path, pr, &q.recipe, &job.compat_overrides));
        let command = plan
            .as_ref()
            .map(|p| p.printable_command.clone())
            .unwrap_or_else(|| {
                build_recipe_preview_command(
                    &q.recipe,
                    Some(src_path),
                    job.probe.as_ref(),
                    Some(&job.compat_overrides),
                )
            });
        Ok(LiveJobPreview {
            destination_path,
            plan,
            command,
        })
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
        self.apply_queue_settings_to_waiting(queue_id, None)
    }

    pub fn apply_queue_settings_to_waiting(
        &self,
        queue_id: &str,
        job_ids: Option<&[String]>,
    ) -> Result<usize, String> {
        let q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        apply_output_regex_to_stem("check", &q.output_config)?;
        let (_, ffprobe_opt) = self.tool_paths();
        let mut reserved = self.scheduler.db.list_all_destination_paths()?;
        let mut jobs = match job_ids {
            Some(ids) => self.scheduler.db.list_jobs_by_ids(ids)?,
            None => self.scheduler.db.list_jobs_for_queue(queue_id)?,
        };
        // The chunked ID query is unordered; retain deterministic suffix allocation.
        jobs.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));
        jobs.dedup_by(|a, b| a.id == b.id);
        let mut updated = 0usize;
        for mut job in jobs {
            if job.queue_id != queue_id || !job.status.accepts_waiting_settings() {
                continue;
            }
            apply_queue_config_to_job(
                &q,
                &mut job,
                &mut reserved,
                ffprobe_opt.as_ref(),
                false,
                false,
            )?;
            self.scheduler.previews.mark_sample_stale_if_matching(&job.id);
            job.updated_at = Utc::now().timestamp();
            self.scheduler.db.upsert_job(&job)?;
            updated += 1;
        }
        self.scheduler.emit_snapshot_changed();
        Ok(updated)
    }

    pub fn cancel_tab_forward(&self, queue_id: &str) -> bool {
        if let Ok(runs) = self.active_forwards.lock() {
            if let Some(stop) = runs.get(queue_id) {
                stop.store(true, Ordering::Relaxed);
                return true;
            }
        }
        false
    }

    /// Extended forwarding helper supporting custom tab names, forwarding encoded/repaired
    /// outputs (`use_output_file`), and decision-driven recipe defaults.
    #[allow(clippy::too_many_arguments)]
    pub fn forward_resources_to_tab_with_options(
        &self,
        from_queue_id: &str,
        target_queue_id: Option<&str>,
        new_tab_name: Option<&str>,
        new_tab_mode: Option<TabType>,
        job_ids: &[String],
        use_output_file: bool,
    ) -> Result<QueueTab, String> {
        let destination_is_edit = match target_queue_id {
            Some(id) => self.scheduler.db.get_queue(id)?.is_some_and(|q| q.tab_type == TabType::Edit),
            None => new_tab_mode == Some(TabType::Edit),
        };
        if destination_is_edit {
            return self.edit_forward_jobs(
                from_queue_id, target_queue_id, new_tab_name, job_ids, use_output_file,
            );
        }
        let from_q = self
            .scheduler
            .db
            .get_queue(from_queue_id)?
            .ok_or_else(|| "Source tab not found".to_string())?;
        if job_ids.is_empty() {
            return Err("Select at least one item to forward.".into());
        }
        let guard = {
            let mut runs = self.active_forwards.lock().map_err(|e| e.to_string())?;
            if runs.contains_key(from_queue_id) {
                return Err("This tab is already forwarding files.".into());
            }
            let stop = Arc::new(AtomicBool::new(false));
            runs.insert(from_queue_id.into(), stop.clone());
            ForwardGuard { service: self, queue: from_queue_id, stop }
        };
        let dec_map: HashMap<String, String> =
            self.scheduler.db.get_workspace_json("ws_job_decisions")?;
        let repair_map: HashMap<String, TabRepairItemState> = if use_output_file && from_q.tab_type == TabType::Repair {
            self.scheduler.db.get_workspace_json_strict("ws_tab_repair_items")?
        } else {
            HashMap::new()
        };

        let dest_tab = if let Some(tid) = target_queue_id {
            self.scheduler
                .db
                .get_queue(tid)?
                .ok_or_else(|| "Destination tab not found".to_string())?
        } else {
            let queues = self.scheduler.db.list_queues()?;
            let next_order = queues.iter().map(|q| q.tab_order).max().unwrap_or(-1) + 1;
            let mode = new_tab_mode.unwrap_or(TabType::Encode);
            let tname = new_tab_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("{} · Forwarded", from_q.name));
            let mut q = new_default_tab(Uuid::new_v4().to_string(), tname, next_order, mode);
            q.profile_id = from_q.profile_id.clone();
            q.profile_name = from_q.profile_name.clone();
            q.destination_root = from_q.destination_root.clone();
            q.min_savings_enabled = from_q.min_savings_enabled;
            q.min_savings_pct = from_q.min_savings_pct;
            q.min_savings_mb = from_q.min_savings_mb;
            q
        };

        let mut existing_keys = HashSet::new();
        if target_queue_id.is_some() {
            for j in self.scheduler.db.list_jobs_for_queue(&dest_tab.id)? {
                existing_keys.insert(forward_key(&j.source_path, &j.recipe, dest_tab.tab_type)?);
            }
        }
        let mut reserved = self.scheduler.db.list_all_destination_paths()?;
        let mut next_pos = self.scheduler.db.next_job_position(&dest_tab.id)?;
        let batch_id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        let mut selected = Vec::new();
        let mut added = Vec::new();

        for jid in job_ids {
            if guard.stop.load(Ordering::Relaxed) {
                return Err("Forward stopped. Nothing was added.".into());
            }
            let src_job = self.scheduler.db.get_job(jid)?
                .filter(|job| job.queue_id == from_queue_id)
                .ok_or("A selected file no longer belongs to this tab. Review the selection and try again.")?;
            let encoded = use_output_file && from_q.tab_type != TabType::Repair;
            let resolved_src_str = if use_output_file {
                let output = if encoded {
                    (src_job.status == JobStatus::Completed).then_some(&src_job.destination_path)
                } else {
                    repair_map.get(jid)
                        .filter(|r| r.job_id == *jid && r.queue_id == from_queue_id
                            && matches!(r.status.as_str(), "partial" | "partial_recovery" | "recovered"))
                        .and_then(|r| r.output_path.as_ref())
                };
                output.filter(|path| Path::new(path).is_file()).cloned().ok_or_else(|| {
                    format!("Output unavailable for {}. Restore the output or explicitly choose the original.", src_job.source_rel_path)
                })?
            } else {
                src_job.source_path.clone()
            };
            selected.push((jid.clone(), src_job.source_path.clone(), encoded.then(|| resolved_src_str.clone())));

            let decision = dec_map.get(jid).cloned();
            let recipe = match decision.as_deref() {
                Some("compress_compact") => EncodeRecipe::default_for(
                    PresetFamily::Archive,
                    PresetVariant::Balanced,
                    VideoCodec::Av1,
                    ContainerFormat::Mkv,
                ),
                Some("compress_balanced") => EncodeRecipe::archive_balanced_default(),
                _ => dest_tab.recipe.clone(),
            };

            if !existing_keys.insert(forward_key(&resolved_src_str, &recipe, dest_tab.tab_type)?) {
                continue;
            }

            let src_path = PathBuf::from(&resolved_src_str);
            let rel_path = Path::new(&resolved_src_str)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| src_job.source_rel_path.clone());
            // An output is a different file. Never borrow the original’s
            // identity, size or stream metadata if a read or probe fails.
            let fp = match crate::platform::capture_file_identity(&src_path) {
                Ok(fp) => Some(fp),
                Err(e) if use_output_file => return Err(format!("Cannot read output {rel_path}: {e}")),
                Err(_) => src_job.source_fingerprint.clone(),
            };
            let input_bytes = fp.as_ref().map_or(src_job.input_bytes, |f| f.size_bytes);

            let dest_root = dest_tab
                .destination_root
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    src_path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .to_path_buf()
                });
            let final_dest = resolve_destination_path_with_config(
                &src_path,
                Path::new(&rel_path),
                &dest_root,
                &recipe,
                &dest_tab.output_config,
                &mut reserved,
            )?;
            let dest_vol_id = disk_space_for_path(final_dest.parent().unwrap_or(&dest_root))
                .ok()
                .map(|v| v.volume_id);

            // The bounded media-probe queue runs after the atomic write.
            let fresh_probe = if use_output_file { None } else { src_job.probe.clone() };
            let needs_probe = fresh_probe.is_none() && !resolved_src_str.starts_with("mock://");

            let recomputed_plan = fresh_probe
                .as_ref()
                .map(|pr| build_track_plan(&src_path, pr, &recipe, &CompatOverrides::default()));

            let (status, error_stage, error_message) = if let Some(ref pl) = recomputed_plan {
                if pl.is_ready {
                    (JobStatus::Listed, None, None)
                } else {
                    (
                        JobStatus::NeedsAttention,
                        Some("planning".to_string()),
                        pl.issues.first().map(|i| i.summary.clone()),
                    )
                }
            } else {
                (JobStatus::Listed, None, None)
            };

            let new_job = JobRecord {
                id: Uuid::new_v4().to_string(),
                queue_id: dest_tab.id.clone(),
                batch_id: batch_id.clone(),
                position: next_pos,
                source_path: resolved_src_str,
                source_rel_path: rel_path,
                source_root: src_path.parent().map(|p| p.to_string_lossy().to_string()),
                source_fingerprint: fp,
                destination_path: final_dest.to_string_lossy().to_string(),
                dest_volume_id: dest_vol_id,
                output_mode: dest_tab.output_config.mode,
                replace_behavior: dest_tab.output_config.replace_behavior,
                staged_path: None,
                staged_bytes: None,
                recipe,
                compat_overrides: CompatOverrides::default(),
                status,
                status_reason: needs_probe.then(|| "Computing media stats…".to_string()),
                probe: fresh_probe,
                original_probe: None,
                original_source_path: None,
                plan: recomputed_plan,
                input_bytes,
                output_bytes: None,
                output_fingerprint: None,
                error_stage,
                error_message,
                diagnostics: None,
                cleanup_policy: dest_tab.cleanup_policy,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: dest_tab.min_savings_enabled,
                min_savings_pct: dest_tab.min_savings_pct,
                min_savings_mb: dest_tab.min_savings_mb,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: now,
                updated_at: now,
                completed_at: None,
            };
            next_pos += 1;
            added.push(new_job);
        }

        self.scheduler.db.commit_forward(
            &from_q, &dest_tab, target_queue_id.is_none(), &selected, &added, &guard.stop,
        )?;
        if added.len() < selected.len() {
            self.scheduler.emit_event("forward_summary", serde_json::json!({
                "message": format!("Forwarded {} to {}. {} already present.", added.len(), dest_tab.name, selected.len() - added.len()),
            }));
        }
        super::enqueue_background_probes(self.scheduler.clone(), added, 0);
        self.scheduler.wake_scheduler();
        self.scheduler.emit_snapshot_changed();
        Ok(dest_tab)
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
        self.forward_resources_to_tab_with_options(
            from_queue_id,
            target_queue_id,
            None,
            Some(new_tab_mode),
            job_ids,
            false,
        )
    }

    pub fn enqueue_jobs(
        &self,
        queue_id: &str,
        job_ids: &[String],
        reviewed_batch: Option<&str>,
    ) -> Result<StartQueueResponse, String> {
        self.enqueue_jobs_with_start(queue_id, job_ids, reviewed_batch, true)
    }

    pub fn enqueue_jobs_with_start(
        &self,
        queue_id: &str,
        job_ids: &[String],
        reviewed_batch: Option<&str>,
        start_now: bool,
    ) -> Result<StartQueueResponse, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let (_, ffprobe_opt) = self.tool_paths();
        let (resp, updated_ids) = enqueue_jobs_in_db_with_start(
            &self.scheduler.db,
            ffprobe_opt.as_ref(),
            queue_id,
            job_ids,
            reviewed_batch,
            start_now,
        )?;
        for id in &updated_ids {
            self.scheduler.previews.mark_sample_stale_if_matching(id);
        }
        if !updated_ids.is_empty() {
            // The scheduler decides whether a running queue can immediately
            // dispatch its new work. A stopped or paused queue remains idle.
            self.scheduler.wake_scheduler();
            self.scheduler.emit_snapshot_changed();
        }
        Ok(resp)
    }

    pub fn dequeue_jobs(&self, job_ids: &[String]) -> Result<usize, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let removed = dequeue_jobs_in_db(&self.scheduler.db, job_ids)?;
        self.scheduler.emit_snapshot_changed();
        Ok(removed)
    }

    pub fn dequeue_jobs_with_cleanup(
        &self,
        job_ids: &[String],
        delete_outputs: Option<bool>,
    ) -> Result<usize, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let removed = dequeue_jobs_with_cleanup_in_db(&self.scheduler.db, job_ids, delete_outputs)?;
        self.scheduler.emit_snapshot_changed();
        Ok(removed)
    }

    pub fn dequeue_jobs_with_progress(
        &self,
        job_ids: &[String],
        delete_outputs: Option<bool>,
        on_progress: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<usize, String> {
        let progress = crate::queue_ops::RemovalTracker::new(job_ids.len(), &on_progress);
        progress.stage("Waiting for file cleanup…");
        let _guard = self.scheduler.cleanup_lock.lock();
        let removed = crate::queue_ops::dequeue_jobs_with_progress_in_db(
            &self.scheduler.db, job_ids, delete_outputs, Some(&progress),
        )?;
        self.scheduler.emit_snapshot_changed();
        Ok(removed)
    }

    /// Scans `Listed` jobs in a tab for existing encoded output files on disk (for example,
    /// outputs leaked by an earlier Clear Finished) and re-associates them back as `Completed`
    /// queue items so the user can review, replace, or delete them.
    ///
    /// Strictly checks each job's already-stored `destination_path` first, and only falls back
    /// to the legacy mirrored output layout (`evaluate_output_target_legacy`), never the new
    /// flat per-tab default.
    pub fn reassociate_orphaned_outputs(
        &self,
        queue_id: &str,
    ) -> Result<ReassociateOutputsResult, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let mut active_dests: HashSet<String> = jobs
            .iter()
            .filter(|j| j.status != JobStatus::Listed && !j.destination_path.is_empty())
            .map(|j| j.destination_path.to_ascii_lowercase())
            .collect();

        let now = Utc::now().timestamp();
        let mut scanned_count = 0usize;
        let mut recovered_count = 0usize;
        let mut total_bytes = 0u64;
        let mut updated: Vec<JobRecord> = Vec::new();

        for mut job in jobs {
            if job.status != JobStatus::Listed {
                continue;
            }
            scanned_count += 1;

            let src_path = PathBuf::from(&job.source_path);
            let src_canon = src_path.canonicalize().ok();
            let mut candidates: Vec<PathBuf> = Vec::new();

            // 1. Always check the job's stored destination_path first (preserved verbatim by dequeue).
            if !job.destination_path.trim().is_empty() && job.destination_path != job.source_path {
                candidates.push(PathBuf::from(&job.destination_path));
            }

            // 2. Fallback: check the legacy output config layout (mirrored relDir or custom template),
            // never the new flat per-tab default.
            if let Some(dest_root_str) = queue.destination_root.as_deref().filter(|s| !s.trim().is_empty()) {
                if let Ok((target_dir, base_name, ext)) = crate::planner::evaluate_output_target_legacy(
                    &src_path,
                    Path::new(&job.source_rel_path),
                    Path::new(dest_root_str),
                    &job.recipe,
                    &queue.output_config,
                ) {
                    let legacy_base = target_dir.join(format!("{base_name}.{ext}"));
                    if !candidates.contains(&legacy_base) {
                        candidates.push(legacy_base);
                    }
                    for n in 1..=3u32 {
                        let numbered = target_dir.join(format!("{base_name} ({n}).{ext}"));
                        if !candidates.contains(&numbered) {
                            candidates.push(numbered);
                        }
                    }
                }
            }

            let mut matched: Option<(String, u64)> = None;
            for cand in candidates {
                let cand_str = cand.to_string_lossy().to_string();
                if cand_str.is_empty() || cand_str == job.source_path {
                    continue;
                }
                if active_dests.contains(&cand_str.to_ascii_lowercase()) {
                    continue;
                }
                let Ok(meta) = std::fs::metadata(&cand) else {
                    continue;
                };
                if !meta.is_file() || meta.len() == 0 {
                    continue;
                }
                if let (Some(sc), Ok(cc)) = (src_canon.as_ref(), cand.canonicalize()) {
                    if *sc == cc {
                        continue;
                    }
                }
                matched = Some((cand_str, meta.len()));
                break;
            }

            if let Some((found_path, bytes)) = matched {
                active_dests.insert(found_path.to_ascii_lowercase());
                job.destination_path = found_path;
                job.status = JobStatus::Completed;
                job.output_bytes = Some(bytes);
                job.cleanup_outcome = CleanupOutcome::None;
                job.error_stage = None;
                job.error_message = None;
                job.status_reason = Some("Recovered encoded output on disk".to_string());
                job.updated_at = now;
                recovered_count += 1;
                total_bytes = total_bytes.saturating_add(bytes);
                updated.push(job);
            }
        }

        if !updated.is_empty() {
            self.scheduler.db.upsert_jobs_batch(&updated)?;
            self.scheduler.emit_snapshot_changed();
        }

        Ok(ReassociateOutputsResult {
            recovered_count,
            scanned_count,
            total_bytes,
        })
    }

    /// Scans output directories associated with a tab (configured `destination_root`,
    /// job `destination_path` parent folders, and legacy mirrored subfolders) and removes
    /// empty output folders bottom-up. Never removes any source folder or ancestor of a
    /// source file.
    pub fn clean_empty_output_folders(
        &self,
        queue_id: &str,
    ) -> Result<CleanEmptyFoldersResult, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let queue = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;

        // Never delete any source root, source parent folder, or ancestor of a source file.
        let mut protected_dirs: HashSet<PathBuf> = HashSet::new();
        let mut protect_with_ancestors = |dir: &Path| {
            let resolved = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
            for anc in resolved.ancestors() {
                if !protected_dirs.insert(anc.to_path_buf()) {
                    break;
                }
            }
        };
        for job in &jobs {
            if let Some(parent) = Path::new(&job.source_path).parent() {
                if !parent.as_os_str().is_empty() {
                    protect_with_ancestors(parent);
                }
            }
            if let Some(sr) = job.source_root.as_deref().filter(|s| !s.trim().is_empty()) {
                protect_with_ancestors(Path::new(sr));
            }
        }

        // Collect candidate output roots: tab destination_root + every job's destination parent
        // and derived legacy destination root.
        let mut candidate_roots: Vec<PathBuf> = Vec::new();
        let mut seen_roots: HashSet<PathBuf> = HashSet::new();
        let mut push_candidate = |dir: &Path| {
            if dir.as_os_str().is_empty() || !dir.is_dir() {
                return;
            }
            let canon = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
            if protected_dirs.contains(&canon) {
                return;
            }
            if seen_roots.insert(canon.clone()) {
                candidate_roots.push(canon);
            }
        };

        if let Some(dr) = queue
            .destination_root
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            push_candidate(Path::new(dr));
        }
        for job in &jobs {
            if job.destination_path.trim().is_empty() || job.destination_path == job.source_path {
                continue;
            }
            let dest_p = Path::new(&job.destination_path);
            if let Some(parent) = dest_p.parent() {
                push_candidate(parent);
            }
            let derived =
                derive_destination_root_from_job(dest_p, Path::new(&job.source_rel_path));
            if !derived.as_os_str().is_empty() {
                push_candidate(&derived);
            }
        }

        fn is_ignorable_os_junk(name: &str) -> bool {
            name.eq_ignore_ascii_case(".DS_Store")
                || name.eq_ignore_ascii_case("Thumbs.db")
                || name.eq_ignore_ascii_case("desktop.ini")
        }

        fn prune_dir_recursive(
            dir: &Path,
            protected: &HashSet<PathBuf>,
            visited: &mut HashSet<PathBuf>,
            scanned: &mut usize,
            removed: &mut usize,
            depth: usize,
        ) -> bool {
            if depth > 32 {
                return false;
            }
            let Ok(meta) = std::fs::symlink_metadata(dir) else {
                return false;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return false;
            }
            let canon = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
            if !visited.insert(canon.clone()) {
                return false;
            }
            *scanned += 1;

            let Ok(entries) = std::fs::read_dir(&canon) else {
                return false;
            };
            let mut junk_files: Vec<PathBuf> = Vec::new();
            let mut has_real_content = false;

            for entry in entries.flatten() {
                let p = entry.path();
                let Ok(ft) = entry.file_type() else {
                    has_real_content = true;
                    continue;
                };
                if ft.is_symlink() {
                    has_real_content = true;
                } else if ft.is_dir() {
                    let child_removed =
                        prune_dir_recursive(&p, protected, visited, scanned, removed, depth + 1);
                    if !child_removed {
                        has_real_content = true;
                    }
                } else {
                    let fname = entry.file_name().to_string_lossy().to_string();
                    if is_ignorable_os_junk(&fname) {
                        junk_files.push(p);
                    } else {
                        has_real_content = true;
                    }
                }
            }

            if has_real_content || protected.contains(&canon) {
                return false;
            }
            for junk in junk_files {
                let _ = std::fs::remove_file(junk);
            }
            if std::fs::remove_dir(&canon).is_ok() {
                *removed += 1;
                true
            } else {
                false
            }
        }

        let mut visited: HashSet<PathBuf> = HashSet::new();
        let mut scanned_count = 0usize;
        let mut removed_count = 0usize;

        // Prune deepest roots first so nested candidates don't race parent scans.
        candidate_roots.sort_by(|a, b| {
            b.components()
                .count()
                .cmp(&a.components().count())
                .then_with(|| a.cmp(b))
        });

        for root in candidate_roots {
            if !root.is_dir() {
                continue;
            }
            prune_dir_recursive(
                &root,
                &protected_dirs,
                &mut visited,
                &mut scanned_count,
                &mut removed_count,
                0,
            );
        }

        Ok(CleanEmptyFoldersResult {
            removed_count,
            scanned_count,
        })
    }

    pub fn check_rows_drive_status(rows: &[JobRowSummary]) -> TabDriveStatus {
        crate::platform::check_paths_drive_status_iter(rows.iter().map(|r| r.source_path.as_str()))
    }

    pub fn check_tab_drive_status(&self, queue_id: &str) -> Result<TabDriveStatus, String> {
        let rows = self.scheduler.db.list_job_rows_for_queue(queue_id)?;
        Ok(Self::check_rows_drive_status(&rows))
    }

    pub fn start_queue(
        &self,
        queue_id: &str,
        reviewed_batch: Option<&str>,
        selected_job_ids: Option<Vec<String>>,
    ) -> Result<StartQueueResponse, String> {
        start_queue_in_scheduler(&self.scheduler, queue_id, reviewed_batch, selected_job_ids)
    }

    pub fn start_all_ready_queues(
        &self,
        consent_confirmed: Option<bool>,
    ) -> Result<StartQueueResponse, String> {
        start_all_ready_queues_in_scheduler(&self.scheduler, consent_confirmed)
    }

    pub fn check_close_status(&self) -> Result<bool, String> {
        if self.edit_queue_running(None) { return Ok(true); }
        check_close_status_in_scheduler(&self.scheduler)
    }

    pub fn suspended_job_count(&self) -> usize {
        suspended_job_count_in_scheduler(&self.scheduler)
    }

    pub fn suspend_job_encode(&self, job_id: &str) -> Result<bool, String> {
        suspend_job_in_scheduler(&self.scheduler, job_id)
    }

    pub fn resume_job_encode(&self, job_id: &str) -> Result<bool, String> {
        resume_job_in_scheduler(&self.scheduler, job_id)
    }

    pub fn stop_for_quit(&self) -> Result<(), String> {
        self.edit_queue_stop_for_quit()?;
        stop_all_queues_for_quit(&self.scheduler)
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
        stop_job_in_scheduler(&self.scheduler, job_id)
    }

    pub fn stop_all_queue_jobs(&self, queue_id: &str) -> Result<usize, String> {
        stop_all_queue_jobs_in_scheduler(&self.scheduler, queue_id)
    }

    pub fn get_parallel_encode_limit(&self) -> usize {
        self.scheduler.get_parallel_encode_limit()
    }

    pub fn set_parallel_encode_limit(&self, limit: usize) -> Result<usize, String> {
        self.scheduler.set_parallel_encode_limit(limit)
    }

    pub fn read_queue_recovery_settings(&self) -> Result<(bool, bool), String> {
        self.scheduler.db.read_queue_recovery()
    }

    pub fn get_queue_recovery_settings(&self) -> (bool, bool) {
        self.scheduler.get_queue_recovery_settings()
    }

    pub fn set_queue_recovery_settings(
        &self,
        auto_retry_interrupted: bool,
        auto_resume_queue: bool,
    ) -> Result<(bool, bool), String> {
        self.scheduler
            .set_queue_recovery_settings(auto_retry_interrupted, auto_resume_queue)
    }

    pub fn reorder_jobs(&self, queue_id: &str, ordered_job_ids: &[String]) -> Result<(), String> {
        self.scheduler.db.reorder_jobs(queue_id, ordered_job_ids)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn remove_pending_jobs(&self, job_ids: &[String]) -> Result<usize, String> {
        let mut removed = 0usize;
        for jid in job_ids {
            if let Some(job) = self.scheduler.db.get_job(jid)? {
                if !matches!(
                    job.status,
                    JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                ) {
                    self.scheduler.db.delete_job(jid)?;
                    removed += 1;
                }
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok(removed)
    }

    pub fn retry_jobs(&self, job_ids: &[String]) -> Result<usize, String> {
        retry_jobs_in_scheduler(&self.scheduler, job_ids)
    }

    pub fn retry_jobs_tolerant(&self, job_ids: &[String]) -> Result<usize, String> {
        retry_jobs_tolerant_in_scheduler(&self.scheduler, job_ids)
    }

    pub fn retry_job_with_preset(
        &self,
        job_id: &str,
        preset_id: &str,
        preset_kind: Option<&str>,
    ) -> Result<JobRecord, String> {
        retry_job_with_preset_in_scheduler(&self.scheduler, job_id, preset_id, preset_kind)
    }

    pub fn requeue_job_with_recipe(
        &self,
        job_id: &str,
        recipe: EncodeRecipe,
        compat_overrides: Option<CompatOverrides>,
        destination_path: Option<String>,
    ) -> Result<JobRecord, String> {
        requeue_job_with_recipe_in_scheduler(
            &self.scheduler,
            job_id,
            recipe,
            compat_overrides,
            destination_path,
        )
    }

    pub fn update_pending_job(
        &self,
        job_id: &str,
        patch: PendingJobPatch,
    ) -> Result<JobRecord, String> {
        update_pending_job_in_scheduler(&self.scheduler, job_id, patch)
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

    pub fn save_named_preset(
        &self,
        name: &str,
        recipe: &EncodeRecipe,
    ) -> Result<NamedPreset, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Preset name cannot be empty.".to_string());
        }
        let p = self.scheduler.db.save_named_preset(trimmed, recipe)?;
        self.scheduler.emit_snapshot_changed();
        Ok(p)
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
        let p = self
            .scheduler
            .db
            .save_named_preset_with_options(id, trimmed, recipe, playground_only)?;
        self.scheduler.emit_snapshot_changed();
        Ok(p)
    }

    pub fn set_named_preset_playground_only(
        &self,
        id: &str,
        playground_only: bool,
    ) -> Result<NamedPreset, String> {
        let p = self
            .scheduler
            .db
            .set_named_preset_playground_only(id, playground_only)?;
        self.scheduler.emit_snapshot_changed();
        Ok(p)
    }

    pub fn delete_named_preset(&self, id: &str) -> Result<(), String> {
        self.scheduler.db.delete_named_preset(id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn save_profile_from_queue(
        &self,
        queue_id: &str,
        name: &str,
        existing_profile_id: Option<&str>,
    ) -> Result<Profile, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Profile name cannot be empty.".to_string());
        }
        let mut q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Queue not found".to_string())?;
        let now = Utc::now().timestamp();
        let existing = existing_profile_id.and_then(|pid| {
            self.scheduler
                .db
                .list_profiles()
                .ok()
                .and_then(|list| list.into_iter().find(|p| p.id == pid))
        });

        let profile = Profile {
            id: existing
                .as_ref()
                .map(|p| p.id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: trimmed.to_string(),
            recipe: q.recipe.clone(),
            priority: q.priority,
            recursive_import: q.recursive_import,
            destination_root: q.destination_root.clone(),
            output_config: q.output_config.clone(),
            keep_awake: q.keep_awake,
            error_policy: q.error_policy,
            min_savings_enabled: q.min_savings_enabled,
            min_savings_pct: q.min_savings_pct,
            min_savings_mb: q.min_savings_mb,
            cleanup_policy: q.cleanup_policy,
            full_decode_verify: q.full_decode_verify,
            created_at: existing.as_ref().map(|p| p.created_at).unwrap_or(now),
            updated_at: now,
        };

        self.scheduler.db.save_profile(&profile)?;
        q.profile_id = Some(profile.id.clone());
        q.profile_name = Some(profile.name.clone());
        self.scheduler.db.upsert_queue(&q)?;
        self.scheduler.emit_snapshot_changed();
        Ok(profile)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<(), String> {
        self.scheduler.db.delete_profile(profile_id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn check_queue_preflight(
        &self,
        queue_id: &str,
        output_config_override: Option<OutputConfig>,
        destination_root_override: Option<String>,
    ) -> Result<QueuePreflightReport, String> {
        check_queue_preflight_in_db(
            &self.scheduler.db,
            queue_id,
            output_config_override,
            destination_root_override,
        )
    }

    pub fn get_staged_output_info(&self, job_id: &str) -> Result<StagedOutputInfo, String> {
        build_staged_output_info(&self.scheduler.db, job_id)
    }

    pub fn get_staged_output_comparison_info(&self, job_id: &str) -> Result<StagedOutputInfo, String> {
        crate::queue_ops::staged_output_info(&self.scheduler.db, job_id, false)
    }

    pub fn prepare_staged_copy_review(
        &self,
        job_id: &str,
    ) -> Result<Option<crate::queue_ops::copy_review::CopyReview>, String> {
        let mut slot = self.staged_copy_review.lock().map_err(|e| e.to_string())?;
        *slot = None;
        let Some((view, saved)) = crate::queue_ops::copy_review::prepare(&self.scheduler, job_id)? else {
            return Ok(None);
        };
        *slot = Some(saved);
        Ok(Some(view))
    }

    pub fn apply_staged_copy_review(
        &self,
        job_id: &str,
        token: &str,
        choices: Vec<crate::queue_ops::copy_review::CopyChoice>,
    ) -> Result<Vec<crate::queue_ops::copy_review::CopyActionResult>, String> {
        let saved = self.staged_copy_review.lock().map_err(|e| e.to_string())?
            .take().filter(|saved| saved.job_id == job_id)
            .ok_or("This review has expired. Open it again before applying choices.")?;
        crate::queue_ops::copy_review::apply(&self.scheduler, saved, token, choices)
    }

    pub fn resolve_staged_publish(
        &self,
        job_id: &str,
        action: &str,
        target_path: Option<&str>,
        keep_original_backup: bool,
    ) -> Result<JobRecord, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let job = execute_single_job_resolution(
            &self.scheduler,
            job_id,
            action,
            target_path,
            keep_original_backup,
        )?;
        self.scheduler.emit_snapshot_changed();
        Ok(job)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn batch_resolve_staged_publish(
        &self,
        job_ids: &[String],
        action: &str,
        target_dir: Option<&str>,
        path_template: Option<&str>,
        regex_find: Option<&str>,
        regex_replace: Option<&str>,
        keep_original_backup: bool,
    ) -> Result<BatchResolveResult, String> {
        batch_resolve_staged_publish_in_scheduler(
            &self.scheduler,
            job_ids,
            action,
            target_dir,
            path_template,
            regex_find,
            regex_replace,
            keep_original_backup,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn batch_resolve_staged_publish_with_progress(
        &self,
        job_ids: &[String],
        action: &str,
        target_dir: Option<&str>,
        path_template: Option<&str>,
        regex_find: Option<&str>,
        regex_replace: Option<&str>,
        keep_original_backup: bool,
        mut on_progress: impl FnMut(&BatchResolveProgress),
    ) -> Result<BatchResolveResult, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let mut planner = crate::queue_ops::BatchPublishDestination::new(
            &self.scheduler.db, action, target_dir, path_template, regex_find, regex_replace,
        )?;
        let total = job_ids.len();
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut results = Vec::with_capacity(total);

        for (idx, jid) in job_ids.iter().enumerate() {
            let job_opt = self.scheduler.db.get_job(jid)?;
            let current_file = job_opt
                .as_ref()
                .map(|j| {
                    Path::new(&j.source_path)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| j.source_rel_path.clone())
                })
                .unwrap_or_else(|| jid.clone());

            on_progress(&BatchResolveProgress {
                total,
                done: idx,
                succeeded,
                failed,
                current_file: current_file.clone(),
                phase: if action == "fault_tolerant_replace" {
                    "Replacing & verifying".to_string()
                } else if action == "discard_staged" {
                    "Discarding staged file".to_string()
                } else {
                    "Publishing & verifying".to_string()
                },
            });

            let computed_target = match job_opt {
                Some(job) => planner.as_mut().map(|p| p.resolve(&job)).transpose(),
                None => Err("Job not found".to_string()),
            };
            let computed_target = match computed_target {
                Ok(target) => target,
                Err(error) => {
                    failed += 1;
                    results.push(crate::queue_ops::BatchResolveItemResult {
                        job_id: jid.clone(),
                        ok: false,
                        destination_path: None,
                        error: Some(error),
                    });
                    on_progress(&BatchResolveProgress {
                        total,
                        done: idx + 1,
                        succeeded,
                        failed,
                        current_file,
                        phase: "Failed".to_string(),
                    });
                    continue;
                }
            };

            match execute_single_job_resolution(
                &self.scheduler,
                jid,
                action,
                computed_target.as_deref(),
                keep_original_backup,
            ) {
                Ok(updated_job) => {
                    succeeded += 1;
                    results.push(crate::queue_ops::BatchResolveItemResult {
                        job_id: jid.clone(),
                        ok: true,
                        destination_path: Some(updated_job.destination_path),
                        error: None,
                    });
                }
                Err(e) => {
                    failed += 1;
                    results.push(crate::queue_ops::BatchResolveItemResult {
                        job_id: jid.clone(),
                        ok: false,
                        destination_path: computed_target,
                        error: Some(e),
                    });
                }
            }
            self.scheduler.emit_snapshot_changed();
            on_progress(&BatchResolveProgress {
                total,
                done: idx + 1,
                succeeded,
                failed,
                current_file,
                phase: "Completed item".to_string(),
            });
        }

        Ok(BatchResolveResult {
            total,
            succeeded,
            failed,
            results,
        })
    }

    fn permanent_replace_scope(&self, share_key: &str) -> Result<Option<crate::models::ReplacePermanentConfirmation>, String> {
        use crate::models::ReplacePermanentConfirmation::{Permanently, Session, Share};
        use crate::platform::common::{replace_permanent_share_key, REPLACE_PERMANENT_GLOBAL_KEY};
        let db = &self.scheduler.db;
        if db.get_workspace_json::<bool>(REPLACE_PERMANENT_GLOBAL_KEY)? {
            Ok(Some(Permanently))
        } else if db.get_workspace_json::<bool>(&replace_permanent_share_key(share_key))? {
            Ok(Some(Share))
        } else if self.permanent_replace_session.load(std::sync::atomic::Ordering::Acquire) {
            Ok(Some(Session))
        } else {
            Ok(None)
        }
    }

    pub fn reset_permanent_replace_confirmations(&self) -> Result<(), String> {
        let _guard = self.scheduler.cleanup_lock.lock().map_err(|e| e.to_string())?;
        self.scheduler.db.reset_permanent_replace_confirmations()?;
        self.permanent_replace_session.store(false, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    pub fn get_replace_original_capabilities(
        &self,
        job_id: &str,
    ) -> Result<DestinationCapabilities, String> {
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| "Job not found.".to_string())?;
        let src_p = Path::new(&job.source_path);
        let mut capabilities = crate::platform::destination_capabilities(src_p)?;
        if let Some(scope) = capabilities.replace_backup.as_mut() {
            use crate::platform::common::replace_backup_preference_key;
            scope.smaller_or_equal = self.scheduler.db.get_workspace_json::<bool>(
                &replace_backup_preference_key(&scope.key, false),
            ).unwrap_or(false);
            scope.larger = self.scheduler.db.get_workspace_json::<bool>(
                &replace_backup_preference_key(&scope.key, true),
            ).unwrap_or(false);
        }
        if let Some(scope) = capabilities.replace_backup.as_mut() {
            scope.permanent_confirmation = self.permanent_replace_scope(&scope.key)?;
        }
        Ok(capabilities)
    }

    pub fn replace_original_with_completed_output(
        &self,
        job_id: &str,
        permanent_delete: bool,
    ) -> Result<JobRecord, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let (_, ffprobe_opt) = self.tool_paths();
        let job = replace_original_with_completed_output_in_db_with_options(
            &self.scheduler.db,
            job_id,
            ffprobe_opt.as_deref(),
            permanent_delete,
        )?;
        self.scheduler.emit_snapshot_changed();
        Ok(job)
    }

    pub fn replace_original_with_completed_output_options(
        &self,
        job_id: &str,
        permanent_delete: bool,
        keep_backup: bool,
    ) -> Result<JobRecord, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let (_, ffprobe_opt) = self.tool_paths();
        let job = replace_original_with_completed_output_in_db_with_backup_options(
            &self.scheduler.db,
            job_id,
            ffprobe_opt.as_deref(),
            permanent_delete,
            keep_backup,
        )?;
        self.scheduler.emit_snapshot_changed();
        Ok(job)
    }

    pub fn replace_original_with_completed_output_review(
        &self,
        job_id: &str,
        permanent_delete: bool,
        keep_backup: bool,
        review_token: Option<&str>,
    ) -> Result<JobRecord, String> {
        self.replace_original_with_verification(job_id, permanent_delete, keep_backup, review_token, |_| {})
    }

    pub fn replace_original_with_verification(
        &self,
        job_id: &str,
        permanent_delete: bool,
        keep_backup: bool,
        review_token: Option<&str>,
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<JobRecord, String> {
        self.replace_with_disposition(
            job_id, permanent_delete, keep_backup, review_token, None, verify, false,
        )
    }

    pub fn replace_original_with_backup_preference(
        &self,
        job_id: &str,
        permanent_delete: bool,
        keep_backup: bool,
        review_token: Option<&str>,
        backup_scope: Option<&crate::models::ReplaceBackupRequest>,
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<JobRecord, String> {
        self.replace_with_disposition(job_id, permanent_delete, keep_backup, review_token,
            backup_scope, verify, true)
    }

    fn replace_with_disposition(
        &self,
        job_id: &str,
        permanent_delete: bool,
        keep_backup: bool,
        review_token: Option<&str>,
        backup_scope: Option<&crate::models::ReplaceBackupRequest>,
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
        direct: bool,
    ) -> Result<JobRecord, String> {
        let tracker = crate::queue_ops::RemovalTracker::new(1, &verify);
        tracker.stage("Waiting for file cleanup…");
        let _guard = self.scheduler.cleanup_lock.lock();
        if let Some(scope) = backup_scope.filter(|scope| scope.permanent_confirmation.is_some_and(|s| s != crate::models::ReplacePermanentConfirmation::Once) && !scope.remember) {
            if self.permanent_replace_scope(&scope.key)?.is_none() {
                return Err("REPLACE_SHARE_REVIEW:The saved permanent confirmation was reset. Confirm before replacing.".into());
            }
        }
        tracker.begin_item(1);
        let (_, ffprobe_opt) = self.tool_paths();
        let job = crate::queue_ops::replace_selected_output_with_progress(
            &self.scheduler.db,
            job_id,
            ffprobe_opt.as_deref(),
            permanent_delete,
            keep_backup,
            review_token,
            Some(&tracker),
            backup_scope,
            direct,
        )?;
        if let Some(scope) = backup_scope.filter(|scope| scope.remember) {
            use crate::models::ReplacePermanentConfirmation::{Permanently, Session, Share};
            use crate::platform::common::{replace_backup_preference_key, replace_permanent_share_key, REPLACE_PERMANENT_GLOBAL_KEY};
            let key = match scope.permanent_confirmation {
                Some(crate::models::ReplacePermanentConfirmation::Once) => None,
                Some(Session) => {
                    self.permanent_replace_session.store(true, std::sync::atomic::Ordering::Release);
                    None
                }
                Some(Permanently) => Some(REPLACE_PERMANENT_GLOBAL_KEY.to_string()),
                Some(Share) => Some(replace_permanent_share_key(&scope.key)),
                None => Some(replace_backup_preference_key(&scope.key, scope.larger)),
            };
            if let Some(key) = key {
                // Do not report a successful file replacement as failed if only the preference write failed.
                if let Err(error) = self.scheduler.db.set_workspace_json(&key, &true) {
                    eprintln!("Could not save the Replace confirmation preference: {error}");
                }
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok(job)
    }

    fn run_review_batch_with_progress(
        &self,
        job_ids: &[String],
        mut on_progress: impl FnMut(&ReviewOriginalsProgress),
        verification: Option<&crate::queue_ops::RemovalTracker<'_>>,
        mut op: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<BatchJobOutcomes, String> {
        if let Some(p) = verification {
            p.stage("Waiting for file cleanup…");
        }
        let _guard = self.scheduler.cleanup_lock.lock();
        // Drop before releasing cleanup_lock, including query errors or a
        // future early-return/cancel after any per-item write.
        let mut snapshots = ReviewSnapshots {
            scheduler: &self.scheduler,
            last: std::time::Instant::now(),
            dirty: false,
        };
        let total = job_ids.len();
        let mut results = Vec::with_capacity(total);
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for (idx, jid) in job_ids.iter().enumerate() {
            if let Some(p) = verification {
                p.begin_item(idx + 1);
            }
            let Some(current_file) = self.scheduler.db.job_progress_label(jid)? else {
                failed += 1;
                results.push((jid.clone(), Err("Job record not found.".to_string())));
                on_progress(&ReviewOriginalsProgress {
                    total, done: idx + 1, succeeded, failed, current_file: String::new(),
                });
                continue;
            };
            on_progress(&ReviewOriginalsProgress {
                total,
                done: idx,
                succeeded,
                failed,
                current_file: current_file.clone(),
            });

            snapshots.dirty = true;
            let res = op(jid);
            if res.is_ok() {
                succeeded += 1;
            } else {
                failed += 1;
            }
            results.push((jid.clone(), res));
            if snapshots.last.elapsed() >= std::time::Duration::from_millis(250) {
                snapshots.flush();
            }
            on_progress(&ReviewOriginalsProgress {
                total,
                done: idx + 1,
                succeeded,
                failed,
                current_file,
            });
        }
        if let Some(p) = verification {
            p.finishing("Finishing queue updates…");
        }
        Ok(results)
    }

    pub fn trash_selected_originals(
        &self,
        job_ids: &[String],
        allow_permanent_delete: bool,
    ) -> Result<BatchJobOutcomes, String> {
        trash_selected_originals_in_scheduler(&self.scheduler, job_ids, allow_permanent_delete)
    }

    pub fn trash_selected_originals_review(
        &self,
        ids: &[String],
        allow_permanent_delete: bool,
        tokens: &HashMap<String, String>,
    ) -> Result<BatchJobOutcomes, String> {
        self.trash_selected_originals_review_with_progress(
            ids,
            allow_permanent_delete,
            Some(tokens),
            |_| {},
        )
    }

    pub fn trash_selected_originals_with_progress(
        &self,
        job_ids: &[String],
        allow_permanent_delete: bool,
        on_progress: impl FnMut(&ReviewOriginalsProgress),
    ) -> Result<BatchJobOutcomes, String> {
        self.trash_selected_originals_review_with_progress(
            job_ids,
            allow_permanent_delete,
            None,
            on_progress,
        )
    }

    pub fn trash_selected_originals_review_with_progress(
        &self,
        job_ids: &[String],
        allow_permanent_delete: bool,
        review_tokens: Option<&HashMap<String, String>>,
        on_progress: impl FnMut(&ReviewOriginalsProgress),
    ) -> Result<BatchJobOutcomes, String> {
        let (ffmpeg_opt, _) = self.tool_paths();
        self.run_review_batch_with_progress(job_ids, on_progress, None, |jid| {
            let review_token = review_tokens.and_then(|m| m.get(jid).map(String::as_str));
            crate::cleanup::execute_cleanup_for_job_with_review(
                &self.scheduler.db,
                ffmpeg_opt.as_deref(),
                jid,
                false,
                allow_permanent_delete,
                review_token,
            )
            .map(|_| "Deleted original".to_string())
        })
    }

    pub fn revert_jobs_to_original(&self, job_ids: &[String]) -> Result<BatchJobOutcomes, String> {
        revert_jobs_to_original_in_scheduler(&self.scheduler, job_ids)
    }

    pub fn revert_jobs_to_original_review(
        &self,
        ids: &[String],
        tokens: &HashMap<String, String>,
    ) -> Result<BatchJobOutcomes, String> {
        self.revert_jobs_to_original_review_with_progress(ids, Some(tokens), |_| {})
    }

    pub fn revert_jobs_to_original_with_progress(
        &self,
        job_ids: &[String],
        on_progress: impl FnMut(&ReviewOriginalsProgress),
    ) -> Result<BatchJobOutcomes, String> {
        self.revert_jobs_to_original_review_with_progress(job_ids, None, on_progress)
    }

    pub fn revert_jobs_to_original_review_with_progress(
        &self,
        job_ids: &[String],
        review_tokens: Option<&HashMap<String, String>>,
        on_progress: impl FnMut(&ReviewOriginalsProgress),
    ) -> Result<BatchJobOutcomes, String> {
        self.revert_jobs_to_original_with_verification(job_ids, review_tokens, on_progress, |_| {})
    }

    pub fn revert_jobs_to_original_with_verification(
        &self,
        job_ids: &[String],
        review_tokens: Option<&HashMap<String, String>>,
        on_progress: impl FnMut(&ReviewOriginalsProgress),
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<BatchJobOutcomes, String> {
        let tracker = crate::queue_ops::RemovalTracker::new(job_ids.len(), &verify);
        self.run_review_batch_with_progress(job_ids, on_progress, Some(&tracker), |jid| {
            let review_token = review_tokens.and_then(|m| m.get(jid).map(String::as_str));
            crate::queue_ops::revert_single_job_with_progress(
                &self.scheduler.db,
                jid,
                review_token,
                Some(&tracker),
            )
        })
    }

    pub fn delete_job_outputs(
        &self,
        job_ids: &[String],
        move_to_trash: bool,
    ) -> Result<BatchJobOutcomes, String> {
        delete_job_outputs_in_scheduler(&self.scheduler, job_ids, move_to_trash)
    }

    pub fn delete_job_outputs_review(
        &self,
        ids: &[String],
        move_to_trash: bool,
        tokens: &HashMap<String, String>,
    ) -> Result<BatchJobOutcomes, String> {
        self.delete_job_outputs_review_with_progress(ids, move_to_trash, Some(tokens), |_| {})
    }

    pub fn delete_job_outputs_review_with_progress(
        &self,
        job_ids: &[String],
        move_to_trash: bool,
        review_tokens: Option<&HashMap<String, String>>,
        on_progress: impl FnMut(&ReviewOriginalsProgress),
    ) -> Result<BatchJobOutcomes, String> {
        self.delete_job_outputs_with_verification(job_ids, move_to_trash, review_tokens, on_progress, |_| {})
    }

    pub fn delete_job_outputs_with_verification(
        &self,
        job_ids: &[String],
        move_to_trash: bool,
        review_tokens: Option<&HashMap<String, String>>,
        on_progress: impl FnMut(&ReviewOriginalsProgress),
        verify: impl Fn(&crate::queue_ops::OutputRemovalProgress) + Sync,
    ) -> Result<BatchJobOutcomes, String> {
        let tracker = crate::queue_ops::RemovalTracker::new(job_ids.len(), &verify);
        self.run_review_batch_with_progress(job_ids, on_progress, Some(&tracker), |jid| {
            let review_token = review_tokens.and_then(|m| m.get(jid).map(String::as_str));
            crate::queue_ops::delete_single_job_output_with_progress(
                &self.scheduler.db,
                jid,
                move_to_trash,
                review_token,
                Some(&tracker),
            )
        })
    }

    pub fn rename_job_source(&self, job_id: &str, new_name: &str) -> Result<JobRecord, String> {
        rename_job_source_in_scheduler(&self.scheduler, job_id, new_name)
    }

    pub fn delete_job_sources(
        &self,
        job_ids: &[String],
        move_to_trash: bool,
    ) -> Result<BatchJobOutcomes, String> {
        delete_job_sources_in_scheduler(&self.scheduler, job_ids, move_to_trash)
    }

    pub fn get_cleanup_candidates(&self, queue_id: &str) -> Result<Vec<CleanupCandidate>, String> {
        build_cleanup_candidates(&self.scheduler.db, queue_id)
    }

    pub fn get_cleanup_candidates_for_jobs(
        &self,
        queue_id: &str,
        selected_job_ids: Option<&[String]>,
    ) -> Result<Vec<CleanupCandidate>, String> {
        build_cleanup_candidates_for_jobs(&self.scheduler.db, queue_id, selected_job_ids)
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

    pub fn request_sample_preview(
        &self,
        job_id: &str,
        start_secs: Option<f64>,
    ) -> Result<SamplePreviewState, String> {
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| "Job not found".to_string())?;
        let waiting_reason = if self.scheduler.has_active_encode() {
            Some("Waiting for active encode to finish (shares encoder budget)".to_string())
        } else {
            None
        };
        let pending_state = SamplePreviewState {
            job_id: job.id.clone(),
            start_secs: start_secs.unwrap_or(0.0),
            duration_secs: 15.0,
            status: if waiting_reason.is_some() {
                "queued".to_string()
            } else {
                "encoding".to_string()
            },
            progress_pct: 0.0,
            measured_bytes: None,
            elapsed_secs: None,
            projected_bytes: None,
            projected_secs: None,
            stale: false,
            original_sample_path: None,
            encoded_sample_path: None,
            recipe_snapshot: job.recipe.clone(),
            error: None,
            waiting_reason,
        };
        if let Ok(mut st) = self.scheduler.previews.sample_state.lock() {
            *st = Some(pending_state.clone());
        }
        if let Ok(mut ps) = self.scheduler.pending_sample.lock() {
            *ps = Some(PendingSampleRequest {
                job_id: job_id.to_string(),
                start_secs,
            });
        }
        self.scheduler.wake_scheduler();
        self.scheduler.emit_snapshot_changed();
        Ok(pending_state)
    }

    pub fn get_sample_preview_state(&self) -> Option<SamplePreviewState> {
        self.scheduler
            .previews
            .sample_state
            .lock()
            .ok()
            .and_then(|s| s.clone())
    }

    pub fn get_job_comparison_availability(
        &self,
        job_id: &str,
    ) -> Result<JobComparisonAvailability, String> {
        let job = self
            .scheduler
            .db
            .get_job(job_id)?
            .ok_or_else(|| format!("Job not found: {job_id}"))?;
        let is_encoding = job.status == JobStatus::Encoding;
        let is_mock = job.source_path.starts_with("mock://");
        let source_exists = !is_mock && Path::new(&job.source_path).is_file();
        let encoded_path = job
            .staged_path
            .as_ref()
            .filter(|p| !p.is_empty() && Path::new(p).is_file())
            .cloned()
            .or_else(|| {
                if job.status == JobStatus::Completed
                    && !job.destination_path.is_empty()
                    && Path::new(&job.destination_path).is_file()
                {
                    Some(job.destination_path.clone())
                } else {
                    None
                }
            });
        let same_file = !is_encoding
            && source_exists
            && encoded_path.as_ref().is_some_and(|ep| {
                let sp = Path::new(&job.source_path);
                let ep_p = Path::new(ep);
                if sp == ep_p {
                    true
                } else {
                    match (sp.canonicalize(), ep_p.canonicalize()) {
                        (Ok(a), Ok(b)) => a == b,
                        _ => false,
                    }
                }
            });
        let original_available = source_exists && (is_encoding || !same_file);
        let encoded_available = is_encoding || encoded_path.is_some();
        let can_compare = if is_encoding {
            source_exists
        } else {
            original_available && encoded_path.is_some()
        };
        let duration_secs = job
            .probe
            .as_ref()
            .and_then(|p| p.format.duration_secs)
            .unwrap_or(0.0);
        let reason = if is_mock {
            Some("Synthetic mock video has no disk media to compare.".to_string())
        } else if !is_encoding && encoded_path.is_none() {
            Some("Encoded output is not available yet.".to_string())
        } else if !original_available {
            Some("Original video is no longer available on disk (it may have been moved to Trash or replaced).".to_string())
        } else {
            None
        };
        let job_status = serde_json::to_value(&job.status)
            .ok()
            .and_then(|v| v.as_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "unknown".to_string());
        Ok(JobComparisonAvailability {
            job_id: job.id,
            job_status,
            is_encoding,
            source_path: job.source_path,
            encoded_path,
            original_available,
            encoded_available,
            can_compare,
            duration_secs,
            reason,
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

        let _writer = crate::cache_crypto::cache_writer(&self.scheduler.db)?;
        let cache_prefs = crate::cache::checked_cache_preferences(&self.scheduler.db)?;
        let cache_posters = cache_prefs.posters;
        let encrypt = cache_prefs.encrypt_image_caches;
        let cache_dir = crate::cache::posters_dir(&self.scheduler.db);
        std::fs::create_dir_all(&cache_dir)
            .map_err(|e| format!("Failed to create poster cache directory: {e}"))?;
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
        let ext = if encrypt {
            crate::cache_crypto::ENCRYPTED_EXT
        } else {
            "jpg"
        };
        let ns = crate::preview::poster_namespace(encrypt);
        let out_path = if cache_posters {
            cache_dir.join(format!("gpui_{cache_key}.{ext}"))
        } else {
            cache_dir.join(format!("_live_frame.{ext}"))
        };
        if cache_posters
            && out_path.is_file()
            && std::fs::metadata(&out_path)
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        {
            if encrypt { crate::cache_crypto::load_cached_image(&self.scheduler.db.app_data_dir, &out_path)?; }
            let bytes = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
            crate::cache::register_cache_entry(
                &self.scheduler.db,
                &cache_key,
                ns,
                &out_path,
                Some("source"),
                Some(source_path),
                bytes,
            );
            return Ok(out_path);
        }
        let mut cmd = std::process::Command::new(&ffmpeg_bin);
        if encrypt {
            cmd.args([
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
                "scale=640:-2,format=yuvj420p",
                "-f",
                "image2pipe",
                "-vcodec",
                "mjpeg",
                "-q:v",
                "5",
                "pipe:1",
            ]);
            crate::analysis::apply_no_window(&mut cmd);
            let out = cmd
                .output()
                .map_err(|e| format!("Failed to run ffmpeg: {e}"))?;
            if !out.status.success() || out.stdout.len() < 256 {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if stderr.is_empty() {
                    "Unable to decode video frame.".to_string()
                } else {
                    stderr
                });
            }
            let bytes = crate::cache_crypto::write_cache_file_atomic(
                &self.scheduler.db.app_data_dir,
                &out_path,
                &out.stdout,
                true,
            )?;
            if cache_posters {
                crate::cache::register_cache_entry(
                    &self.scheduler.db,
                    &cache_key,
                    ns,
                    &out_path,
                    Some("source"),
                    Some(source_path),
                    bytes,
                );
            }
            return Ok(out_path);
        }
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
                ns,
                &out_path,
                Some("source"),
                Some(source_path),
                bytes,
            );
        }
        Ok(out_path)
    }

    pub fn cached_poster_path(&self, source_path: &str) -> Option<PathBuf> {
        if source_path.is_empty() || source_path.starts_with("mock://") {
            return None;
        }
        let src = Path::new(source_path);
        if crate::preview::is_image_source_path(src) && src.is_file() {
            return Some(src.to_path_buf());
        }
        crate::preview::try_get_cached_poster_offline(
            &self.scheduler.db,
            &self.scheduler.previews.preview_dir,
            None,
            src,
            None,
            None,
        )
        .map(|info| info.abs_path)
    }

    pub fn warm_poster_for_source_result(
        &self,
        source_path: &str,
        duration_secs: Option<f64>,
    ) -> Result<PathBuf, String> {
        if source_path.is_empty() || source_path.starts_with("mock://") {
            return Err("Mock media has no poster image.".to_string());
        }
        let src = Path::new(source_path);
        if crate::preview::is_image_source_path(src) && src.is_file() {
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
        let _writer = crate::cache_crypto::cache_writer(&self.scheduler.db)?;
        let cache_prefs = crate::cache::checked_cache_preferences(&self.scheduler.db)?;
        let cache_posters = cache_prefs.posters;
        let encrypt = cache_prefs.encrypt_image_caches;
        let info = crate::preview::ensure_smart_poster_cached_with_crypto(
            &ffmpeg_bin,
            &self.scheduler.previews.preview_dir,
            src,
            duration_secs,
            cache_posters,
            encrypt,
            &|| false,
        )?;
        if cache_posters {
            crate::cache::register_cache_entry(
                &self.scheduler.db,
                &info.cache_key,
                crate::preview::poster_namespace(encrypt),
                &info.abs_path,
                Some("source"),
                Some(source_path),
                info.size_bytes,
            );
        }
        Ok(info.abs_path)
    }

    pub fn warm_poster_for_source(
        &self,
        source_path: &str,
        duration_secs: Option<f64>,
    ) -> Option<PathBuf> {
        self.warm_poster_for_source_result(source_path, duration_secs)
            .ok()
    }

    pub fn extract_storyboard_frames(
        &self,
        source_path: &str,
        duration_secs: f64,
    ) -> Result<Vec<(f64, PathBuf)>, String> {
        if source_path.starts_with("mock://") {
            return Err("Mock media has no frames on disk.".to_string());
        }
        let dur = duration_secs.max(1.0);
        let mut out = Vec::with_capacity(6);
        for i in 0..6 {
            let ts = (dur * ((i as f64) + 0.5) / 6.0).min((dur - 0.1).max(0.0));
            let path = self.extract_inline_preview_frame(source_path, ts)?;
            out.push((ts, path));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forward_fixture(service: &AppService, n: usize) -> (QueueTab, Vec<JobRecord>) {
        let q = service.create_queue_tab(Some("Source".into()), Some(TabType::Encode)).unwrap();
        let jobs = (0..n).map(|position| {
            crate::app_service::build_mock_job(
                &q.id, "fixture", position, &format!("clip-{position}.mp4"),
                "h264", 64, 64, 2.0, 5000, 100, JobStatus::Completed, &q.recipe, 0,
            )
        }).collect::<Vec<_>>();
        service.scheduler.db.upsert_jobs_batch(&jobs).unwrap();
        (q, jobs)
    }

    #[test]
    fn forward_validates_the_last_item_and_commits_the_whole_selection_or_none() {
        let tmp = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(tmp.path().join("db")).unwrap();
        let (q, jobs) = forward_fixture(&svc, 203);
        let db = &svc.scheduler.db;
        let ids = jobs.iter().map(|j| j.id.clone()).collect::<Vec<_>>();
        let original_tabs = db.list_queues().unwrap().len();
        let mut stale = ids.clone();
        stale[202] = "gone".into();
        assert!(svc.forward_resources_to_tab(&q.id, None, TabType::Explore, &stale).is_err());
        assert_eq!(db.list_queues().unwrap().len(), original_tabs);

        // Inject a write failure *after* preparing and inserting the prefix.
        db.lock_conn().unwrap().execute_batch(
            "CREATE TEMP TRIGGER forward_test BEFORE INSERT ON jobs WHEN NEW.position=100
             BEGIN SELECT RAISE(ABORT, 'synthetic insert failure'); END;"
        ).unwrap();
        let error = svc.forward_resources_to_tab(&q.id, None, TabType::Explore, &ids).unwrap_err();
        assert!(error.contains("synthetic insert failure"), "{error}");
        assert_eq!(db.list_queues().unwrap().len(), original_tabs);
        assert_eq!(db.list_all_jobs().unwrap().len(), ids.len());
        assert_eq!(db.get_setting::<String>("active_queue_id").unwrap(), Some(q.id.clone()));
        db.lock_conn().unwrap().execute_batch("DROP TRIGGER forward_test").unwrap();
        let dest = svc.forward_resources_to_tab(&q.id, None, TabType::Explore, &ids).unwrap();
        let added = db.list_jobs_for_queue(&dest.id).unwrap();
        assert_eq!(added.len(), 203);
        assert_eq!(added[202].source_path, jobs[202].source_path);
        assert!(svc.forward_resources_to_tab(&dest.id, None, TabType::Repair, &ids[..1]).is_err());
        // Repeating the same transfer is idempotent.
        svc.forward_resources_to_tab(&q.id, Some(&dest.id), TabType::Explore, &ids).unwrap();
        assert_eq!(db.list_jobs_for_queue(&dest.id).unwrap().len(), ids.len());

        let canceled = AtomicBool::new(true);
        let aborted = new_default_tab("aborted".into(), "Aborted".into(), 2, TabType::Explore);
        assert!(db.commit_forward(&q, &aborted, true, &[], &[], &canceled).is_err());
        assert!(db.get_queue("aborted").unwrap().is_none());
    }

    #[test]
    fn forward_output_never_substitutes_the_original_or_the_wrong_kind_of_output() {
        let tmp = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(tmp.path().join("db")).unwrap();
        let (q, mut jobs) = forward_fixture(&svc, 2);
        let db = &svc.scheduler.db;
        for (i, j) in jobs.iter_mut().enumerate() {
            j.source_path = tmp.path().join(format!("original-{i}.mp4")).to_string_lossy().into_owned();
            j.destination_path = tmp.path().join(format!("encoded-{i}.mp4")).to_string_lossy().into_owned();
            std::fs::write(&j.source_path, b"original fixture").unwrap();
        }
        db.upsert_jobs_batch(&jobs).unwrap();
        let ids = jobs.iter().map(|j| j.id.clone()).collect::<Vec<_>>();
        let forward = |ids: &[String]| svc.forward_resources_to_tab_with_options(
            &q.id, None, None, Some(TabType::Encode), ids, true,
        );
        let before = db.list_queues().unwrap().len();
        std::fs::write(&jobs[0].destination_path, b"encoded").unwrap();
        assert!(forward(&ids).unwrap_err().contains("Output unavailable"));
        assert_eq!(db.list_queues().unwrap().len(), before);
        let recovered = tmp.path().join("partial.mp4").to_string_lossy().into_owned();
        std::fs::write(&recovered, b"partial output").unwrap();
        svc.update_tab_repair_items(|map| {
            map.insert(ids[0].clone(), TabRepairItemState {
                queue_id: q.id.clone(), job_id: ids[0].clone(), status: "partial".into(),
                diagnosis: None, report: None, error: None, output_path: Some(recovered.clone()),
                output_bytes: Some(14), preview_sheet_filename: None, updated_at: 0,
            });
        }).unwrap();
        let encoded = forward(&ids[..1]).unwrap();
        let added = db.list_jobs_for_queue(&encoded.id).unwrap().remove(0);
        assert_eq!(added.source_path, jobs[0].destination_path);
        assert_eq!(added.input_bytes, 7);
        assert_eq!(added.source_fingerprint.unwrap().size_bytes, 7);
        assert!(!added.full_decode_verified);
        svc.set_queue_tab_type(&q.id, TabType::Repair).unwrap();
        let repaired = forward(&ids[..1]).unwrap();
        let added = db.list_jobs_for_queue(&repaired.id).unwrap().remove(0);
        assert_eq!(added.source_path, recovered);
        assert_eq!(added.input_bytes, 14);
        std::fs::remove_file(&recovered).unwrap();
        assert!(forward(&ids[..1]).unwrap_err().contains("Output unavailable"));
    }

    #[test]
    fn stale_runtime_write_cannot_restore_an_older_workspace_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(tmp.path().to_path_buf()).unwrap();
        let tab = svc.create_queue_tab(Some("Shared mode race".into()), Some(TabType::Encode)).unwrap();
        // Dispatch took this clone before the navigation transaction.
        let mut delayed_queue = svc.scheduler.db.get_queue(&tab.id).unwrap().unwrap();
        let playground = svc.set_queue_tab_type(&tab.id, TabType::Playground).unwrap();
        assert_eq!(playground.tab_type, TabType::Playground);
        delayed_queue.waiting_reason = Some("Waiting for a slot".into());
        delayed_queue.is_running = true;
        svc.scheduler.db.upsert_queue(&delayed_queue).unwrap();

        let visible = svc.snapshot().unwrap().queues.into_iter().find(|q| q.id == tab.id).unwrap();
        assert_eq!(visible.tab_type, TabType::Playground, "runtime updates must not navigate");
        assert_eq!(visible.waiting_reason.as_deref(), Some("Waiting for a slot"));
        assert!(visible.is_running);
        assert_eq!(svc.set_queue_tab_type(&tab.id, TabType::Encode).unwrap().tab_type, TabType::Encode);
        assert!(svc.scheduler.db.set_queue_tab_type("missing", TabType::Playground).is_err());
    }

    #[test]
    fn update_queue_tab_preserves_db_tab_type_against_stale_clone() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let svc = AppService::new_for_test(tmp.path().to_path_buf()).expect("svc");
        let tab = svc
            .create_queue_tab(Some("My Videos".to_string()), Some(TabType::Encode))
            .expect("create tab");

        // Capture a stale clone while the tab is still in Encode mode (simulating an
        // in-flight or debounced CRF/custom-flags settings write).
        let mut stale_encode_clone = tab.clone();
        stale_encode_clone.recipe.crf = 23;

        // User switches the tab to Playground mode.
        let pg_tab = svc
            .set_queue_tab_type(&tab.id, TabType::Playground)
            .expect("switch to playground");
        assert_eq!(pg_tab.tab_type, TabType::Playground);

        // Delayed settings write arrives carrying the stale `TabType::Encode` clone.
        let after = svc
            .update_queue_tab(&stale_encode_clone)
            .expect("update_queue_tab");
        assert_eq!(
            after.tab_type,
            TabType::Playground,
            "update_queue_tab must not revert Playground mode back to Encode"
        );
        assert_eq!(after.recipe.crf, 23, "settings update should still apply");

        let reloaded = svc
            .scheduler
            .db
            .get_queue(&tab.id)
            .expect("db get_queue")
            .expect("tab exists");
        assert_eq!(reloaded.tab_type, TabType::Playground);
    }

    #[test]
    fn named_presets_support_edit_rename_conflict_and_playground_only() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let svc = AppService::new_for_test(tmp.path().to_path_buf()).expect("svc");
        let mut recipe_a = EncodeRecipe::archive_balanced_default();
        recipe_a.crf = 19;
        let mut recipe_b = EncodeRecipe::archive_balanced_default();
        recipe_b.crf = 25;

        // Create playground-only preset
        let p1 = svc
            .save_named_preset_with_options(None, "Lab HEVC 19", &recipe_a, true)
            .expect("create p1");
        assert!(p1.playground_only);
        assert_eq!(p1.recipe.crf, 19);

        // Create app-visible preset
        let p2 = svc
            .save_named_preset_with_options(None, "Daily HEVC 25", &recipe_b, false)
            .expect("create p2");
        assert!(!p2.playground_only);

        // Backward-compatible save_named_preset preserves playground_only on existing name
        let mut recipe_a2 = recipe_a.clone();
        recipe_a2.crf = 18;
        let p1_updated = svc
            .save_named_preset("Lab HEVC 19", &recipe_a2)
            .expect("update p1 compat");
        assert_eq!(p1_updated.id, p1.id);
        assert!(p1_updated.playground_only);
        assert_eq!(p1_updated.recipe.crf, 18);

        // Edit/rename by id
        let p1_renamed = svc
            .save_named_preset_with_options(Some(&p1.id), "Lab HEVC 18", &recipe_a2, true)
            .expect("rename p1");
        assert_eq!(p1_renamed.id, p1.id);
        assert_eq!(p1_renamed.name, "Lab HEVC 18");
        assert!(p1_renamed.playground_only);

        // Renaming onto an existing different preset name errors
        let conflict = svc.save_named_preset_with_options(
            Some(&p1.id),
            "daily hevc 25",
            &recipe_a2,
            true,
        );
        assert!(conflict.is_err());

        // Toggle playground_only
        let p1_shown = svc
            .set_named_preset_playground_only(&p1.id, false)
            .expect("show p1");
        assert!(!p1_shown.playground_only);

        let listed = svc.scheduler.db.list_named_presets().expect("list");
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|p| !p.playground_only));
    }
}


#[cfg(test)]
mod permanent_replace_preference_tests {
    use super::*;
    use crate::models::ReplacePermanentConfirmation::{Permanently, Session, Share};
    use crate::platform::common::{replace_backup_preference_key, replace_permanent_share_key, REPLACE_PERMANENT_GLOBAL_KEY};

    #[test]
    fn replace_permanent_confirmation_scopes_survive_only_intended_restarts_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let make = || {
            let db = crate::db::Database::open(dir.path()).unwrap();
            AppService::new(
                dir.path().to_owned(),
                std::sync::Arc::new(crate::scheduler::Scheduler::new(db.clone())),
                std::sync::Arc::new(crate::tasks::TaskManager::new(db)),
            )
        };
        let first = make();
        let db = &first.scheduler.db;
        let legacy = replace_backup_preference_key("known-share", false);
        db.set_workspace_json(&legacy, &true).unwrap();
        assert_eq!(first.permanent_replace_scope("known-share").unwrap(), None);
        first.permanent_replace_session.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(first.permanent_replace_scope("known-share").unwrap(), Some(Session));
        assert_eq!(make().permanent_replace_scope("known-share").unwrap(), None);
        db.set_workspace_json(&replace_permanent_share_key("known-share"), &true).unwrap();
        let restarted = make();
        assert_eq!(restarted.permanent_replace_scope("known-share").unwrap(), Some(Share));
        assert_eq!(restarted.permanent_replace_scope("another-share").unwrap(), None);
        db.set_workspace_json(REPLACE_PERMANENT_GLOBAL_KEY, &true).unwrap();
        assert_eq!(make().permanent_replace_scope("another-share").unwrap(), Some(Permanently));
        first.reset_permanent_replace_confirmations().unwrap();
        assert_eq!(first.permanent_replace_scope("known-share").unwrap(), None);
        assert_eq!(make().permanent_replace_scope("another-share").unwrap(), None);
        assert!(db.get_workspace_json::<bool>(&legacy).unwrap());
    }
}
