use super::organize_ai::OrganizeOpProgress;
use super::AppService;
use crate::catalog::{
    add_library_root, get_asset_detail, get_catalog_stats, list_library_roots,
    load_entries_by_file_keys, query_catalog, refresh_catalog_volumes, remove_library_root,
    scan_library_root, update_asset_metadata_fields, AssetDetail, CatalogFilter, CatalogPage,
    CatalogStats, LibraryRoot, VolumeRecord,
};
use crate::duplicates::{
    dismiss_similarity_edge, get_similario_settings, list_duplicate_groups, merge_tags_from_copies,
    run_full_duplicate_scan_with_progress_controlled, set_similario_settings, DuplicateGroup,
    DuplicateProgressCb, DuplicateScanSummary, SimilarioSettings,
};
use crate::metadata_interop::{
    export_sidecars_for_file, sync_os_tags_for_file, ConflictPolicy, MetadataSyncReport,
};
use crate::models::*;
use crate::organize::{
    add_tag_alias, assign_tags_bulk, delete_collection, evaluate_collection,
    execute_batch_plan_by_id, list_collections, list_operation_summaries, list_tags, merge_tags,
    preview_batch_move_or_copy, preview_batch_rename, save_collection, undo_operation,
    BatchOpExecResult, CollectionRecord, FileOpPreviewResult, OperationHistorySummary,
    RenameOptions, TagRecord,
};
use crate::planner::{build_track_plan, probe_file, resolve_destination_path_with_config};
use crate::platform::disk_space_for_path;
use crate::tasks::{BackgroundTaskPolicy, ResourceBudgets, TaskRecord};
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

impl AppService {
    pub fn catalog_add_root(&self, path: &str, label: Option<&str>) -> Result<LibraryRoot, String> {
        self.catalog_add_root_with_options(path, label, true, Vec::new(), false, 1)
    }

    pub fn catalog_add_root_with_options(
        &self,
        path: &str,
        label: Option<&str>,
        recursive: bool,
        exclusions: Vec<String>,
        follow_symlinks: bool,
        target_level: i32,
    ) -> Result<LibraryRoot, String> {
        add_library_root(
            &self.scheduler.db,
            Path::new(path),
            label,
            recursive,
            exclusions,
            follow_symlinks,
            target_level,
        )
    }

    pub fn catalog_list_roots(&self) -> Result<Vec<LibraryRoot>, String> {
        list_library_roots(&self.scheduler.db)
    }

    pub fn catalog_remove_root(&self, root_id: &str, remove_entries: bool) -> Result<(), String> {
        remove_library_root(&self.scheduler.db, root_id, remove_entries)
    }

    pub fn catalog_scan_root(&self, root_id: &str) -> Result<TaskRecord, String> {
        let task = self.task_manager.enqueue_task(
            "scan_library_root",
            "scan",
            vec![root_id.to_string()],
            2,
            "disk_io",
            serde_json::json!({ "root_id": root_id }),
        )?;
        let (cancel, pause) = self.task_manager.register_control_flags(&task.id);
        let db = self.scheduler.db.clone();
        let tm = self.task_manager.clone();
        let (_, ffprobe_opt) = self.tool_paths();
        let rid = root_id.to_string();
        let tid = task.id.clone();
        let attempt_gen = task.attempt_generation;
        let sched = self.scheduler.clone();
        sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        std::thread::spawn(move || {
            let Some(_permit) = tm.acquire_resource_permit("disk_io", Some(&cancel)) else {
                let _ = tm.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    "canceled",
                    0.0,
                    Some("Canceled before start"),
                    None,
                );
                sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                return;
            };
            let _ = tm.update_task_progress_for_attempt(
                &tid,
                attempt_gen,
                "running",
                5.0,
                Some("Scanning filesystem…"),
                None,
            );
            sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
            match scan_library_root(
                &db,
                &rid,
                ffprobe_opt.as_deref(),
                None,
                &cancel,
                Some(&pause),
            ) {
                Ok(rep) => {
                    let mut summary = format!(
                        "{} files ({} added, {} moved, {} removed from this root)",
                        rep.discovered_files, rep.added_files, rep.moved_or_renamed_files, rep.marked_offline
                    );
                    if rep.skipped_files > 0 && !rep.canceled {
                        summary.push_str(". Some items could not be scanned; previous entries were kept.");
                    }
                    let st = if rep.canceled {
                        "canceled"
                    } else {
                        "completed"
                    };
                    let _ = tm.update_task_progress_for_attempt(
                        &tid,
                        attempt_gen,
                        st,
                        100.0,
                        Some(&summary),
                        None,
                    );
                    sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                    sched.emit_event("catalog_changed", serde_json::json!({
                        "root_id": rid, "retired_file_keys": rep.retired_file_keys,
                        "retired_location_ids": rep.retired_location_ids
                    }));
                }
                Err(e) => {
                    let _ = tm.update_task_progress_for_attempt(
                        &tid,
                        attempt_gen,
                        "failed",
                        0.0,
                        None,
                        Some(&e),
                    );
                    sched.emit_event("task_updated", serde_json::json!({ "task_id": tid }));
                }
            }
        });
        Ok(task)
    }

    pub fn catalog_refresh_volumes(&self) -> Result<Vec<VolumeRecord>, String> {
        refresh_catalog_volumes(&self.scheduler.db)
    }

    pub fn catalog_query(&self, filter: &CatalogFilter) -> Result<CatalogPage, String> {
        query_catalog(&self.scheduler.db, filter)
    }

    pub fn catalog_get_asset_detail(&self, file_key: &str) -> Result<AssetDetail, String> {
        get_asset_detail(&self.scheduler.db, file_key)
    }

    pub fn catalog_get_stats(&self) -> Result<CatalogStats, String> {
        get_catalog_stats(&self.scheduler.db)
    }

    pub fn catalog_update_asset_metadata(
        &self,
        asset_id: &str,
        title: Option<&str>,
        description: Option<&str>,
        creator: Option<&str>,
        recorded_at: Option<&str>,
    ) -> Result<(), String> {
        update_asset_metadata_fields(
            &self.scheduler.db,
            asset_id,
            title,
            description,
            creator,
            recorded_at,
        )
    }

    pub fn list_tags(&self) -> Result<Vec<TagRecord>, String> {
        list_tags(&self.scheduler.db)
    }

    pub fn add_tag_alias(&self, tag_id: &str, alias: &str) -> Result<(), String> {
        add_tag_alias(&self.scheduler.db, tag_id, alias)
    }

    pub fn merge_tags(&self, source_tag_id: &str, target_tag_id: &str) -> Result<usize, String> {
        merge_tags(&self.scheduler.db, source_tag_id, target_tag_id)
    }

    pub fn assign_tags_bulk(&self, asset_ids: &[String], tags: &[String]) -> Result<usize, String> {
        assign_tags_bulk(&self.scheduler.db, asset_ids, tags, "manual", 1.0)
    }

    pub fn collections_list(&self) -> Result<Vec<CollectionRecord>, String> {
        list_collections(&self.scheduler.db)
    }

    pub fn collections_save(
        &self,
        id: Option<&str>,
        name: &str,
        description: Option<&str>,
        filter: &CatalogFilter,
    ) -> Result<CollectionRecord, String> {
        save_collection(&self.scheduler.db, id, name, description, filter)
    }

    pub fn collections_delete(&self, id: &str) -> Result<(), String> {
        delete_collection(&self.scheduler.db, id)
    }

    pub fn collections_evaluate(&self, id: &str) -> Result<CatalogPage, String> {
        evaluate_collection(&self.scheduler.db, id)
    }

    pub fn organize_preview_rename(
        &self,
        file_keys: &[String],
        opts: &RenameOptions,
    ) -> Result<FileOpPreviewResult, String> {
        preview_batch_rename(&self.scheduler.db, file_keys, opts)
    }

    pub fn organize_preview_move_copy(
        &self,
        file_keys: &[String],
        dest_root: &str,
        folder_template: Option<&str>,
        is_copy: bool,
    ) -> Result<FileOpPreviewResult, String> {
        preview_batch_move_or_copy(
            &self.scheduler.db,
            file_keys,
            Path::new(dest_root),
            folder_template,
            is_copy,
            None,
        )
    }

    pub fn organize_execute_batch(
        &self,
        plan_id: &str,
        summary: &str,
    ) -> Result<BatchOpExecResult, String> {
        execute_batch_plan_by_id(&self.scheduler.db, plan_id, summary)
    }

    pub fn organize_list_history(&self) -> Result<Vec<OperationHistorySummary>, String> {
        list_operation_summaries(&self.scheduler.db)
    }

    pub fn organize_undo(&self, operation_id: &str) -> Result<BatchOpExecResult, String> {
        let _guard = self.scheduler.cleanup_lock.lock().map_err(|e| e.to_string())?;
        let result = undo_operation(&self.scheduler.db, operation_id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(result)
    }

    pub fn get_similario_settings(&self) -> SimilarioSettings {
        get_similario_settings(&self.scheduler.db)
    }

    pub fn set_similario_settings(
        &self,
        settings: &SimilarioSettings,
    ) -> Result<SimilarioSettings, String> {
        set_similario_settings(&self.scheduler.db, settings)
    }

    pub fn duplicates_run_scan(
        &self,
        also_sha256: bool,
        include_perceptual: bool,
    ) -> Result<DuplicateScanSummary, String> {
        self.duplicates_run_scan_with_progress(also_sha256, include_perceptual, None, None, None)
    }

    pub fn duplicates_run_scan_with_progress(
        &self,
        also_sha256: bool,
        include_perceptual: bool,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel_override: Option<Arc<AtomicBool>>,
        pause_override: Option<Arc<AtomicBool>>,
    ) -> Result<DuplicateScanSummary, String> {
        let (ff, _) = self.tool_paths();
        let task = self.task_manager.enqueue_task(
            "duplicate_scan",
            "analysis",
            Vec::new(),
            3,
            "cpu",
            serde_json::json!({ "also_sha256": also_sha256, "include_perceptual": include_perceptual }),
        )?;
        let (cancel, pause) = self.task_manager.register_worker_controls(
            &task.id, cancel_override, pause_override,
        );
        let attempt_gen = task.attempt_generation;
        let tid = task.id.clone();
        self.scheduler
            .emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        let Some(_permit) = self
            .task_manager
            .acquire_resource_permit("cpu", Some(&cancel))
        else {
            let _ = self.task_manager.update_task_progress_for_attempt(
                &tid,
                attempt_gen,
                "canceled",
                0.0,
                Some("Canceled before start"),
                None,
            );
            self.scheduler
                .emit_event("task_updated", serde_json::json!({ "task_id": tid }));
            return Ok(DuplicateScanSummary {
                canceled: true,
                ..DuplicateScanSummary::default()
            });
        };
        let _ = self.task_manager.update_task_progress_for_attempt(
            &tid,
            attempt_gen,
            "running",
            5.0,
            Some("Scanning catalog for duplicates…"),
            None,
        );
        self.scheduler
            .emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        let prog_cb: Option<DuplicateProgressCb> = progress.as_ref().map(|p| {
            let p_cl = p.clone();
            Arc::new(
                move |phase: &str, pct: f64, done: usize, total: usize, cur: &str| {
                    if let Ok(mut g) = p_cl.lock() {
                        g.phase = phase.to_string();
                        g.done = done;
                        g.total = total;
                        g.pct = Some(pct.clamp(0.0, 100.0));
                        g.current_file = cur.to_string();
                    }
                },
            ) as DuplicateProgressCb
        });
        let res = run_full_duplicate_scan_with_progress_controlled(
            &self.scheduler.db,
            ff.as_deref(),
            also_sha256,
            include_perceptual,
            &cancel,
            Some(&pause),
            prog_cb.as_ref(),
        );
        match &res {
            Ok(sum) => {
                let (state, label) = if sum.canceled {
                    (
                        "canceled",
                        "Stopped by user (partial cache saved)".to_string(),
                    )
                } else {
                    (
                        "completed",
                        format!(
                            "{} exact group(s), {} perceptual pair(s){}",
                            sum.exact_groups_found, sum.perceptual_pairs_found,
                            if sum.reduced_coverage_buckets > 0 { " · Image comparisons sampled" } else { "" }
                        ),
                    )
                };
                let _ = self.task_manager.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    state,
                    if sum.canceled { 0.0 } else { 100.0 },
                    Some(&label),
                    None,
                );
            }
            Err(e) => {
                let _ = self.task_manager.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    "failed",
                    0.0,
                    None,
                    Some(e),
                );
            }
        }
        self.scheduler
            .emit_event("task_updated", serde_json::json!({ "task_id": tid }));
        res
    }

    pub fn duplicates_list_groups(
        &self,
        match_kind: Option<&str>,
    ) -> Result<Vec<DuplicateGroup>, String> {
        list_duplicate_groups(&self.scheduler.db, match_kind)
    }

    pub fn duplicates_dismiss_edge(&self, edge_id: &str) -> Result<(), String> {
        dismiss_similarity_edge(&self.scheduler.db, edge_id)
    }

    pub fn duplicates_merge_tags(
        &self,
        from_asset_ids: &[String],
        into_asset_id: &str,
    ) -> Result<usize, String> {
        merge_tags_from_copies(&self.scheduler.db, from_asset_ids, into_asset_id)
    }

    pub fn metadata_sync_os_tags(
        &self,
        file_keys: &[String],
        mode: &str,
    ) -> Result<Vec<MetadataSyncReport>, String> {
        let mut out = Vec::with_capacity(file_keys.len());
        for fk in file_keys {
            out.push(sync_os_tags_for_file(
                &self.scheduler.db,
                fk,
                mode,
                ConflictPolicy::Merge,
            )?);
        }
        Ok(out)
    }

    pub fn metadata_export_sidecars(&self, file_keys: &[String]) -> Result<usize, String> {
        let mut count = 0usize;
        for fk in file_keys {
            if export_sidecars_for_file(&self.scheduler.db, fk, true, true).is_ok() {
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn transcode_enqueue_from_catalog(
        &self,
        queue_id: &str,
        file_keys: &[String],
    ) -> Result<usize, String> {
        let q = self
            .scheduler
            .db
            .get_queue(queue_id)?
            .ok_or_else(|| "Target transcode queue not found.".to_string())?;
        let entries = load_entries_by_file_keys(&self.scheduler.db, file_keys)?;
        let map: HashMap<String, _> = entries
            .into_iter()
            .map(|e| (e.file_key.clone(), e))
            .collect();
        let (_, ffprobe_opt) = self.tool_paths();
        let mut reserved: HashSet<String> = self
            .scheduler
            .db
            .list_all_jobs()?
            .into_iter()
            .map(|j| j.destination_path.to_ascii_lowercase())
            .collect();
        let mut pos = self.scheduler.db.next_job_position(queue_id)?;
        let batch_id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        let mut added = 0usize;
        let mut skipped_reasons: Vec<String> = Vec::new();
        for fk in file_keys {
            let Some(entry) = map.get(fk) else {
                skipped_reasons.push(format!("{fk}: entry not found in catalog"));
                continue;
            };
            if !entry.is_online {
                skipped_reasons.push(format!("{}: file is currently offline", entry.filename));
                continue;
            }
            if entry.media_type != "video" {
                skipped_reasons.push(format!("{}: not a video file", entry.filename));
                continue;
            }
            let src_p = Path::new(&entry.path);
            let dest_root = q
                .destination_root
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    src_p
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .to_path_buf()
                });
            let rel = PathBuf::from(&entry.filename);
            let dest = match resolve_destination_path_with_config(
                src_p,
                &rel,
                &dest_root,
                &q.recipe,
                &q.output_config,
                &mut reserved,
            ) {
                Ok(d) => d,
                Err(e) => {
                    skipped_reasons.push(format!("{}: {e}", entry.filename));
                    continue;
                }
            };
            let dest_vol = dest
                .parent()
                .and_then(|p| disk_space_for_path(p).ok())
                .map(|v| v.volume_id);
            let (probe, plan, status, err_msg) = match ffprobe_opt.as_deref() {
                Some(fp) => match probe_file(fp, src_p) {
                    Ok(pr) => {
                        let pl =
                            build_track_plan(src_p, &pr, &q.recipe, &CompatOverrides::default());
                        let st = if pl.is_ready {
                            JobStatus::Listed
                        } else {
                            JobStatus::NeedsAttention
                        };
                        (Some(pr), Some(pl), st, None)
                    }
                    Err(e) => (None, None, JobStatus::NeedsAttention, Some(e)),
                },
                None => (None, None, JobStatus::Listed, None),
            };
            let source_fingerprint = match crate::capture_file_identity_with_hash_cache(
                &self.scheduler.db,
                src_p,
                None,
                None,
            ) {
                Ok(fp) => fp,
                Err(e) => {
                    skipped_reasons.push(format!("{}: {e}", entry.filename));
                    continue;
                }
            };
            let job = JobRecord {
                id: Uuid::new_v4().to_string(),
                queue_id: queue_id.to_string(),
                batch_id: batch_id.clone(),
                position: pos,
                source_path: entry.path.clone(),
                source_rel_path: entry.filename.clone(),
                source_root: Some(entry.parent_dir.clone()),
                source_fingerprint: Some(source_fingerprint),
                destination_path: dest.to_string_lossy().to_string(),
                dest_volume_id: dest_vol,
                output_mode: q.output_config.mode,
                replace_behavior: q.output_config.replace_behavior,
                staged_path: None,
                staged_bytes: None,
                recipe: q.recipe.clone(),
                compat_overrides: CompatOverrides::default(),
                status,
                status_reason: None,
                probe,
                original_probe: None,
                original_source_path: None,
                plan,
                input_bytes: entry.size_bytes,
                output_bytes: None,
                output_fingerprint: None,
                error_stage: if err_msg.is_some() {
                    Some("probe".to_string())
                } else {
                    None
                },
                error_message: err_msg,
                diagnostics: None,
                cleanup_policy: q.cleanup_policy,
                cleanup_outcome: CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: q.min_savings_enabled,
                min_savings_pct: q.min_savings_pct,
                min_savings_mb: q.min_savings_mb,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: now,
                updated_at: now,
                completed_at: None,
            };
            self.scheduler.db.upsert_job(&job)?;
            pos += 1;
            added += 1;
        }
        if added == 0 && !skipped_reasons.is_empty() {
            return Err(format!(
                "No videos were added to the queue ({} skipped: {}).",
                skipped_reasons.len(),
                skipped_reasons.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
            ));
        }
        self.scheduler.emit_snapshot_changed();
        Ok(added)
    }

    pub fn tasks_list(&self) -> Result<Vec<TaskRecord>, String> {
        self.task_manager.list_tasks()
    }

    pub fn tasks_pause(&self, task_id: &str) -> Result<(), String> {
        self.task_manager.pause_task(task_id)
    }

    pub fn tasks_resume(&self, task_id: &str) -> Result<(), String> {
        self.task_manager.resume_task(task_id)
    }

    pub fn tasks_cancel(&self, task_id: &str) -> Result<(), String> {
        self.task_manager.cancel_task(task_id)
    }

    pub fn tasks_cancel_all(&self) -> Result<usize, String> {
        self.task_manager.cancel_all_tasks()
    }

    pub fn tasks_set_priority(&self, task_id: &str, priority: i32) -> Result<(), String> {
        self.task_manager.set_task_priority(task_id, priority)
    }

    pub fn tasks_get_budgets(&self) -> Result<ResourceBudgets, String> {
        self.task_manager.get_budgets()
    }

    pub fn tasks_save_budgets(&self, budgets: ResourceBudgets) -> Result<ResourceBudgets, String> {
        self.task_manager.save_budgets(budgets)
    }

    pub fn tasks_get_policy(&self) -> Result<BackgroundTaskPolicy, String> {
        self.task_manager.get_background_policy()
    }

    pub fn tasks_save_policy(
        &self,
        policy: BackgroundTaskPolicy,
    ) -> Result<BackgroundTaskPolicy, String> {
        self.task_manager.save_background_policy(policy)
    }

    pub fn tasks_pause_all(&self) -> Result<usize, String> {
        self.task_manager.pause_all_tasks()
    }

    pub fn tasks_resume_all(&self) -> Result<usize, String> {
        self.task_manager.resume_all_tasks()
    }

    pub fn tasks_stop_category(&self, category: &str) -> Result<usize, String> {
        self.task_manager.cancel_tasks_for_group(category)
    }
}
