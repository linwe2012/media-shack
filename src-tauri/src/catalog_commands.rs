use crate::analysis::{BlackFrozenReport, CacheStats};
use crate::catalog::{
    scan_library_root, AssetDetail, CatalogFilter, CatalogPage, CatalogStats, LibraryRoot,
    VolumeRecord,
};
use crate::commands::AppState;
use crate::duplicates::{
    run_full_duplicate_scan_with_progress_controlled, DuplicateGroup, DuplicateProgressCb,
    SimilarioSettings,
};
use crate::integrity::{verify_file_integrity_with_cancel, IntegrityBatchOutcome, IntegrityCheckRecord};
use crate::intelligence::{
    download_face_models_with_progress, download_ppocrv6_models_with_progress,
    download_vision_model_with_progress, index_semantic_embeddings, label_face_group,
    run_face_grouping_for_files, run_ocr_and_watermark_analysis, semantic_media_search,
    suggest_tags_from_user_history, FaceEngineStatus, FaceGroupRecord, FaceObservationRecord,
    LlmConfig, LlmOrganizationProposal, OcrDetectionRecord, OcrEngineStatus, SemanticSearchHit,
    TagSuggestionRecord, VisionEngineStatus,
};
use crate::metadata_interop::{
    discover_exiftool, export_sidecars_for_file, import_sidecar_for_file, sync_os_tags_for_file,
    write_embedded_metadata_lossless, ConflictPolicy, MetadataSyncReport,
};
use crate::organize::{
    assign_tags_bulk, create_or_get_tag, execute_batch_file_operations, preview_batch_move_or_copy,
    remove_tags_bulk, suggest_tags, BatchOpExecResult, CollectionRecord, FileOpPreviewItem,
    FileOpPreviewResult, OperationHistorySummary, RenameOptions, TagRecord,
};
use crate::repair::{diagnose_media_file, repair_damaged_video, RepairDiagnosis, RepairResult};
use crate::tasks::{ResourceBudgets, TaskRecord};
use std::collections::HashMap;
use std::path::Path;
use tauri::{Emitter, State};

// ============================================================================
// Milestone 1: Catalog & Scanning Commands
// ============================================================================

#[tauri::command]
pub async fn catalog_add_root(
    state: State<'_, AppState>,
    path: String,
    label: Option<String>,
    recursive: Option<bool>,
    exclusions: Option<Vec<String>>,
    include_hidden: Option<bool>,
    auto_analysis_level: Option<i32>,
) -> Result<LibraryRoot, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.catalog_add_root_with_options(
            &path,
            label.as_deref(),
            recursive.unwrap_or(true),
            exclusions.unwrap_or_default(),
            include_hidden.unwrap_or(false),
            auto_analysis_level.unwrap_or(1),
        )
    })
    .await
    .map_err(|e| format!("catalog_add_root task failed: {e}"))?
}

#[tauri::command]
pub fn catalog_list_roots(state: State<'_, AppState>) -> Result<Vec<LibraryRoot>, String> {
    state.service.catalog_list_roots()
}

#[tauri::command]
pub fn catalog_remove_root(
    state: State<'_, AppState>,
    root_id: String,
    remove_entries: bool,
) -> Result<(), String> {
    state.service.catalog_remove_root(&root_id, remove_entries)
}

#[tauri::command]
pub fn catalog_scan_root(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    root_id: String,
    target_level: Option<i32>,
) -> Result<TaskRecord, String> {
    let task = state.task_manager.enqueue_task(
        "scan_library_root",
        "scan",
        vec![root_id.clone()],
        2,
        "disk_io",
        serde_json::json!({ "root_id": root_id, "target_level": target_level }),
    )?;
    let (cancel, pause) = state.task_manager.register_control_flags(&task.id);
    let db = state.scheduler.db.clone();
    let tm = state.task_manager.clone();
    let (_, ffprobe_opt) = state.service.tool_paths();
    let tid = task.id.clone();
    let attempt_gen = task.attempt_generation;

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
            let _ = app.emit("tasks_changed", ());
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
        let _ = app.emit("tasks_changed", ());
        match scan_library_root(
            &db,
            &root_id,
            ffprobe_opt.as_deref(),
            target_level,
            &cancel,
            Some(&pause),
        ) {
            Ok(rep) => {
                let speed = if rep.elapsed_ms > 0 {
                    format!(
                        "{:.1} files/s ({} added, {} moved, {} removed from this root)",
                        (rep.discovered_files as f64)
                            / ((rep.elapsed_ms as f64) / 1000.0).max(0.01),
                        rep.added_files,
                        rep.moved_or_renamed_files,
                        rep.marked_offline
                    )
                } else {
                    format!("{} files", rep.discovered_files)
                };
                let speed = if rep.skipped_files > 0 && !rep.canceled {
                    format!("{speed}. Some items could not be scanned; previous entries were kept.")
                } else {
                    speed
                };
                let state_str = if rep.canceled {
                    "canceled"
                } else {
                    "completed"
                };
                let _ = tm.update_task_progress_for_attempt(
                    &tid,
                    attempt_gen,
                    state_str,
                    100.0,
                    Some(&speed),
                    None,
                );
                let _ = app.emit("catalog_changed", rep);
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
            }
        }
        let _ = app.emit("tasks_changed", ());
    });

    Ok(task)
}

#[tauri::command]
pub async fn catalog_refresh_volumes(
    state: State<'_, AppState>,
) -> Result<Vec<VolumeRecord>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.catalog_refresh_volumes())
        .await
        .map_err(|e| format!("catalog_refresh_volumes task failed: {e}"))?
}

#[tauri::command]
pub async fn catalog_query(
    state: State<'_, AppState>,
    filter: CatalogFilter,
) -> Result<CatalogPage, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.catalog_query(&filter))
        .await
        .map_err(|e| format!("catalog_query task failed: {e}"))?
}

#[tauri::command]
pub async fn catalog_get_asset_detail(
    state: State<'_, AppState>,
    file_key: String,
) -> Result<AssetDetail, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.catalog_get_asset_detail(&file_key))
        .await
        .map_err(|e| format!("catalog_get_asset_detail task failed: {e}"))?
}

#[tauri::command]
pub async fn catalog_get_stats(state: State<'_, AppState>) -> Result<CatalogStats, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.catalog_get_stats())
        .await
        .map_err(|e| format!("catalog_get_stats task failed: {e}"))?
}

#[tauri::command]
pub fn catalog_update_asset_metadata(
    state: State<'_, AppState>,
    asset_id: String,
    title: Option<String>,
    description: Option<String>,
    creator: Option<String>,
    recorded_at: Option<String>,
) -> Result<(), String> {
    state.service.catalog_update_asset_metadata(
        &asset_id,
        title.as_deref(),
        description.as_deref(),
        creator.as_deref(),
        recorded_at.as_deref(),
    )
}

#[tauri::command]
pub async fn catalog_backup_database(
    state: State<'_, AppState>,
    dest_path: String,
) -> Result<(), String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || db.backup_database(Path::new(&dest_path)))
        .await
        .map_err(|e| format!("catalog_backup_database task failed: {e}"))?
}

// ============================================================================
// Milestone 2: Tags, Collections & Batch File Operations
// ============================================================================

#[tauri::command]
pub fn tags_list(state: State<'_, AppState>) -> Result<Vec<TagRecord>, String> {
    state.service.list_tags()
}

#[tauri::command]
pub fn tags_suggest(state: State<'_, AppState>, prefix: String) -> Result<Vec<TagRecord>, String> {
    suggest_tags(&state.scheduler.db, &prefix)
}

#[tauri::command]
pub fn tags_create(
    state: State<'_, AppState>,
    name: String,
    color: Option<String>,
) -> Result<TagRecord, String> {
    create_or_get_tag(&state.scheduler.db, &name, color.as_deref())
}

#[tauri::command]
pub fn tags_add_alias(
    state: State<'_, AppState>,
    tag_id: String,
    alias: String,
) -> Result<(), String> {
    state.service.add_tag_alias(&tag_id, &alias)
}

#[tauri::command]
pub fn tags_merge(
    state: State<'_, AppState>,
    source_tag_id: String,
    target_tag_id: String,
) -> Result<usize, String> {
    state.service.merge_tags(&source_tag_id, &target_tag_id)
}

#[tauri::command]
pub fn tags_assign_bulk(
    state: State<'_, AppState>,
    asset_ids: Vec<String>,
    tag_names: Vec<String>,
    source: Option<String>,
    confidence: Option<f64>,
) -> Result<usize, String> {
    if source.is_none() && confidence.is_none() {
        return state.service.assign_tags_bulk(&asset_ids, &tag_names);
    }
    assign_tags_bulk(
        &state.scheduler.db,
        &asset_ids,
        &tag_names,
        source.as_deref().unwrap_or("manual"),
        confidence.unwrap_or(1.0),
    )
}

#[tauri::command]
pub fn tags_remove_bulk(
    state: State<'_, AppState>,
    asset_ids: Vec<String>,
    tag_ids: Vec<String>,
    mark_rejected: Option<bool>,
) -> Result<usize, String> {
    remove_tags_bulk(
        &state.scheduler.db,
        &asset_ids,
        &tag_ids,
        mark_rejected.unwrap_or(false),
    )
}

#[tauri::command]
pub fn collections_list(state: State<'_, AppState>) -> Result<Vec<CollectionRecord>, String> {
    state.service.collections_list()
}

#[tauri::command]
pub fn collections_save(
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    description: Option<String>,
    filter: CatalogFilter,
) -> Result<CollectionRecord, String> {
    state
        .service
        .collections_save(id.as_deref(), &name, description.as_deref(), &filter)
}

#[tauri::command]
pub fn collections_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.service.collections_delete(&id)
}

#[tauri::command]
pub fn collections_evaluate(state: State<'_, AppState>, id: String) -> Result<CatalogPage, String> {
    state.service.collections_evaluate(&id)
}

#[tauri::command]
pub async fn organize_preview_rename(
    state: State<'_, AppState>,
    file_keys: Vec<String>,
    options: RenameOptions,
) -> Result<FileOpPreviewResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.organize_preview_rename(&file_keys, &options))
        .await
        .map_err(|e| format!("organize_preview_rename task failed: {e}"))?
}

#[tauri::command]
pub async fn organize_preview_move_copy(
    state: State<'_, AppState>,
    file_keys: Vec<String>,
    dest_root: String,
    folder_template: Option<String>,
    is_copy: bool,
    multi_value_policy: Option<String>,
) -> Result<FileOpPreviewResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        if multi_value_policy.is_none() {
            svc.organize_preview_move_copy(
                &file_keys,
                &dest_root,
                folder_template.as_deref(),
                is_copy,
            )
        } else {
            preview_batch_move_or_copy(
                &svc.scheduler.db,
                &file_keys,
                Path::new(&dest_root),
                folder_template.as_deref(),
                is_copy,
                multi_value_policy.as_deref(),
            )
        }
    })
    .await
    .map_err(|e| format!("organize_preview_move_copy task failed: {e}"))?
}

#[tauri::command]
pub async fn organize_execute_batch(
    state: State<'_, AppState>,
    items: Option<Vec<FileOpPreviewItem>>,
    summary: String,
    plan_id: Option<String>,
) -> Result<BatchOpExecResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = svc.scheduler.cleanup_lock.lock();
        let res = if let Some(pid) = plan_id.filter(|s| !s.trim().is_empty()) {
            svc.organize_execute_batch(&pid, &summary)?
        } else {
            let list = items.unwrap_or_default();
            execute_batch_file_operations(&svc.scheduler.db, &list, &summary)?
        };
        svc.scheduler.emit_snapshot_changed();
        Ok(res)
    })
    .await
    .map_err(|e| format!("organize_execute_batch task failed: {e}"))?
}

#[tauri::command]
pub async fn organize_list_history(
    state: State<'_, AppState>,
) -> Result<Vec<OperationHistorySummary>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.organize_list_history())
        .await
        .map_err(|e| format!("organize_list_history task failed: {e}"))?
}

#[tauri::command]
pub async fn organize_undo(
    state: State<'_, AppState>,
    operation_id: String,
) -> Result<BatchOpExecResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.organize_undo(&operation_id))
        .await
        .map_err(|e| format!("organize_undo task failed: {e}"))?
}

// ============================================================================
// Milestone 3: Duplicate & Similarity Detection
// ============================================================================

#[tauri::command]
pub fn duplicates_run_scan(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    also_sha256: Option<bool>,
    include_perceptual: Option<bool>,
    min_similarity_pct: Option<f64>,
) -> Result<TaskRecord, String> {
    if let Some(pct) = min_similarity_pct {
        let _ = crate::duplicates::set_perceptual_match_threshold(&state.scheduler.db, pct);
    }
    let task = state.task_manager.enqueue_task(
        "duplicate_similarity_scan",
        "duplicates",
        Vec::new(),
        3,
        "cpu",
        serde_json::json!({
            "also_sha256": also_sha256.unwrap_or(false),
            "include_perceptual": include_perceptual.unwrap_or(true),
            "min_similarity_pct": min_similarity_pct.unwrap_or(crate::duplicates::DEFAULT_PERCEPTUAL_MATCH_PCT)
        }),
    )?;
    let (cancel, pause) = state.task_manager.register_control_flags(&task.id);
    let db = state.scheduler.db.clone();
    let tm = state.task_manager.clone();
    let (ffmpeg_opt, _) = state.service.tool_paths();
    let tid = task.id.clone();
    let tgen = task.attempt_generation;
    let sha = also_sha256.unwrap_or(false);
    let perc = include_perceptual.unwrap_or(true);

    std::thread::spawn(move || {
        let _permit = tm.acquire_resource_permit("cpu", Some(&cancel));
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = tm.update_task_progress_for_attempt(
                &tid,
                tgen,
                "canceled",
                0.0,
                Some("Canceled"),
                None,
            );
            let _ = app.emit(
                "catalog_dup_progress",
                serde_json::json!({
                    "task_id": tid,
                    "state": "canceled",
                    "pct": 0.0,
                    "phase": "Canceled",
                    "done": 0,
                    "total": 0,
                    "current_file": "",
                    "label": "Duplicate scan canceled"
                }),
            );
            let _ = app.emit("tasks_changed", ());
            return;
        }
        let _ = tm.update_task_progress_for_attempt(
            &tid,
            tgen,
            "running",
            2.0,
            Some("Starting duplicate scan…"),
            None,
        );
        let _ = app.emit(
            "catalog_dup_progress",
            serde_json::json!({
                "task_id": tid,
                "state": "running",
                "pct": 2.0,
                "phase": "Starting",
                "done": 0,
                "total": 0,
                "current_file": "",
                "label": "Starting duplicate scan…"
            }),
        );
        let _ = app.emit("tasks_changed", ());

        let app_ev = app.clone();
        let tm_ev = tm.clone();
        let tid_ev = tid.clone();
        let last_emit = std::sync::Arc::new(std::sync::Mutex::new(
            std::time::Instant::now() - std::time::Duration::from_secs(1),
        ));
        let cb: DuplicateProgressCb =
            std::sync::Arc::new(move |phase, pct, done, total, current_file| {
                let mut should_emit = done == 0 || (total > 0 && done >= total);
                if !should_emit {
                    if let Ok(mut last) = last_emit.lock() {
                        if last.elapsed() >= std::time::Duration::from_millis(160) {
                            *last = std::time::Instant::now();
                            should_emit = true;
                        }
                    }
                }
                if !should_emit {
                    return;
                }
                let lbl = if total > 0 {
                    format!("{phase}: {done}/{total}")
                } else {
                    phase.to_string()
                };
                if tm_ev
                    .update_task_progress_for_attempt(
                        &tid_ev,
                        tgen,
                        "running",
                        pct,
                        Some(&lbl),
                        None,
                    )
                    .unwrap_or(false)
                {
                    let _ = app_ev.emit(
                        "catalog_dup_progress",
                        serde_json::json!({
                            "task_id": tid_ev,
                            "state": "running",
                            "pct": pct,
                            "phase": phase,
                            "done": done,
                            "total": total,
                            "current_file": current_file,
                            "label": lbl
                        }),
                    );
                    let _ = app_ev.emit("tasks_changed", ());
                }
            });

        match run_full_duplicate_scan_with_progress_controlled(
            &db,
            ffmpeg_opt.as_deref(),
            sha,
            perc,
            &cancel,
            Some(&pause),
            Some(&cb),
        ) {
            Ok(sum) if sum.canceled || cancel.load(std::sync::atomic::Ordering::Relaxed) => {
                let _ = tm.update_task_progress_for_attempt(
                    &tid,
                    tgen,
                    "canceled",
                    0.0,
                    Some("Canceled by user"),
                    None,
                );
                let _ = app.emit(
                    "catalog_dup_progress",
                    serde_json::json!({
                        "task_id": tid,
                        "state": "canceled",
                        "pct": 0.0,
                        "phase": "Canceled",
                        "done": 0,
                        "total": 0,
                        "current_file": "",
                        "label": "Duplicate scan canceled"
                    }),
                );
            }
            Ok(sum) => {
                let mb_s = if sum.elapsed_ms > 0 {
                    ((sum.bytes_hashed as f64) / (1024.0 * 1024.0))
                        / ((sum.elapsed_ms as f64) / 1000.0).max(0.01)
                } else {
                    0.0
                };
                let label = if sum.reduced_coverage_buckets > 0 {
                    format!(
                        "{:.1} MB/s · {} exact, {} equiv, {} perc, {} partial (image comparisons sampled)",
                        mb_s,
                        sum.exact_groups_found,
                        sum.equivalent_pairs_found,
                        sum.perceptual_pairs_found,
                        sum.partial_overlaps_found
                    )
                } else {
                    format!(
                        "{:.1} MB/s · {} exact, {} equiv, {} perc, {} partial",
                        mb_s,
                        sum.exact_groups_found,
                        sum.equivalent_pairs_found,
                        sum.perceptual_pairs_found,
                        sum.partial_overlaps_found
                    )
                };
                if tm
                    .update_task_progress_for_attempt(
                        &tid,
                        tgen,
                        "completed",
                        100.0,
                        Some(&label),
                        None,
                    )
                    .unwrap_or(false)
                {
                    let _ = app.emit(
                        "catalog_dup_progress",
                        serde_json::json!({
                            "task_id": tid,
                            "state": "completed",
                            "pct": 100.0,
                            "phase": "Completed",
                            "reduced_coverage_buckets": sum.reduced_coverage_buckets,
                            "done": 1,
                            "total": 1,
                            "current_file": "",
                            "label": label
                        }),
                    );
                    let _ = app.emit("duplicates_changed", sum);
                }
            }
            Err(e) => {
                if tm
                    .update_task_progress_for_attempt(&tid, tgen, "failed", 0.0, None, Some(&e))
                    .unwrap_or(false)
                {
                    let _ = app.emit(
                        "catalog_dup_progress",
                        serde_json::json!({
                            "task_id": tid,
                            "state": "failed",
                            "pct": 0.0,
                            "phase": "Failed",
                            "done": 0,
                            "total": 0,
                            "current_file": "",
                            "label": e
                        }),
                    );
                }
            }
        }
        let _ = app.emit("tasks_changed", ());
    });
    Ok(task)
}

#[tauri::command]
pub async fn duplicates_list_groups(
    state: State<'_, AppState>,
    match_kind: Option<String>,
) -> Result<Vec<DuplicateGroup>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.duplicates_list_groups(match_kind.as_deref()))
        .await
        .map_err(|e| format!("duplicates_list_groups task failed: {e}"))?
}

#[tauri::command]
pub async fn duplicate_comparison_frame(
    state: State<'_, AppState>,
    target: media_shack_core::app_service::duplicate_frames::DuplicateFrameTarget,
    timestamp_secs: f64,
) -> Result<tauri::ipc::Response, String> {
    let svc = state.service.clone();
    let bytes = tokio::task::spawn_blocking(move || svc.duplicate_comparison_frame(&target, timestamp_secs))
        .await.map_err(|e| format!("Comparison could not finish: {e}"))??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn duplicates_dismiss_edge(state: State<'_, AppState>, edge_id: String) -> Result<(), String> {
    state.service.duplicates_dismiss_edge(&edge_id)
}

#[tauri::command]
pub fn duplicates_merge_tags(
    state: State<'_, AppState>,
    from_asset_ids: Vec<String>,
    into_asset_id: String,
) -> Result<usize, String> {
    state
        .service
        .duplicates_merge_tags(&from_asset_ids, &into_asset_id)
}

pub type TrashCopyResult = Vec<(String, Result<String, String>)>;

#[tauri::command]
pub async fn duplicates_trash_copies(
    state: State<'_, AppState>,
    file_keys: Vec<String>,
) -> Result<TrashCopyResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        let plan = svc.preview_tab_trash(
            None,
            &file_keys,
            crate::models::RemovalReason::LibraryDuplicateCopy,
        )?;
        if !plan.trash_supported && plan.eligible_count == 0 {
            if let Some(err) = plan.trash_support_error {
                return Err(err);
            }
        }
        let res = svc.execute_tab_trash_plan(&plan.plan_id)?;
        Ok(res
            .outcomes
            .into_iter()
            .map(|o| {
                if o.moved {
                    (o.item_id, Ok("Moved to Trash".to_string()))
                } else {
                    (
                        o.item_id,
                        Err(o.error.unwrap_or_else(|| "Trash failed".to_string())),
                    )
                }
            })
            .collect())
    })
    .await
    .map_err(|e| format!("duplicates_trash_copies task failed: {e}"))?
}

// ============================================================================
// Milestone 4: OS, ExifTool & Sidecar Metadata Interoperability
// ============================================================================

#[tauri::command]
pub async fn metadata_sync_os_tags(
    state: State<'_, AppState>,
    file_key: String,
    direction: String,
    policy: Option<ConflictPolicy>,
) -> Result<MetadataSyncReport, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        sync_os_tags_for_file(
            &db,
            &file_key,
            &direction,
            policy.unwrap_or(ConflictPolicy::Manual),
        )
    })
    .await
    .map_err(|e| format!("metadata_sync_os_tags task failed: {e}"))?
}

#[tauri::command]
pub async fn metadata_write_embedded(
    state: State<'_, AppState>,
    file_key: String,
    tags: Vec<String>,
    title: Option<String>,
    creator: Option<String>,
) -> Result<String, String> {
    let (ffmpeg_opt, _) = state.service.tool_paths();
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let et_setting: Option<String> = db.get_setting("exiftool_path").ok().flatten();
        let et = discover_exiftool(et_setting.as_deref());
        write_embedded_metadata_lossless(
            &db,
            et.as_deref(),
            ffmpeg_opt.as_deref(),
            &file_key,
            &tags,
            title.as_deref(),
            creator.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("metadata_write_embedded task failed: {e}"))?
}

#[tauri::command]
pub async fn metadata_export_sidecars(
    state: State<'_, AppState>,
    file_key: String,
    write_json: bool,
    write_xmp: bool,
) -> Result<Vec<String>, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        export_sidecars_for_file(&db, &file_key, write_json, write_xmp)
    })
    .await
    .map_err(|e| format!("metadata_export_sidecars task failed: {e}"))?
}

#[tauri::command]
pub async fn metadata_import_sidecar(
    state: State<'_, AppState>,
    file_key: String,
    policy: Option<ConflictPolicy>,
) -> Result<MetadataSyncReport, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        import_sidecar_for_file(&db, &file_key, policy.unwrap_or(ConflictPolicy::Manual))
    })
    .await
    .map_err(|e| format!("metadata_import_sidecar task failed: {e}"))?
}

#[tauri::command]
pub fn metadata_check_tools(
    state: State<'_, AppState>,
) -> Result<crate::tools::OptionalToolsInfo, String> {
    Ok(state.service.detect_optional_tools())
}

// ============================================================================
// Milestone 5: Integrity, Repair, Transcode Integration & Shared Tasks
// ============================================================================

#[tauri::command]
pub async fn integrity_verify_files(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    file_keys: Vec<String>,
    full_decode: bool,
) -> Result<TaskRecord, String> {
    if file_keys.is_empty() { return Err("Select at least one file to verify.".into()); }
    let (ffmpeg_opt, ffprobe_opt) = state.service.tool_paths();
    let (task, created) = state.task_manager.enqueue_task_or_get(
        "integrity_verification",
        "integrity",
        file_keys.clone(),
        4,
        "disk_io",
        serde_json::json!({ "full_decode": full_decode }),
    )?;
    if !created {
        let _ = app.emit("tasks_changed", ());
        return Ok(task);
    }
    let (cancel, pause) = state.task_manager.register_control_flags(&task.id);
    let db = state.scheduler.db.clone();
    let tm = state.task_manager.clone();
    let sched = state.scheduler.clone();
    let tid = task.id.clone();
    let generation = task.attempt_generation;

    let _ = app.emit("tasks_changed", ());
    let worker_app = app.clone();
    tokio::task::spawn_blocking(move || {
        let total = file_keys.len().max(1);
        let mut result = IntegrityBatchOutcome::default();
        let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let _ = tm.update_task_progress_for_attempt(&tid, generation, "running", 0.0, Some("Starting integrity check"), None);
        let _ = worker_app.emit("tasks_changed", ());
        for (i, fk) in file_keys.iter().enumerate() {
            tm.wait_for_budget_or_pause(&sched, Some(&pause), Some(&cancel));
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = tm.update_task_progress_for_attempt(
                    &tid,
                    generation,
                    "canceled",
                    (i as f64 / total as f64) * 100.0,
                    None,
                    None,
                );
                let _ = worker_app.emit("tasks_changed", ());
                return;
            }
            match verify_file_integrity_with_cancel(
                &db,
                ffmpeg_opt.as_deref(),
                ffprobe_opt.as_deref(),
                fk,
                full_decode,
                None,
                None,
                Some(&cancel),
            ) {
                Ok(rec) => result.observe(Ok(&rec.status)),
                Err(err) => result.observe(Err(&err)),
            }
            let _ = tm.update_task_progress_for_attempt(
                &tid,
                generation,
                "running",
                ((i + 1) as f64 / total as f64) * 100.0,
                Some(&format!("{}/{} checked", i + 1, total)),
                None,
            );
            if last_emit.elapsed() >= std::time::Duration::from_millis(500) || i + 1 == total {
                last_emit = std::time::Instant::now();
                let _ = worker_app.emit("tasks_changed", ());
            }
        }
        let (terminal_state, summary) = result.result();
        let recorded = tm.update_task_progress_for_attempt(
            &tid,
            generation,
            terminal_state,
            100.0,
            Some(&summary),
            (terminal_state != "completed").then_some(summary.as_str()),
        );
        let _ = worker_app.emit("tasks_changed", ());
        // Stop or a newer attempt owns this row. Never announce a late
        // success, including from a final uninterruptible inference call.
        if recorded != Ok(true) { return; }
        let _ = worker_app.emit("background_task_finished", serde_json::json!({
            "task_id": tid,
            "task_type": "integrity_verification",
            "state": terminal_state,
            "succeeded": result.valid,
            "failed": result.errors + result.flagged,
            "message": summary
        }));
    });
    Ok(task)
}

#[tauri::command]
pub async fn integrity_export_manifest(
    state: State<'_, AppState>,
    dest_path: String,
    format: String,
    file_keys: Option<Vec<String>>,
) -> Result<usize, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.export_checksum_manifest(&dest_path, &format, file_keys.as_deref())
    })
    .await
    .map_err(|e| format!("integrity_export_manifest task failed: {e}"))?
}

#[tauri::command]
pub fn integrity_list_history(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<IntegrityCheckRecord>, String> {
    state.service.list_integrity_history(limit.unwrap_or(100))
}

#[tauri::command]
pub async fn integrity_create_par2(
    state: State<'_, AppState>,
    target_path: String,
    redundancy_pct: Option<u32>,
) -> Result<String, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.create_par2_parity(&target_path, redundancy_pct.unwrap_or(10))
    })
    .await
    .map_err(|e| format!("integrity_create_par2 task failed: {e}"))?
}

#[tauri::command]
pub async fn repair_diagnose(
    state: State<'_, AppState>,
    path: String,
    file_key: Option<String>,
) -> Result<RepairDiagnosis, String> {
    let (ffmpeg_opt, ffprobe_opt) = state.service.tool_paths();
    let ff = ffmpeg_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
    let fp = ffprobe_opt.ok_or_else(|| "FFprobe not configured.".to_string())?;
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        diagnose_media_file(&db, &ff, &fp, Path::new(&path), file_key.as_deref())
    })
    .await
    .map_err(|e| format!("repair_diagnose task failed: {e}"))?
}

#[tauri::command]
pub async fn repair_execute(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    damaged_path: String,
    reference_path: Option<String>,
    output_dir: Option<String>,
    source_file_key: Option<String>,
) -> Result<RepairResult, String> {
    let (ffmpeg_opt, ffprobe_opt) = state.service.tool_paths();
    let ff = ffmpeg_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
    let fp = ffprobe_opt.ok_or_else(|| "FFprobe not configured.".to_string())?;
    let task = state.task_manager.enqueue_task(
        "video_repair",
        "repair",
        source_file_key.clone().into_iter().collect(),
        2,
        "ffmpeg",
        serde_json::json!({ "damaged_path": damaged_path }),
    )?;
    let (cancel, pause) = state.task_manager.register_control_flags(&task.id);
    let db = state.scheduler.db.clone();
    let tm = state.task_manager.clone();
    let sched = state.scheduler.clone();
    let tid = task.id.clone();

    let _ = app.emit("tasks_changed", ());
    tokio::task::spawn_blocking(move || {
        loop {
            tm.wait_for_budget_or_pause(&sched, Some(&pause), Some(&cancel));
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = app.emit("tasks_changed", ());
                return Err("Video repair canceled before launch.".to_string());
            }
            if tm.begin_single_repair(&tid, task.attempt_generation)? { break; }
        }
        let _ = app.emit("tasks_changed", ());
        let res = repair_damaged_video(
            &db,
            &ff,
            &fp,
            Path::new(&damaged_path),
            reference_path.as_deref().map(Path::new),
            output_dir.as_deref().map(Path::new),
            source_file_key.as_deref(),
        );
        match &res {
            Ok(r) => {
                let _ =
                    tm.update_task_progress(&tid, "completed", 100.0, Some(&r.strategy_used), None);
            }
            Err(e) => {
                let _ = tm.update_task_progress(&tid, "failed", 0.0, None, Some(e));
            }
        }
        let _ = app.emit("tasks_changed", ());
        res
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn transcode_enqueue_from_catalog(
    state: State<'_, AppState>,
    queue_id: String,
    file_keys: Vec<String>,
) -> Result<usize, String> {
    state
        .service
        .transcode_enqueue_from_catalog(&queue_id, &file_keys)
}

#[tauri::command]
pub fn tasks_list(state: State<'_, AppState>) -> Result<Vec<TaskRecord>, String> {
    state.service.tasks_list()
}

#[tauri::command]
pub fn tasks_pause(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state.service.tasks_pause(&task_id)
}

#[tauri::command]
pub fn tasks_resume(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state.service.tasks_resume(&task_id)
}

#[tauri::command]
pub fn tasks_cancel(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state.service.tasks_cancel(&task_id)
}

#[tauri::command]
pub fn tasks_cancel_all(state: State<'_, AppState>) -> Result<usize, String> {
    state.service.tasks_cancel_all()
}

#[tauri::command]
pub fn tasks_set_priority(
    state: State<'_, AppState>,
    task_id: String,
    priority: i32,
) -> Result<(), String> {
    state.service.tasks_set_priority(&task_id, priority)
}

#[tauri::command]
pub fn tasks_get_budgets(state: State<'_, AppState>) -> Result<ResourceBudgets, String> {
    state.service.tasks_get_budgets()
}

#[tauri::command]
pub fn tasks_save_budgets(
    state: State<'_, AppState>,
    budgets: ResourceBudgets,
) -> Result<ResourceBudgets, String> {
    state.service.tasks_save_budgets(budgets)
}

#[tauri::command]
pub fn tasks_get_policy(
    state: State<'_, AppState>,
) -> Result<crate::tasks::BackgroundTaskPolicy, String> {
    state.service.tasks_get_policy()
}

#[tauri::command]
pub fn tasks_save_policy(
    state: State<'_, AppState>,
    policy: crate::tasks::BackgroundTaskPolicy,
) -> Result<crate::tasks::BackgroundTaskPolicy, String> {
    if !policy.previews_enabled {
        let _ = crate::commands::stop_tab_poster_warm();
    }
    state.service.tasks_save_policy(policy)
}

#[tauri::command]
pub fn tasks_pause_all(state: State<'_, AppState>) -> Result<usize, String> {
    state.service.tasks_pause_all()
}

#[tauri::command]
pub fn tasks_resume_all(state: State<'_, AppState>) -> Result<usize, String> {
    state.service.tasks_resume_all()
}

#[tauri::command]
pub fn tasks_stop_category(
    state: State<'_, AppState>,
    category: String,
) -> Result<usize, String> {
    if category == "previews" {
        let _ = crate::commands::stop_tab_poster_warm();
        return Ok(1);
    }
    state.service.tasks_stop_category(&category)
}

#[tauri::command]
pub fn cache_get_stats(state: State<'_, AppState>) -> Result<CacheStats, String> {
    state.service.cache_get_stats()
}

#[tauri::command]
pub fn cache_evict(state: State<'_, AppState>, max_bytes: u64) -> Result<u64, String> {
    state.service.cache_evict(max_bytes)
}

#[tauri::command]
pub fn cache_clear(state: State<'_, AppState>) -> Result<u64, String> {
    state.service.cache_clear()
}

#[tauri::command]
pub async fn cache_get_overview(
    state: State<'_, AppState>,
) -> Result<crate::cache::CacheOverview, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.get_cache_overview())
        .await
        .map_err(|e| format!("cache_get_overview task failed: {e}"))?
}

#[tauri::command]
pub async fn cache_set_encryption(
    state: State<'_, AppState>,
    encrypt: bool,
) -> Result<crate::cache::CachePreferences, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.set_cache_encryption(encrypt))
        .await
        .map_err(|e| format!("Could not schedule preview encryption: {e}"))?
}

#[tauri::command]
pub async fn cache_save_preferences(
    state: State<'_, AppState>,
    preferences: crate::cache::CachePreferences,
) -> Result<crate::cache::CacheOverview, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.save_cache_preferences(&preferences))
        .await
        .map_err(|e| format!("Could not save cache preferences: {e}"))?
}

#[tauri::command]
pub async fn cache_clear_category(
    state: State<'_, AppState>,
    category_id: String,
) -> Result<crate::cache::CacheClearResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.clear_cache_category(&category_id))
        .await
        .map_err(|e| format!("cache_clear_category task failed: {e}"))?
}

#[tauri::command]
pub async fn cache_clear_all(
    state: State<'_, AppState>,
) -> Result<crate::cache::CacheClearResult, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.clear_all_caches())
        .await
        .map_err(|e| format!("cache_clear_all task failed: {e}"))?
}

// ============================================================================
// Milestones 6 & 7: OCR, Watermarks, Semantic Search, Faces & Local LLM
// ============================================================================

#[tauri::command]
pub async fn ocr_analyze_files(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    file_keys: Vec<String>,
) -> Result<TaskRecord, String> {
    let (ffmpeg_opt, _) = state.service.tool_paths();
    let ff = ffmpeg_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
    let (task, created) = state.task_manager.enqueue_task_or_get(
        "ocr_watermark_analysis",
        "ocr",
        file_keys.clone(),
        5,
        "cpu",
        serde_json::json!({ "count": file_keys.len() }),
    )?;
    if !created {
        let _ = app.emit("tasks_changed", ());
        return Ok(task);
    }
    let (cancel, pause) = state.task_manager.register_control_flags(&task.id);
    let db = state.scheduler.db.clone();
    let tm = state.task_manager.clone();
    let sched = state.scheduler.clone();
    let tid = task.id.clone();
    let generation = task.attempt_generation;

    let _ = app.emit("tasks_changed", ());
    let worker_app = app.clone();
    tokio::task::spawn_blocking(move || {
        let total = file_keys.len().max(1);
        let mut all = Vec::new();
        let mut failures = Vec::new();
        let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let _ = tm.update_task_progress_for_attempt(&tid, generation, "running", 0.0, Some("Starting OCR"), None);
        let _ = worker_app.emit("tasks_changed", ());
        for (i, fk) in file_keys.iter().enumerate() {
            tm.wait_for_budget_or_pause(&sched, Some(&pause), Some(&cancel));
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = tm.update_task_progress_for_attempt(
                    &tid,
                    generation,
                    "canceled",
                    (i as f64 / total as f64) * 100.0,
                    None,
                    None,
                );
                let _ = worker_app.emit("tasks_changed", ());
                return;
            }
            match run_ocr_and_watermark_analysis(&db, &ff, fk) {
                Ok(mut dets) => all.append(&mut dets),
                Err(err) => failures.push(format!("{fk}: {err}")),
            }
            let _ = tm.update_task_progress_for_attempt(
                &tid,
                generation,
                "running",
                ((i + 1) as f64 / total as f64) * 100.0,
                Some(&format!("{}/{} OCR", i + 1, total)),
                None,
            );
            if last_emit.elapsed() >= std::time::Duration::from_millis(500) || i + 1 == total {
                last_emit = std::time::Instant::now();
                let _ = worker_app.emit("tasks_changed", ());
            }
        }
        let succeeded_cnt = file_keys.len().saturating_sub(failures.len());
        let terminal_state = if !failures.is_empty() && succeeded_cnt == 0 {
            "failed"
        } else if !failures.is_empty() {
            "partial"
        } else {
            "completed"
        };
        let summary_err = if failures.is_empty() {
            None
        } else {
            Some(format!(
                "{succeeded_cnt} analyzed ({} detections), {} failed (first: {})",
                all.len(),
                failures.len(),
                failures[0]
            ))
        };
        let recorded = tm.update_task_progress_for_attempt(
            &tid,
            generation,
            terminal_state,
            100.0,
            Some(&format!("{} detections, {} failed", all.len(), failures.len())),
            summary_err.as_deref(),
        );
        let _ = worker_app.emit("tasks_changed", ());
        // Stop or a newer attempt owns this row. Never announce a late
        // success, including from a final uninterruptible inference call.
        if recorded != Ok(true) { return; }
        let _ = worker_app.emit("background_task_finished", serde_json::json!({
            "task_id": tid,
            "task_type": "ocr_watermark_analysis",
            "state": terminal_state,
            "succeeded": succeeded_cnt,
            "failed": failures.len(),
            "message": summary_err.unwrap_or_else(|| format!("{} detections", all.len()))
        }));
        let _ = all;
    });
    Ok(task)
}

#[tauri::command]
pub async fn ocr_list_detections(
    state: State<'_, AppState>,
    review_status: Option<String>,
) -> Result<Vec<OcrDetectionRecord>, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.ocr_list_detections(review_status.as_deref()))
        .await
        .map_err(|e| format!("OCR list task failed: {e}"))?
}

#[tauri::command]
pub async fn ocr_review_batch(
    state: State<'_, AppState>,
    detection_ids: Vec<String>,
    approve: bool,
    tag_prefix: Option<String>,
) -> Result<usize, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || {
        svc.ocr_review_batch(&detection_ids, approve, tag_prefix.as_deref())
    })
    .await
    .map_err(|e| format!("OCR review task failed: {e}"))?
}

#[tauri::command]
pub fn ocr_list_creator_aliases(
    state: State<'_, AppState>,
) -> Result<HashMap<String, String>, String> {
    state.service.ocr_list_creator_aliases()
}

#[tauri::command]
pub fn ocr_save_creator_alias(
    state: State<'_, AppState>,
    alias: String,
    canonical: String,
) -> Result<(), String> {
    state.service.ocr_save_creator_alias(&alias, &canonical)
}

#[tauri::command]
pub async fn ocr_get_engine_status(state: State<'_, AppState>) -> Result<OcrEngineStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.get_ocr_engine_status())
        .await
        .map_err(|e| format!("ocr_get_engine_status task failed: {e}"))?
}

#[tauri::command]
pub async fn ocr_set_engine_mode(
    state: State<'_, AppState>,
    mode: String,
) -> Result<OcrEngineStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.set_ocr_engine_mode(&mode))
        .await
        .map_err(|e| format!("ocr_set_engine_mode task failed: {e}"))?
}

#[tauri::command]
pub async fn ocr_download_models(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<OcrEngineStatus, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let cb = |p: &crate::intelligence::ModelDownloadProgress| {
            let _ = app.emit("model-download-progress", p);
        };
        download_ppocrv6_models_with_progress(&db, Some(&cb))
    })
    .await
    .map_err(|e| format!("ocr_download_models task failed: {e}"))?
}

#[tauri::command]
pub async fn vision_get_engine_status(
    state: State<'_, AppState>,
) -> Result<VisionEngineStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.vision_get_engine_status())
        .await
        .map_err(|e| format!("vision_get_engine_status task failed: {e}"))?
}

#[tauri::command]
pub async fn vision_set_engine_mode(
    state: State<'_, AppState>,
    mode: String,
) -> Result<VisionEngineStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.vision_set_engine_mode(&mode))
        .await
        .map_err(|e| format!("vision_set_engine_mode task failed: {e}"))?
}

#[tauri::command]
pub async fn vision_download_model(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<VisionEngineStatus, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let cb = |p: &crate::intelligence::ModelDownloadProgress| {
            let _ = app.emit("model-download-progress", p);
        };
        download_vision_model_with_progress(&db, Some(&cb))
    })
    .await
    .map_err(|e| format!("vision_download_model task failed: {e}"))?
}

#[tauri::command]
pub async fn tags_suggest_for_files(
    state: State<'_, AppState>,
    file_keys: Vec<String>,
    auto_index_visual: Option<bool>,
    limit_per_file: Option<usize>,
) -> Result<Vec<TagSuggestionRecord>, String> {
    let (ffmpeg_opt, _) = state.service.tool_paths();
    let db = state.scheduler.db.clone();
    let auto_idx = auto_index_visual.unwrap_or(false);
    let lim = limit_per_file.unwrap_or(6);
    tokio::task::spawn_blocking(move || {
        suggest_tags_from_user_history(&db, ffmpeg_opt.as_deref(), &file_keys, auto_idx, lim)
    })
    .await
    .map_err(|e| format!("tags_suggest_for_files task failed: {e}"))?
}

#[tauri::command]
pub fn tags_dismiss_suggestion(
    state: State<'_, AppState>,
    asset_id: String,
    tag_name: String,
) -> Result<(), String> {
    state.service.dismiss_tag_suggestion(&asset_id, &tag_name)
}

#[tauri::command]
pub async fn semantic_index_files(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    file_keys: Vec<String>,
) -> Result<TaskRecord, String> {
    let (ffmpeg_opt, _) = state.service.tool_paths();
    let ff = ffmpeg_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
    let (task, created) = state.task_manager.enqueue_task_or_get(
        "semantic_embedding_index",
        "semantic",
        file_keys.clone(),
        6,
        "cpu",
        serde_json::json!({ "count": file_keys.len() }),
    )?;
    if !created {
        let _ = app.emit("tasks_changed", ());
        return Ok(task);
    }
    let (cancel, pause) = state.task_manager.register_control_flags(&task.id);
    let db = state.scheduler.db.clone();
    let tm = state.task_manager.clone();
    let sched = state.scheduler.clone();
    let tid = task.id.clone();
    let generation = task.attempt_generation;

    let _ = app.emit("tasks_changed", ());
    let worker_app = app.clone();
    tokio::task::spawn_blocking(move || {
        let total = file_keys.len().max(1);
        let mut count = 0usize;
        let mut failures = Vec::new();
        let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let _ = tm.update_task_progress_for_attempt(&tid, generation, "running", 0.0, Some("Starting semantic indexing"), None);
        let _ = worker_app.emit("tasks_changed", ());
        for (i, fk) in file_keys.iter().enumerate() {
            tm.wait_for_budget_or_pause(&sched, Some(&pause), Some(&cancel));
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = tm.update_task_progress_for_attempt(
                    &tid,
                    generation,
                    "canceled",
                    (i as f64 / total as f64) * 100.0,
                    None,
                    None,
                );
                let _ = worker_app.emit("tasks_changed", ());
                return;
            }
            match index_semantic_embeddings(&db, &ff, fk) {
                Ok(n) => count += n,
                Err(err) => failures.push(format!("{fk}: {err}")),
            }
            let _ = tm.update_task_progress_for_attempt(
                &tid,
                generation,
                "running",
                ((i + 1) as f64 / total as f64) * 100.0,
                Some(&format!("{}/{} indexed", i + 1, total)),
                None,
            );
            if last_emit.elapsed() >= std::time::Duration::from_millis(500) || i + 1 == total {
                last_emit = std::time::Instant::now();
                let _ = worker_app.emit("tasks_changed", ());
            }
        }
        let succeeded_cnt = file_keys.len().saturating_sub(failures.len());
        let terminal_state = if !failures.is_empty() && succeeded_cnt == 0 {
            "failed"
        } else if !failures.is_empty() {
            "partial"
        } else {
            "completed"
        };
        let summary_err = if failures.is_empty() {
            None
        } else {
            Some(format!(
                "{succeeded_cnt} indexed ({count} vectors), {} failed (first: {})",
                failures.len(),
                failures[0]
            ))
        };
        let recorded = tm.update_task_progress_for_attempt(
            &tid,
            generation,
            terminal_state,
            100.0,
            Some(&format!("{count} vectors, {} failed", failures.len())),
            summary_err.as_deref(),
        );
        let _ = worker_app.emit("tasks_changed", ());
        // Stop or a newer attempt owns this row. Never announce a late
        // success, including from a final uninterruptible inference call.
        if recorded != Ok(true) { return; }
        let _ = worker_app.emit("background_task_finished", serde_json::json!({
            "task_id": tid,
            "task_type": "semantic_embedding_index",
            "state": terminal_state,
            "succeeded": succeeded_cnt,
            "failed": failures.len(),
            "message": summary_err.unwrap_or_else(|| format!("{count} frame vectors indexed"))
        }));
        let _ = count;
    });
    Ok(task)
}

#[tauri::command]
pub async fn semantic_search(
    state: State<'_, AppState>,
    query: String,
    filter: Option<CatalogFilter>,
    limit: Option<usize>,
) -> Result<Vec<SemanticSearchHit>, String> {
    let svc = state.service.clone();
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        if filter.is_none() {
            return svc.semantic_search(&query, limit.unwrap_or(50));
        }
        semantic_media_search(&db, &query, filter.as_ref(), limit.unwrap_or(50))
    })
    .await
    .map_err(|e| format!("semantic_search task failed: {e}"))?
}

#[tauri::command]
pub fn faces_get_enabled(state: State<'_, AppState>) -> Result<bool, String> {
    state.service.faces_get_enabled()
}

#[tauri::command]
pub fn faces_set_enabled(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    state.service.faces_set_enabled(enabled)
}

#[tauri::command]
pub async fn faces_get_engine_status(
    state: State<'_, AppState>,
) -> Result<FaceEngineStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.faces_get_engine_status())
        .await
        .map_err(|e| format!("faces_get_engine_status task failed: {e}"))?
}

#[tauri::command]
pub async fn faces_set_engine_mode(
    state: State<'_, AppState>,
    mode: String,
) -> Result<FaceEngineStatus, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.faces_set_engine_mode(&mode))
        .await
        .map_err(|e| format!("faces_set_engine_mode task failed: {e}"))?
}

#[tauri::command]
pub async fn faces_download_models(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    profile: Option<String>,
) -> Result<FaceEngineStatus, String> {
    let db = state.scheduler.db.clone();
    tokio::task::spawn_blocking(move || {
        let cb = |p: &crate::intelligence::ModelDownloadProgress| {
            let _ = app.emit("model-download-progress", p);
        };
        download_face_models_with_progress(&db, profile.as_deref(), Some(&cb))
    })
    .await
    .map_err(|e| format!("faces_download_models task failed: {e}"))?
}

#[tauri::command]
pub async fn faces_run_grouping(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    file_keys: Vec<String>,
) -> Result<usize, String> {
    if file_keys.is_empty() { return Err("Choose at least one video to group faces.".into()); }
    let (ffmpeg_opt, _) = state.service.tool_paths();
    let ff = ffmpeg_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
    let task = state.task_manager.enqueue_task(
        "face_grouping",
        "faces",
        file_keys.clone(),
        6,
        "cpu",
        serde_json::json!({ "count": file_keys.len() }),
    )?;
    let (cancel, pause) = state.task_manager.register_control_flags(&task.id);
    let db = state.scheduler.db.clone();
    let tm = state.task_manager.clone();
    let sched = state.scheduler.clone();
    let tid = task.id.clone();

    let _ = app.emit("tasks_changed", ());
    tokio::task::spawn_blocking(move || {
        // Same cooperative file boundary as tab grouping. A Stop does not
        // undo observations that were already saved for earlier files.
        let generation = task.attempt_generation;
        let mut observations = 0usize;
        let mut last_emit = std::time::Instant::now();
        let total = file_keys.len();
        for (idx, key) in file_keys.iter().enumerate() {
            tm.wait_for_budget_or_pause(&sched, Some(&pause), Some(&cancel));
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = app.emit("tasks_changed", ());
                return Err("Face grouping stopped. Saved observations were kept.".into());
            }
            let pct = idx as f64 * 100.0 / total as f64;
            let label = format!("Checking video {} of {total}", idx + 1);
            if !tm.update_task_progress_for_attempt(&tid, generation, "running", pct, Some(&label), None)? {
                return Err("Face grouping is no longer active.".into());
            }
            if idx == 0 || last_emit.elapsed().as_millis() >= 500 {
                let _ = app.emit("tasks_changed", ());
                last_emit = std::time::Instant::now();
            }
            match run_face_grouping_for_files(&db, &ff, std::slice::from_ref(key)) {
                Ok(n) => observations += n,
                Err(err) => {
                    let _ = tm.update_task_progress_for_attempt(&tid, generation, "failed", pct, None, Some(&err));
                    let _ = app.emit("tasks_changed", ());
                    return Err(err);
                }
            }
        }
        let applied = tm.update_task_progress_for_attempt(
            &tid, generation, "completed", 100.0,
            Some(&format!("{observations} observations")), None,
        )?;
        let _ = app.emit("tasks_changed", ());
        if !applied { return Err("Face grouping stopped. Saved observations were kept.".into()); }
        Ok(observations)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn faces_list_groups(state: State<'_, AppState>) -> Result<Vec<FaceGroupRecord>, String> {
    state.service.faces_list_groups()
}

#[tauri::command]
pub fn faces_list_observations(
    state: State<'_, AppState>,
    group_id: String,
) -> Result<Vec<FaceObservationRecord>, String> {
    state.service.faces_list_observations(&group_id)
}

#[tauri::command]
pub fn faces_label_group(
    state: State<'_, AppState>,
    group_id: String,
    label: String,
) -> Result<(), String> {
    label_face_group(&state.scheduler.db, &group_id, &label)
}

#[tauri::command]
pub fn faces_merge_groups(
    state: State<'_, AppState>,
    source_group_id: String,
    target_group_id: String,
) -> Result<(), String> {
    state
        .service
        .faces_merge_groups(&source_group_id, &target_group_id)
}

#[tauri::command]
pub fn faces_split_observation(
    state: State<'_, AppState>,
    observation_id: String,
) -> Result<String, String> {
    state.service.faces_split_observation(&observation_id)
}

#[tauri::command]
pub fn faces_exclude_observation(
    state: State<'_, AppState>,
    observation_id: String,
) -> Result<(), String> {
    state.service.faces_exclude_observation(&observation_id)
}

#[tauri::command]
pub fn faces_purge_all_biometrics(state: State<'_, AppState>) -> Result<usize, String> {
    state.service.faces_purge_all_biometrics()
}

#[tauri::command]
pub fn llm_get_config(state: State<'_, AppState>) -> Result<LlmConfig, String> {
    state.service.llm_get_config()
}

#[tauri::command]
pub fn llm_save_config(state: State<'_, AppState>, config: LlmConfig) -> Result<(), String> {
    state.service.llm_save_config(&config)
}

#[tauri::command]
pub async fn llm_propose_organization(
    state: State<'_, AppState>,
    instruction: String,
    file_keys: Vec<String>,
) -> Result<LlmOrganizationProposal, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.llm_propose_organization(&instruction, &file_keys))
        .await
        .map_err(|e| format!("llm_propose_organization task failed: {e}"))?
}

#[tauri::command]
pub async fn analyze_black_frozen(
    state: State<'_, AppState>,
    file_key: String,
) -> Result<BlackFrozenReport, String> {
    let svc = state.service.clone();
    tokio::task::spawn_blocking(move || svc.analyze_black_frozen(&file_key))
        .await
        .map_err(|e| format!("analyze_black_frozen task failed: {e}"))?
}

#[tauri::command]
pub fn get_similario_settings(state: State<'_, AppState>) -> Result<SimilarioSettings, String> {
    Ok(state.service.get_similario_settings())
}

#[tauri::command]
pub fn set_similario_settings(
    state: State<'_, AppState>,
    settings: SimilarioSettings,
) -> Result<SimilarioSettings, String> {
    state.service.set_similario_settings(&settings)
}

#[tauri::command]
pub fn get_visual_tag_custom_vocab(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    Ok(state.service.get_visual_tag_custom_vocab())
}

#[tauri::command]
pub fn set_visual_tag_custom_vocab(
    state: State<'_, AppState>,
    tags: Vec<String>,
) -> Result<Vec<String>, String> {
    state.service.set_visual_tag_custom_vocab(&tags)
}
