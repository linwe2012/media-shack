pub mod catalog_commands;
pub mod commands;
#[cfg(feature = "stress-tools")]
pub mod stress_tools;

pub use media_shack_core::{
    analysis, cache, cache_crypto, catalog, cleanup, db, duplicates, integrity, intelligence,
    metadata_interop, models, organize, planner, platform, playground, preview, queue_ops, recovery,
    repair, runner, scanner, scheduler, tasks, tools, updater, verify, video_ops,
};

use commands::AppState;
use platform::acquire_instance_lock;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};
use tauri_plugin_decorum::WebviewWindowExt;

pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    let mut test_window = media_shack_core::ui_test_window::UiTestWindow::from_args(&args, "Tauri")
        .unwrap_or_else(|e| {
            platform::show_fatal_error("Media Shack UI Test", &e);
            std::process::exit(2);
        });
    let test_title = test_window.as_ref().map(|session| session.title.clone());
    let mut context = tauri::generate_context!();
    let builder = tauri::Builder::default();
    let builder = if test_window.is_some() {
        // Auto-created WebViews start before setup and can already read the
        // normal profile. Do not create one, or register native file dialogs.
        for window in &mut context.config_mut().app.windows {
            window.create = false;
        }
        builder
    } else {
        builder.plugin(tauri_plugin_dialog::init())
    };
    builder
        .plugin(tauri_plugin_decorum::init())
        .register_uri_scheme_protocol("preview", |ctx, req| {
            use std::io::{Read, Seek, SeekFrom};
            // Serve either:
            //  1. `job/<job_id>` — registered source media file for inline playback (streaming HTTP Range)
            //  2. `<filename>`   — sample media files strictly from the app's preview directory
            let state = ctx.app_handle().state::<AppState>();
            let raw_path = req.uri().path().trim_start_matches('/');
            let decoded = percent_decode(raw_path);
            let is_poster = decoded.starts_with("poster/");
            let target_file: Option<PathBuf> = if let Some(job_id) = decoded.strip_prefix("poster/") {
                let jid = job_id.split('/').next().unwrap_or("");
                commands::resolve_job_poster_path(
                    &state.scheduler.db,
                    &state.scheduler.previews.preview_dir,
                    jid,
                )
            } else if let Some(job_id) = decoded.strip_prefix("job/") {
                let jid = job_id.split('/').next().unwrap_or("");
                state
                    .scheduler
                    .db
                    .get_job(jid)
                    .ok()
                    .flatten()
                    .map(|j| PathBuf::from(j.source_path))
                    .filter(|p| p.is_file())
            } else if let Some(job_id) = decoded.strip_prefix("output/") {
                // Direct video playback for the comparison window. While encoding, expose
                // the scheduler-owned partial file; after completion, use the staged or
                // published output. The job id keeps this protocol scoped to app records.
                let jid = job_id.split('/').next().unwrap_or("");
                let (partial, _, _) = state.scheduler.previews.active_encode_preview_sources(jid);
                partial
                    .map(|(path, _)| path)
                    .or_else(|| {
                        state
                            .scheduler
                            .db
                            .get_job(jid)
                            .ok()
                            .flatten()
                            .and_then(|j| {
                                j.staged_path
                                    .filter(|p| !p.is_empty())
                                    .or_else(|| {
                                        if j.destination_path.is_empty() {
                                            None
                                        } else {
                                            Some(j.destination_path)
                                        }
                                    })
                                    .map(PathBuf::from)
                            })
                    })
                    .filter(|p| p.is_file())
            } else {
                let preview_root = state.scheduler.previews.preview_dir.clone();
                let candidate = preview_root.join(&decoded);
                match (preview_root.canonicalize(), candidate.canonicalize()) {
                    (Ok(root_c), Ok(cand_c)) if cand_c.starts_with(&root_c) && cand_c.is_file() => {
                        Some(cand_c)
                    }
                    _ => None,
                }
            };

            if let Some(file_path) = target_file {
                if crate::cache_crypto::is_encrypted_path(&file_path) {
                    if let Ok(bytes) = crate::cache_crypto::read_cache_file_bytes(
                        &state.scheduler.db.app_data_dir,
                        &file_path,
                    ) {
                        let fname = file_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let mime = if let Some(img) = crate::cache_crypto::sniff_image_mime(&bytes) {
                            img
                        } else if fname.ends_with(".mkv.msenc")
                            || bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
                        {
                            "video/x-matroska"
                        } else if fname.ends_with(".mp4.msenc")
                            || (bytes.len() >= 8 && &bytes[4..8] == b"ftyp")
                        {
                            "video/mp4"
                        } else if fname.ends_with(".webm.msenc") {
                            "video/webm"
                        } else if fname.ends_with(".mov.msenc") {
                            "video/quicktime"
                        } else if file_path.to_string_lossy().contains("playground") {
                            "video/mp4"
                        } else {
                            "image/jpeg"
                        };
                        let total_len = bytes.len();
                        if let Some(range_hdr) = req.headers().get("range").and_then(|v| v.to_str().ok()) {
                            if let Some((start, raw_end)) = parse_byte_range(range_hdr, total_len) {
                                let max_chunk = 2 * 1024 * 1024;
                                let end = raw_end
                                    .min(start.saturating_add(max_chunk - 1))
                                    .min(total_len.saturating_sub(1));
                                let slice = bytes[start..=end].to_vec();
                                return tauri::http::Response::builder()
                                    .status(206)
                                    .header("Content-Type", mime)
                                    .header("Accept-Ranges", "bytes")
                                    .header(
                                        "Content-Range",
                                        format!("bytes {start}-{end}/{total_len}"),
                                    )
                                    .header("Content-Length", slice.len().to_string())
                                    .body(slice)
                                    .unwrap();
                            }
                        }
                        let mut resp = tauri::http::Response::builder()
                            .status(200)
                            .header("Content-Type", mime)
                            .header("Accept-Ranges", "bytes")
                            .header("Content-Length", total_len.to_string());
                        if is_poster {
                            resp = resp.header("Cache-Control", "public, max-age=31536000, immutable");
                        }
                        return resp.body(bytes).unwrap();
                    }
                } else if let Ok(mut file) = std::fs::File::open(&file_path) {
                    if let Ok(meta) = file.metadata() {
                        let total_len = meta.len() as usize;
                        let ext = file_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|s| s.to_ascii_lowercase());
                        let filename = file_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                        let mime = if filename.contains(".mkv.ffq-part") {
                            "video/x-matroska"
                        } else {
                            match ext.as_deref() {
                            Some("mkv") => "video/x-matroska",
                            Some("mov") => "video/quicktime",
                            Some("webm") => "video/webm",
                            Some("avi") => "video/x-msvideo",
                            Some("jpg") | Some("jpeg") => "image/jpeg",
                            Some("png") => "image/png",
                            Some("webp") => "image/webp",
                            Some("gif") => "image/gif",
                            _ => "video/mp4",
                            }
                        };
                        if let Some(range_hdr) = req.headers().get("range").and_then(|v| v.to_str().ok()) {
                            if let Some((start, raw_end)) = parse_byte_range(range_hdr, total_len) {
                                // Cap single streaming chunk to 2 MiB so large 4K files seek instantly
                                let max_chunk = 2 * 1024 * 1024;
                                let end = raw_end.min(start.saturating_add(max_chunk - 1)).min(total_len.saturating_sub(1));
                                let len = end.saturating_sub(start) + 1;
                                if file.seek(SeekFrom::Start(start as u64)).is_ok() {
                                    let mut buf = Vec::with_capacity(len);
                                    if (&mut file).take(len as u64).read_to_end(&mut buf).is_ok() {
                                        let actual_end = start + buf.len().saturating_sub(1);
                                        return tauri::http::Response::builder()
                                            .status(206)
                                            .header("Content-Type", mime)
                                            .header("Accept-Ranges", "bytes")
                                            .header("Content-Range", format!("bytes {start}-{actual_end}/{total_len}"))
                                            .header("Content-Length", buf.len().to_string())
                                            .body(buf)
                                            .unwrap();
                                    }
                                }
                            }
                        }
                        // For non-Range requests on large files, return 206 Partial Content for the
                        // first 16 MiB with the true total file length so clients issue Range requests
                        // instead of receiving a silently truncated 200 OK body.
                        let cap = total_len.min(16 * 1024 * 1024);
                        let mut buf = Vec::with_capacity(cap);
                        if (&mut file).take(cap as u64).read_to_end(&mut buf).is_ok() {
                            if total_len > cap && !buf.is_empty() {
                                let actual_end = buf.len().saturating_sub(1);
                                return tauri::http::Response::builder()
                                    .status(206)
                                    .header("Content-Type", mime)
                                    .header("Accept-Ranges", "bytes")
                                    .header(
                                        "Content-Range",
                                        format!("bytes 0-{actual_end}/{total_len}"),
                                    )
                                    .header("Content-Length", buf.len().to_string())
                                    .body(buf)
                                    .unwrap();
                            }
                            let mut resp = tauri::http::Response::builder()
                                .status(200)
                                .header("Content-Type", mime)
                                .header("Accept-Ranges", "bytes")
                                .header("Content-Length", buf.len().to_string());
                            if is_poster {
                                resp = resp.header("Cache-Control", "public, max-age=31536000, immutable");
                            }
                            return resp.body(buf).unwrap();
                        }
                    }
                }
            }
            tauri::http::Response::builder()
                .status(404)
                .body(Vec::new())
                .unwrap()
        })
        .register_uri_scheme_protocol("thumb", |ctx, req| {
            // Serve cached thumbnails and face crops strictly from analysis_cache directory
            let state = ctx.app_handle().state::<AppState>();
            let cache_root = crate::analysis::analysis_cache_dir(&state.scheduler.db);
            let raw_path = req.uri().path().trim_start_matches('/');
            let decoded = percent_decode(raw_path);
            let candidate = cache_root.join(decoded);
            if let (Ok(root_c), Ok(cand_c)) = (cache_root.canonicalize(), candidate.canonicalize()) {
                if cand_c.starts_with(&root_c) && cand_c.is_file() {
                    if let Ok(bytes) = crate::cache_crypto::read_cache_file_bytes(
                        &state.scheduler.db.app_data_dir,
                        &cand_c,
                    ) {
                        let mime = crate::cache_crypto::sniff_image_mime(&bytes).unwrap_or_else(
                            || match cand_c.extension().and_then(|e| e.to_str()) {
                                Some("png") => "image/png",
                                Some("webp") => "image/webp",
                                _ => "image/jpeg",
                            },
                        );
                        return tauri::http::Response::builder()
                            .status(200)
                            .header("Content-Type", mime)
                            .header("Content-Length", bytes.len().to_string())
                            .body(bytes)
                            .unwrap();
                    }
                }
            }
            tauri::http::Response::builder()
                .status(404)
                .body(Vec::new())
                .unwrap()
        })
        .setup(move |app| {
            let app_data_dir = media_shack_core::ui_test_window::data_dir()
                .map(PathBuf::from)
                .unwrap_or_else(|| resolve_app_data_dir(app));
            std::fs::create_dir_all(&app_data_dir)?;
            let instance_lock = acquire_instance_lock(&app_data_dir)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::AlreadyExists, e))?;
            let service = Arc::new(
                media_shack_core::AppService::open(app_data_dir)
                    .map_err(std::io::Error::other)?,
            );
            let scheduler = service.scheduler.clone();
            let task_manager = service.task_manager.clone();

            let app_handle = app.handle().clone();
            scheduler.set_event_sink(move |name, payload| {
                let _ = app_handle.emit(name, payload);
            });
            service.start_background_services(500);

            app.manage(AppState {
                service: service.clone(),
                scheduler,
                comparison_decoder: Arc::new(
                    media_shack_core::mpv_decoder::MpvFramePairDecoder::new(),
                ),
                comparison_decoder_users: Mutex::new(0),
                task_manager,
                active_scans: service.active_scans.clone(),
                _instance_lock: Arc::new(Mutex::new(Some(instance_lock))),
            });

            #[cfg(target_os = "macos")]
            {
                if let Ok(menu) = build_macos_menu(app.handle()) {
                    let _ = app.set_menu(menu);
                }
            }

            if let Some(title) = &test_title {
                let config = app
                    .config()
                    .app
                    .windows
                    .iter()
                    .find(|window| window.label == "main")
                    .ok_or_else(|| std::io::Error::other("Missing UI Test window configuration"))?;
                let state = media_shack_core::ui_test_window::data_dir()
                    .ok_or_else(|| std::io::Error::other("Missing UI Test storage"))?;
                // WKWebView uses a nonpersistent store. On Windows, use an
                // independent WebView2 directory as well as private mode.
                tauri::WebviewWindowBuilder::from_config(app.handle(), config)?
                    .title(title.as_str())
                    .incognito(true)
                    .data_directory(state.join("webview"))
                    .disable_drag_drop_handler()
                    .initialization_script(
                        "Object.defineProperty(window, '__MEDIA_SHACK_UI_TEST__', {value:true});",
                    )
                    .build()?;
            }

            if let Some(main_window) = app.get_webview_window("main") {
                let _ = main_window.create_overlay_titlebar();
                #[cfg(target_os = "macos")]
                {
                    let _ = main_window.set_traffic_lights_inset(14.0, 14.0);
                }
                clamp_window_to_work_area(&main_window);
                let _ = main_window.unminimize();
                let _ = main_window.show();
                let _ = main_window.set_focus();
                #[cfg(target_os = "macos")]
                activate_macos_window(&main_window);
                eprintln!(
                    "[media-shack] setup window: pos={:?} size={:?} visible={:?} minimized={:?}",
                    main_window.outer_position(),
                    main_window.outer_size(),
                    main_window.is_visible(),
                    main_window.is_minimized()
                );
            } else {
                eprintln!("[media-shack] setup warning: main webview window not found");
            }

            Ok(())
        })
        .on_menu_event(|app, event| {
            match event.id().as_ref() {
                "toggle_devtools" => {
                    if let Some(win) = app.get_webview_window("main") {
                        if win.is_devtools_open() {
                            win.close_devtools();
                        } else {
                            win.open_devtools();
                        }
                    }
                }
                "open_command_palette" => {
                    if let Some(win) = app.get_webview_window("main") {
                        let _ = win.emit("ms-open-command-palette", ());
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_ui_filters,
            commands::save_ui_filters,
            commands::locate_ffmpeg_tools,
            commands::recheck_tools,
            commands::get_ffmpeg_source_mode,
            commands::use_managed_ffmpeg_tools,
            commands::get_system_cpu_times,
            commands::get_resource_catalog,
            commands::download_resource,
            commands::create_queue_tab,
            commands::rename_queue_tab,
            commands::reorder_queue_tabs,
            commands::delete_queue_tab,
            commands::select_queue_tab,
            commands::set_queue_tab_type,
            commands::update_repair_session,
            commands::run_repair_diagnosis,
            commands::start_video_repair,
            commands::export_repair_report,
            commands::update_queue_settings,
            commands::preview_ffmpeg_command,
            commands::preview_listed_job,
            commands::apply_queue_settings_to_waiting,
            commands::save_named_preset,
            commands::set_named_preset_playground_only,
            commands::delete_named_preset,
            commands::save_profile_from_queue,
            commands::delete_profile,
            commands::select_profile_for_queue,
            commands::start_import_scan,
            commands::cancel_import_scan,
            commands::cancel_tab_rescan,
            commands::commit_staged_import,
            commands::resume_pending_probes,
            commands::reload_ffprobe_data,
            commands::update_pending_job,
            commands::reorder_jobs,
            commands::remove_pending_jobs,
            commands::start_queue,
            commands::enqueue_jobs,
            commands::dequeue_jobs,
            commands::reassociate_orphaned_outputs,
            commands::clean_empty_output_folders,
            commands::start_all_ready_queues,
            commands::pause_after_current,
            commands::cancel_current_file,
            commands::stop_job,
            commands::stop_all_queue_jobs,
            commands::get_parallel_encode_limit,
            commands::set_parallel_encode_limit,
            commands::get_queue_recovery_settings,
            commands::set_queue_recovery_settings,
            commands::retry_jobs,
            commands::retry_jobs_tolerant,
            commands::retry_job_with_preset,
            commands::requeue_job_with_recipe,
            commands::preview_job_destination_path,
            commands::reveal_output,
            commands::open_output_player,
            commands::set_volume_reserve,
            commands::recheck_volumes,
            commands::check_tab_drive_status,
            commands::get_cleanup_candidates,
            commands::trash_selected_originals,
            commands::get_replace_original_capabilities,
            commands::reset_permanent_replace_confirmations,
            commands::replace_original_with_completed_output,
            commands::revert_jobs_to_original,
            commands::delete_job_outputs,
            commands::rename_job_source,
            commands::delete_job_sources,
            commands::request_sample_preview,
            commands::get_comparison_frame,
            commands::start_live_preview,
            commands::stop_live_preview,
            commands::get_live_comparison_bundle,
            commands::get_persistent_live_comparison_bundle,
            commands::get_live_comparison_snapshot,
            commands::release_persistent_comparison_decoder,
            commands::acquire_persistent_comparison_decoder,
            commands::seek_live_preview,
            commands::get_sample_comparison_pair,
            commands::get_job_comparison_availability,
            commands::check_close_status,
            commands::get_suspended_job_count,
            commands::suspend_job_encode,
            commands::resume_job_encode,
            commands::stop_and_quit,
            catalog_commands::catalog_add_root,
            catalog_commands::catalog_list_roots,
            catalog_commands::catalog_remove_root,
            catalog_commands::catalog_scan_root,
            catalog_commands::catalog_refresh_volumes,
            catalog_commands::catalog_query,
            catalog_commands::catalog_get_asset_detail,
            catalog_commands::catalog_get_stats,
            catalog_commands::catalog_update_asset_metadata,
            catalog_commands::catalog_backup_database,
            catalog_commands::tags_list,
            catalog_commands::tags_suggest,
            catalog_commands::tags_create,
            catalog_commands::tags_add_alias,
            catalog_commands::tags_merge,
            catalog_commands::tags_assign_bulk,
            catalog_commands::tags_remove_bulk,
            catalog_commands::collections_list,
            catalog_commands::collections_save,
            catalog_commands::collections_delete,
            catalog_commands::collections_evaluate,
            catalog_commands::organize_preview_rename,
            catalog_commands::organize_preview_move_copy,
            catalog_commands::organize_execute_batch,
            catalog_commands::organize_list_history,
            catalog_commands::organize_undo,
            catalog_commands::duplicates_run_scan,
            catalog_commands::duplicates_list_groups,
            catalog_commands::duplicate_comparison_frame,
            catalog_commands::duplicates_dismiss_edge,
            catalog_commands::duplicates_merge_tags,
            catalog_commands::duplicates_trash_copies,
            catalog_commands::metadata_sync_os_tags,
            catalog_commands::metadata_write_embedded,
            catalog_commands::metadata_export_sidecars,
            catalog_commands::metadata_import_sidecar,
            catalog_commands::metadata_check_tools,
            catalog_commands::integrity_verify_files,
            catalog_commands::integrity_export_manifest,
            catalog_commands::integrity_list_history,
            catalog_commands::integrity_create_par2,
            catalog_commands::repair_diagnose,
            catalog_commands::repair_execute,
            catalog_commands::transcode_enqueue_from_catalog,
            catalog_commands::tasks_list,
            catalog_commands::tasks_pause,
            catalog_commands::tasks_resume,
            catalog_commands::tasks_cancel,
            catalog_commands::tasks_cancel_all,
            catalog_commands::tasks_set_priority,
            catalog_commands::tasks_get_budgets,
            catalog_commands::tasks_save_budgets,
            catalog_commands::tasks_get_policy,
            catalog_commands::tasks_save_policy,
            catalog_commands::tasks_pause_all,
            catalog_commands::tasks_resume_all,
            catalog_commands::tasks_stop_category,
            catalog_commands::cache_get_stats,
            catalog_commands::cache_evict,
            catalog_commands::cache_clear,
            catalog_commands::cache_get_overview,
            catalog_commands::cache_save_preferences,
            catalog_commands::cache_set_encryption,
            catalog_commands::cache_clear_category,
            catalog_commands::cache_clear_all,
            catalog_commands::ocr_analyze_files,
            catalog_commands::ocr_list_detections,
            catalog_commands::ocr_review_batch,
            catalog_commands::ocr_list_creator_aliases,
            catalog_commands::ocr_save_creator_alias,
            catalog_commands::ocr_get_engine_status,
            catalog_commands::ocr_set_engine_mode,
            catalog_commands::ocr_download_models,
            catalog_commands::vision_get_engine_status,
            catalog_commands::vision_set_engine_mode,
            catalog_commands::vision_download_model,
            catalog_commands::tags_suggest_for_files,
            catalog_commands::tags_dismiss_suggestion,
            catalog_commands::semantic_index_files,
            catalog_commands::semantic_search,
            catalog_commands::faces_get_enabled,
            catalog_commands::faces_set_enabled,
            catalog_commands::faces_get_engine_status,
            catalog_commands::faces_set_engine_mode,
            catalog_commands::faces_download_models,
            catalog_commands::faces_run_grouping,
            catalog_commands::faces_list_groups,
            catalog_commands::faces_list_observations,
            catalog_commands::faces_label_group,
            catalog_commands::faces_merge_groups,
            catalog_commands::faces_split_observation,
            catalog_commands::faces_exclude_observation,
            catalog_commands::faces_purge_all_biometrics,
            catalog_commands::llm_get_config,
            catalog_commands::llm_save_config,
            catalog_commands::llm_propose_organization,
            catalog_commands::analyze_black_frozen,
            catalog_commands::get_similario_settings,
            catalog_commands::set_similario_settings,
            catalog_commands::get_visual_tag_custom_vocab,
            catalog_commands::set_visual_tag_custom_vocab,
            commands::set_tab_workspace_meta,
            commands::set_job_decision,
            commands::forward_resources_to_tab,
            commands::cancel_tab_forward,
            commands::run_tab_dedupe_scan,
            commands::run_tab_repair_diagnosis,
            commands::run_tab_repair_execute,
            commands::export_tab_repair_report,
            commands::clear_hash_cache,
            commands::preview_tab_trash,
            commands::execute_tab_trash_plan,
            commands::read_local_media_preview,
            commands::prepare_inline_video_preview,
            commands::get_job_poster_preview,
            commands::warm_tab_posters,
            commands::stop_tab_poster_warm,
            commands::set_taskbar_progress,
            commands::tab_get_organize_overview,
            commands::tab_extract_watermarks,
            commands::tab_suggest_tags,
            commands::cancel_tab_tag_suggestions,
            commands::tab_tag_resources,
            commands::tab_untag_resource,
            commands::tab_run_face_grouping,
            commands::tab_label_face_and_tag,
            commands::tab_move_by_tag,
            commands::check_for_updates,
            commands::download_and_install_update,
            commands::cancel_update_wait,
            commands::open_external_url,
            commands::check_queue_preflight,
            commands::get_staged_output_info,
            commands::reveal_staged_file,
            commands::reveal_folder,
            commands::prepare_staged_copy_review,
            commands::apply_staged_copy_review,
            commands::resolve_staged_publish,
            commands::batch_resolve_staged_publish,
            commands::get_window_material_info,
            commands::set_window_material,
            commands::toggle_devtools,
            commands::set_app_icon_theme,
            commands::create_mock_organize_stress_tab,
            commands::get_tab_jobs_page,
            commands::get_tab_job_rows_page,
            commands::get_job_detail,
            commands::rescan_tab_folders,
            commands::remove_tab_source,
            commands::get_dev_sandbox_state,
            commands::set_dev_sandbox_enabled,
            commands::get_tab_dedupe_page,
            commands::get_tab_dedupe_recommended_ids,
            commands::edit_analyze_merge,
            commands::edit_run_merge,
            commands::edit_workspace_clips,
            commands::edit_forward_jobs,
            commands::edit_add_local_clips,
            commands::edit_move_clip,
            commands::edit_queue_steps,
            commands::edit_queue_add,
            commands::edit_queue_stop,
            commands::edit_queue_retry,
            commands::edit_queue_clear,
            commands::edit_inspect_chapters,
            commands::edit_write_chapters,
            commands::edit_inspect_hls,
            commands::edit_run_hls_merge,
            commands::edit_cancel_op,
            commands::playground_get_session,
            commands::playground_list_sessions,
            commands::playground_get_config,
            commands::playground_save_config,
            commands::playground_start_run,
            commands::playground_cancel_run,
            commands::playground_clear_cache,
            commands::playground_probe_source,
        ])
        .on_window_event(|window, event| {
            #[cfg(target_os = "macos")]
            if window.label() == "main" && !media_shack_core::ui_test_window::is_active() {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (window, event);
        })
        .build(context)
        .expect("error while building Media Shack")
        .run(move |app_handle, event| {
            if matches!(&event, tauri::RunEvent::Exit) {
                drop(test_window.take());
            }
            #[cfg(target_os = "macos")]
            match event {
                tauri::RunEvent::Ready => {
                    if let Some(win) = app_handle.get_webview_window("main") {
                        clamp_window_to_work_area(&win);
                        let _ = win.unminimize();
                        let _ = win.show();
                        let _ = win.set_focus();
                        activate_macos_window(&win);
                        eprintln!(
                            "[media-shack] window ready: pos={:?} size={:?} visible={:?} minimized={:?}",
                            win.outer_position(),
                            win.outer_size(),
                            win.is_visible(),
                            win.is_minimized()
                        );
                    }
                }
                tauri::RunEvent::Reopen { .. } => {
                    if let Some(win) = app_handle.get_webview_window("main") {
                        clamp_window_to_work_area(&win);
                        let _ = win.unminimize();
                        let _ = win.show();
                        let _ = win.set_focus();
                        activate_macos_window(&win);
                    }
                }
                _ => {}
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app_handle, event);
        });
}

#[cfg(target_os = "macos")]
fn build_macos_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};

    let app_name = app.package_info().name.clone();
    let app_menu = Submenu::with_items(
        app,
        app_name,
        true,
        &[
            &PredefinedMenuItem::about(app, None, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::quit(app, None)?,
        ],
    )?;

    let file_menu = Submenu::with_items(
        app,
        "File",
        true,
        &[&PredefinedMenuItem::close_window(app, None)?],
    )?;

    let edit_menu = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;

    let cmd_palette_item = MenuItem::with_id(
        app,
        "open_command_palette",
        "Command Palette…",
        true,
        Some("CmdOrCtrl+P"),
    )?;
    let devtools_item = MenuItem::with_id(
        app,
        "toggle_devtools",
        "Toggle Developer Tools",
        true,
        Some("CmdOrCtrl+Alt+I"),
    )?;
    let view_menu = Submenu::with_items(
        app,
        "View",
        true,
        &[
            &cmd_palette_item,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::fullscreen(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &devtools_item,
        ],
    )?;

    let window_menu = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?;

    Menu::with_items(
        app,
        &[&app_menu, &file_menu, &edit_menu, &view_menu, &window_menu],
    )
}

#[cfg(target_os = "macos")]
fn activate_macos_window(window: &tauri::WebviewWindow) {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if !app.is_null() {
            let _: Bool = msg_send![app, setActivationPolicy: 0isize];
            let _: () = msg_send![app, activateIgnoringOtherApps: Bool::YES];
        }
        if let Ok(ns_win_ptr) = window.ns_window() {
            let ns_win = ns_win_ptr as *mut AnyObject;
            if !ns_win.is_null() {
                let _: () = msg_send![ns_win, orderFrontRegardless];
                let nil: *mut AnyObject = std::ptr::null_mut();
                let _: () = msg_send![ns_win, makeKeyAndOrderFront: nil];
            }
        }
    }
}

fn clamp_window_to_work_area(window: &tauri::WebviewWindow) {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else {
        return;
    };
    let work = monitor.work_area();
    let max_w = ((work.size.width as f64) * 0.92).round().max(640.0) as u32;
    let max_h = ((work.size.height as f64) * 0.92).round().max(480.0) as u32;
    let mut recenter = false;
    if let Ok(cur) = window.outer_size() {
        let clamped_w = cur.width.min(max_w);
        let clamped_h = cur.height.min(max_h);
        if clamped_w < cur.width || clamped_h < cur.height {
            let _ = window.set_size(tauri::PhysicalSize::new(clamped_w, clamped_h));
            recenter = true;
        }
        if let Ok(pos) = window.outer_position() {
            let right = pos.x + clamped_w as i32;
            let bottom = pos.y + clamped_h as i32;
            let work_right = work.position.x + work.size.width as i32;
            let work_bottom = work.position.y + work.size.height as i32;
            if right <= work.position.x + 40
                || pos.x >= work_right - 40
                || bottom <= work.position.y + 40
                || pos.y >= work_bottom - 40
            {
                recenter = true;
            }
        }
    }
    if recenter {
        let _ = window.center();
    }
}

fn resolve_app_data_dir(app: &tauri::App) -> PathBuf {
    media_shack_core::platform::resolve_app_data_dir(app.path().app_data_dir().ok())
}

fn parse_byte_range(header: &str, total_len: usize) -> Option<(usize, usize)> {
    if total_len == 0 {
        return None;
    }
    let spec = header.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (s, e) = spec.split_once('-')?;
    if s.is_empty() {
        let suffix: usize = e.trim().parse().ok()?;
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }
    let start: usize = s.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if e.trim().is_empty() {
        total_len - 1
    } else {
        e.trim().parse::<usize>().ok()?.min(total_len - 1)
    };
    if start <= end {
        Some((start, end))
    } else {
        None
    }
}

fn percent_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}
