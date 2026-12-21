use super::helpers::*;
use super::MediaShackApp;
use crate::backend::{Backend, ImportPhase, ImportProgressSnapshot};
use crate::backend_ext::CommitImportItem;
use crate::models::{ImportScanResult, TabType};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub(super) struct StagedImportUiState {
    page: usize,
    stopping: bool,
    selected_bytes: u64,
    scanning: bool,
    committing: bool,
    commit_progress: Option<media_shack_core::scanner::ImportScanProgress>,
    scan_result: Option<ImportScanResult>,
    selected_paths: HashSet<String>,
}

thread_local! {
    static REVIEW_BEFORE_IMPORT: Cell<bool> = const { Cell::new(false) };
    static RESUMING_PROBES: Cell<bool> = const { Cell::new(false) };
}

impl MediaShackApp {
    pub(in crate::ui) fn persist_selected_ids(&self) {
        let qid = self.active_queue_id();
        if !qid.is_empty() {
            self.backend.save_checked_jobs(&qid, &self.selected_ids);
        }
    }

    /// Shared click / Shift+Click range-selection primitive used across list, gallery,
    /// queue, organize, and library views.
    pub(in crate::ui) fn apply_shift_range_selection(
        selected: &mut HashSet<String>,
        anchor: &mut Option<String>,
        id: &str,
        shift: bool,
        ordered_ids: &[String],
    ) {
        if shift {
            if let Some(anchor_id) = anchor.as_deref() {
                if let (Some(a_pos), Some(t_pos)) = (
                    ordered_ids.iter().position(|x| x == anchor_id),
                    ordered_ids.iter().position(|x| x == id),
                ) {
                    let target_checked = if selected.contains(anchor_id) {
                        true
                    } else {
                        !selected.contains(id)
                    };
                    let (lo, hi) = if a_pos <= t_pos {
                        (a_pos, t_pos)
                    } else {
                        (t_pos, a_pos)
                    };
                    for item_id in &ordered_ids[lo..=hi] {
                        if target_checked {
                            selected.insert(item_id.clone());
                        } else {
                            selected.remove(item_id);
                        }
                    }
                    *anchor = Some(id.to_string());
                    return;
                }
            }
        }
        if !selected.remove(id) {
            selected.insert(id.to_string());
        }
        *anchor = Some(id.to_string());
    }

    pub(in crate::ui) fn toggle_job_selection_with_shift(
        &mut self,
        id: &str,
        shift: bool,
        ordered_ids: &[String],
    ) {
        if shift && self.last_checked_anchor.is_none() {
            self.last_checked_anchor = self.selected_job_id.clone();
        }
        Self::apply_shift_range_selection(
            &mut self.selected_ids,
            &mut self.last_checked_anchor,
            id,
            shift,
            ordered_ids,
        );
        self.persist_selected_ids();
    }

    pub(in crate::ui) fn toggle_filtered_job_selection(&mut self, id: &str, shift: bool) {
        if shift {
            let ordered_ids: Vec<String> = self
                .active_rows()
                .map(|rows| {
                    self.filter
                        .cached_filtered_indices
                        .iter()
                        .filter_map(|&ix| rows.get(ix).map(|j| j.id.clone()))
                        .collect()
                })
                .unwrap_or_default();
            self.toggle_job_selection_with_shift(id, true, &ordered_ids);
        } else {
            self.toggle_job_selection_with_shift(id, false, &[]);
        }
    }

    pub(in crate::ui) fn toggle_queue_selection_with_shift(
        &mut self,
        id: &str,
        shift: bool,
        ordered_ids: &[String],
    ) {
        if shift && self.transcode.queue_checked_anchor.is_none() {
            self.transcode.queue_checked_anchor = self.selected_job_id.clone();
        }
        Self::apply_shift_range_selection(
            &mut self.transcode.queue_checked_ids,
            &mut self.transcode.queue_checked_anchor,
            id,
            shift,
            ordered_ids,
        );
    }

    pub(in crate::ui) fn refresh_tab_drive_status(
        &mut self,
        queue_id: &str,
        cx: &mut Context<Self>,
    ) {
        if queue_id.is_empty() {
            self.tab_drive_status = None;
            self.tab_drive_status_queue_id = None;
            self.tab_drive_checking = false;
            return;
        }
        let qid = queue_id.to_string();
        self.tab_drive_checking = true;
        self.tab_drive_status_queue_id = Some(qid.clone());
        let cached_rows = self.tab_rows_cache.get(&qid).cloned();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let qid_bg = qid.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let st = if let Some(rows) = cached_rows {
                        Ok(Backend::check_rows_drive_status(&rows))
                    } else {
                        backend.check_tab_drive_status(&qid_bg)
                    };
                    if let Ok(ref drive_st) = st {
                        if drive_st.offline_mounts.is_empty() {
                            backend.recheck_volumes();
                        }
                    }
                    st
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.active_queue_id() == qid {
                    app.tab_drive_checking = false;
                    if let Ok(st) = res {
                        let online = st.offline_mounts.is_empty();
                        app.tab_drive_status = Some(st);
                        if online {
                            app.transcode
                                .dismissed_drive_offline_banner_tabs
                                .remove(&qid);
                        }
                        app.tab_drive_status_queue_id = Some(qid);
                        if online {
                            app.reload_meta_only(cx);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn trigger_add_files(&mut self, cx: &mut Context<Self>) {
        if self
            .active_tab()
            .is_some_and(|tab| tab.tab_type == TabType::Edit)
        {
            self.pick_edit_clips(cx);
            return;
        }
        if self.block_test_file_access(cx) {
            return;
        }
        if cfg!(debug_assertions) && !self.settings.ui_settings.allow_external_files {
            self.set_status(
                "Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files.",
            );
            cx.notify();
            return;
        }
        if self.import_progress.is_some() || self.has_staged_import_review() {
            self.set_status("Finish or cancel the current import first.");
            cx.notify();
            return;
        }
        let qid = self.active_queue_id();
        if qid.is_empty() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Select Videos to Load".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let label = if paths.len() == 1 {
                paths[0].to_string_lossy().to_string()
            } else {
                format!("{} selected file(s)", paths.len())
            };
            let _ = this.update(cx, |app, cx| {
                if Self::review_before_import() {
                    app.start_staged_import_scan(qid, paths, cx);
                } else {
                    app.start_real_import(qid, paths, label, false, cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn trigger_add_folder(&mut self, cx: &mut Context<Self>) {
        if self
            .active_tab()
            .is_some_and(|tab| tab.tab_type == TabType::Edit)
        {
            return;
        }
        if self.block_test_file_access(cx) {
            return;
        }
        if cfg!(debug_assertions) && !self.settings.ui_settings.allow_external_files {
            self.set_status(
                "Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files.",
            );
            cx.notify();
            return;
        }
        if self.import_progress.is_some() || self.has_staged_import_review() {
            self.set_status("Finish or cancel the current import first.");
            cx.notify();
            return;
        }
        let qid = self.active_queue_id();
        if qid.is_empty() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Video Folder to Scan".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let label = paths[0].to_string_lossy().to_string();
            let _ = this.update(cx, |app, cx| {
                if Self::review_before_import() {
                    app.start_staged_import_scan(qid, paths, cx);
                } else {
                    app.start_real_import(qid, paths, label, true, cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn start_real_import(
        &mut self,
        qid: String,
        paths: Vec<std::path::PathBuf>,
        source_label: String,
        is_folder: bool,
        cx: &mut Context<Self>,
    ) {
        if self.staged_imports.contains_key(&qid) || self.import_progress.is_some() {
            self.set_error("Finish or cancel the current import first.");
            cx.notify();
            return;
        }
        let initial = ImportProgressSnapshot {
            queue_id: qid.clone(),
            source_label: source_label.clone(),
            phase: ImportPhase::ScanningFiles,
            dirs_scanned: 0,
            files_found: 0,
            skipped_existing: 0,
            hashed_done: 0,
            hashed_total: 0,
            probed_done: 0,
            probed_total: 0,
            current_item: source_label,
            canceled: false,
        };
        let progress_shared = Arc::new(Mutex::new(initial.clone()));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let in_flight = Arc::new(AtomicBool::new(true));

        self.import_progress = Some(initial);
        self.import_cancel = Some(cancel_flag.clone());
        self.import_poll_tick = 0;
        cx.notify();

        // Poll live import progress every 80ms so phase, counters, and progress bar stay smooth
        let prog_poll = progress_shared.clone();
        let flight_poll = in_flight.clone();
        cx.spawn(async move |this, cx| {
            while flight_poll.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if !flight_poll.load(Ordering::Relaxed) {
                    break;
                }
                let snap = prog_poll.lock().ok().map(|p| p.clone());
                let res = this.update(cx, |app, cx| {
                    if let Some(s) = snap {
                        app.import_progress = Some(s);
                    }
                    app.import_poll_tick = app.import_poll_tick.wrapping_add(1);
                    cx.notify();
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Run filesystem scan + parallel ffprobe + SQLite batch upsert off the UI thread
        let backend = self.backend.clone();
        let prog_bg = progress_shared;
        let cancel_bg = cancel_flag;
        let flight_bg = in_flight;
        let rows_generation = self.tab_rows_load_gen.get(&qid).copied();
        cx.spawn(async move |this, cx| {
            let qid_bg = qid.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let report = backend.import_real_paths_to_tab_with_progress(
                        &qid_bg,
                        &paths,
                        Some(prog_bg),
                        Some(cancel_bg),
                    )?;
                    let meta = backend.ui_meta_snapshot()?;
                    let rows = backend.load_tab_rows(&qid_bg)?;
                    Ok::<_, String>((report, meta, rows))
                })
                .await;
            flight_bg.store(false, Ordering::Relaxed);
            let _ = this.update(cx, |app, cx| {
                app.import_progress = None;
                app.import_cancel = None;
                app.record_bg_task_run("scan");
                app.record_bg_task_run("probing");
                match res {
                    Ok((report, meta, rows)) => {
                        app.finish_table_write(&qid, rows_generation, meta, rows, cx);
                        app.transcode.dismissed_pending_probes_banner_tabs.remove(&qid);
                        if report.canceled {
                            app.set_status(format!(
                                "Import canceled ({} dir(s) scanned).",
                                report.scanned_dirs
                            ));
                        } else if is_folder {
                            app.set_status(format!(
                                "Scanned {} ({} dir(s)) in {:.0} ms · +{} video(s) ({} probed, {} skipped).",
                                report.source_label,
                                report.scanned_dirs,
                                report.elapsed_ms,
                                format_thousands(report.added),
                                format_thousands(report.probed),
                                report.skipped_existing
                            ));
                        } else {
                            app.set_status(format!(
                                "Loaded +{} video(s) ({} probed, {} already in tab) in {:.0} ms.",
                                format_thousands(report.added),
                                format_thousands(report.probed),
                                report.skipped_existing,
                                report.elapsed_ms
                            ));
                        }
                    }
                    Err(err) => app.set_error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn render_import_progress_card(
        &self,
        prog: &ImportProgressSnapshot,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_canceling = self
            .import_cancel
            .as_ref()
            .map(|c| c.load(Ordering::Relaxed))
            .unwrap_or(false);

        let (step_idx, headline, right_metric) = match prog.phase {
            ImportPhase::ScanningFiles => (
                0usize,
                "Step 1 of 4 · Scanning folders for video files…".to_string(),
                format!(
                    "{} dir(s) · {} video(s) found",
                    format_thousands(prog.dirs_scanned),
                    format_thousands(prog.files_found),
                ),
            ),
            ImportPhase::QuickHashing => {
                let pct = if prog.hashed_total > 0 {
                    ((prog.hashed_done as f64 / prog.hashed_total as f64) * 100.0).clamp(0.0, 100.0)
                } else {
                    100.0
                };
                (
                    1usize,
                    format!(
                        "Step 2 of 4 · Quick hashing {}/{} files…",
                        format_thousands(prog.hashed_done),
                        format_thousands(prog.hashed_total),
                    ),
                    format!(
                        "{} / {} ({:.0}%)",
                        format_thousands(prog.hashed_done),
                        format_thousands(prog.hashed_total),
                        pct,
                    ),
                )
            }
            ImportPhase::ProbingMetadata => {
                let pct = if prog.probed_total > 0 {
                    ((prog.probed_done as f64 / prog.probed_total as f64) * 100.0).clamp(0.0, 100.0)
                } else {
                    100.0
                };
                (
                    2usize,
                    "Step 3 of 4 · Reading video metadata (ffprobe)…".to_string(),
                    format!(
                        "{} / {} ({:.0}%)",
                        format_thousands(prog.probed_done),
                        format_thousands(prog.probed_total),
                        pct,
                    ),
                )
            }
            ImportPhase::SavingCatalog => (
                3usize,
                "Step 4 of 4 · Saving videos to catalog…".to_string(),
                format!("{} video(s)", format_thousands(prog.files_found)),
            ),
        };

        let progress_ratio: Option<f32> = match prog.phase {
            ImportPhase::ScanningFiles => None,
            ImportPhase::QuickHashing => {
                if prog.hashed_total > 0 {
                    Some((prog.hashed_done as f32 / prog.hashed_total as f32).clamp(0.02, 1.0))
                } else {
                    Some(1.0)
                }
            }
            ImportPhase::ProbingMetadata => {
                if prog.probed_total > 0 {
                    Some((prog.probed_done as f32 / prog.probed_total as f32).clamp(0.02, 1.0))
                } else {
                    Some(1.0)
                }
            }
            ImportPhase::SavingCatalog => Some(1.0),
        };

        // Smoothly sliding indeterminate bar during directory walk
        let indet_left = ((self.import_poll_tick % 36) as f32 / 36.0) * 0.72;

        let current_prefix = match prog.phase {
            ImportPhase::ScanningFiles => "Scanning:",
            ImportPhase::QuickHashing => "Quick hashing:",
            ImportPhase::ProbingMetadata => "Probing:",
            ImportPhase::SavingCatalog => "Status:",
        };

        let steps = [
            (0usize, "1. Scan Files"),
            (1usize, "2. Quick Hash"),
            (2usize, "3. Read Metadata (ffprobe)"),
            (3usize, "4. Save Catalog"),
        ];

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::accent_border())
            // Header row: phase title + metric + Cancel button
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .min_w_0()
                            .child(lucide_icon(
                                match prog.phase {
                                    ImportPhase::ScanningFiles => IconName::FolderOpen,
                                    ImportPhase::QuickHashing => IconName::Activity,
                                    ImportPhase::ProbingMetadata => IconName::Activity,
                                    ImportPhase::SavingCatalog => IconName::Database,
                                },
                                14.0,
                                Palette::accent_text(),
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(headline),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child(right_metric),
                            )
                            .child(
                                div()
                                    .id("btn-cancel-import")
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .hover(|s| s.border_color(Palette::danger()))
                                    .text_xs()
                                    .text_color(if is_canceling {
                                        Palette::muted()
                                    } else {
                                        Palette::danger()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ref flag) = this.import_cancel {
                                            flag.store(true, Ordering::Relaxed);
                                            cx.notify();
                                        }
                                    }))
                                    .child(if is_canceling {
                                        "Canceling…"
                                    } else {
                                        "Cancel"
                                    }),
                            ),
                    ),
            )
            // 3-step pipeline pills
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(steps.into_iter().map(|(idx, label)| {
                        let is_done = idx < step_idx;
                        let is_active = idx == step_idx;
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded_full()
                            .text_xs()
                            .bg(if is_done {
                                Palette::ok_soft()
                            } else if is_active {
                                Palette::accent_soft()
                            } else {
                                Palette::surface_elevated()
                            })
                            .text_color(if is_done {
                                Palette::ok()
                            } else if is_active {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .when(is_done, |el| {
                                el.child(lucide_icon(IconName::Check, 10.5, Palette::ok()))
                            })
                            .when(is_active, |el| {
                                el.child(
                                    lucide_icon(IconName::RefreshCw, 10.5, Palette::accent_text())
                                        .with_animation(
                                            SharedString::from(format!("import-step-spin-{idx}")),
                                            Animation::new(Duration::from_millis(900)).repeat(),
                                            |icon, delta| {
                                                icon.rotate(radians(
                                                    delta * std::f32::consts::TAU,
                                                ))
                                            },
                                        ),
                                )
                            })
                            .child(label)
                    })),
            )
            // Progress bar track
            .child(
                div()
                    .relative()
                    .h(px(6.0))
                    .w_full()
                    .rounded_full()
                    .bg(Palette::canvas())
                    .overflow_hidden()
                    .map(|track| match progress_ratio {
                        Some(r) => track.child(
                            div()
                                .h_full()
                                .w(relative(r))
                                .rounded_full()
                                .bg(Palette::accent()),
                        ),
                        None => track.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(indet_left))
                                .w(relative(0.28))
                                .rounded_full()
                                .bg(Palette::accent()),
                        ),
                    }),
            )
            // Detail row: current item + skipped/source info
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .text_xs()
                    .text_color(Palette::muted())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .flex_1()
                            .min_w_0()
                            .child(div().flex_shrink_0().child(current_prefix))
                            .child(
                                div()
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(prog.current_item.clone()),
                            ),
                    )
                    .child(div().flex_shrink_0().child(if prog.skipped_existing > 0 {
                        format!(
                            "{} already in tab · {}",
                            format_thousands(prog.skipped_existing),
                            prog.source_label
                        )
                    } else {
                        prog.source_label.clone()
                    })),
            )
    }

    pub(in crate::ui) fn is_remove_source_armed(&self, source_path: &str) -> bool {
        self.armed_remove_source
            .as_ref()
            .is_some_and(|(p, at)| p == source_path && at.elapsed() < Duration::from_secs(4))
    }

    pub(in crate::ui) fn handle_remove_source_click(
        &mut self,
        qid: String,
        source_path: String,
        kind: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_remove_source_armed(&source_path) {
            self.armed_remove_source = None;
            self.start_remove_tab_source(qid, source_path, kind, cx);
            return;
        }
        let armed_path = source_path.clone();
        let armed_at = std::time::Instant::now();
        self.armed_remove_source = Some((source_path, armed_at));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |app, cx| {
                if app
                    .armed_remove_source
                    .as_ref()
                    .is_some_and(|(p, at)| p == &armed_path && *at == armed_at)
                {
                    app.armed_remove_source = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn start_remove_tab_source(
        &mut self,
        qid: String,
        source_path: String,
        kind: String,
        cx: &mut Context<Self>,
    ) {
        if qid.is_empty() || source_path.is_empty() {
            return;
        }
        self.set_status(format!("Removing {source_path} from tab…"));
        cx.notify();
        let backend = self.backend.clone();
        let qid_bg = qid.clone();
        let src_bg = source_path.clone();
        let kind_bg = kind.clone();
        let rows_generation = self.tab_rows_load_gen.get(&qid).copied();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let removed = backend.remove_tab_source(&qid_bg, &src_bg, &kind_bg)?;
                    let meta = backend.ui_meta_snapshot()?;
                    let rows = backend.load_tab_rows(&qid_bg)?;
                    Ok::<_, String>((removed, meta, rows))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                match res {
                    Ok((removed, meta, rows)) => {
                        if app.finish_table_write(&qid, rows_generation, meta, rows, cx) {
                            app.refresh_organize_overview(&qid);
                        }
                        app.set_status(if removed > 0 {
                            format!(
                                "Removed {} ({} {} removed from tab).",
                                source_path,
                                format_thousands(removed),
                                if removed == 1 { "item" } else { "items" }
                            )
                        } else {
                            format!("No removable items found for {source_path} (active jobs are skipped).")
                        });
                    }
                    Err(err) => {
                        app.set_error(format!("Remove folder failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn start_delta_rescan(
        &mut self,
        qid: String,
        target_source: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.is_rescanning || qid.is_empty() {
            return;
        }
        self.is_rescanning = true;
        self.rescan_progress_text = Some("Scanning folders…".to_string());
        let cancel = Arc::new(AtomicBool::new(false));
        self.delta_rescan_cancel = Some(cancel.clone());
        let rows_generation = self.tab_rows_load_gen.get(&qid).copied();
        cx.notify();
        let backend = self.backend.clone();
        let rescan_progress: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let progress_writer = rescan_progress.clone();
        let rescan_done = Arc::new(AtomicBool::new(false));
        let done_reader = rescan_done.clone();
        cx.spawn(async move |this, cx| {
            while !done_reader.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if done_reader.load(Ordering::Relaxed) {
                    break;
                }
                let latest = rescan_progress.lock().ok().and_then(|g| g.clone());
                if let Some(text) = latest {
                    let ok = this.update(cx, |app, cx| {
                        if app.is_rescanning && app.rescan_progress_text.as_deref() != Some(text.as_str()) {
                            app.rescan_progress_text = Some(text);
                            cx.notify();
                        }
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let qid_bg = qid.clone();
            let src_bg = target_source.clone();
            let cancel_bg = cancel.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let report = backend.delta_rescan_tab_source_with_control(
                        &qid_bg,
                        src_bg.as_deref(),
                        &cancel_bg,
                        move |ev| {
                            let text = if !ev.detail.is_empty() {
                                ev.detail.clone()
                            } else if !ev.stage.is_empty() {
                                format!("{} ({}%)", ev.stage, ev.percent)
                            } else {
                                "Rescanning folder…".to_string()
                            };
                            if let Ok(mut slot) = progress_writer.lock() {
                                *slot = Some(text);
                            }
                        },
                    )?;
                    let probe_err = if report.added > 0 || report.modified > 0 {
                        backend.resume_pending_probes(0).err()
                    } else {
                        None
                    };
                    let refresh_res = match backend.ui_meta_snapshot() {
                        Ok(meta) => match backend.load_tab_rows(&qid_bg) {
                            Ok(rows) => Ok((meta, rows)),
                            Err(e) => Err(e),
                        },
                        Err(e) => Err(e),
                    };
                    Ok::<_, String>((report, probe_err, refresh_res))
                })
                .await;
            rescan_done.store(true, Ordering::Relaxed);
            let _ = this.update(cx, |app, cx| {
                app.is_rescanning = false;
                app.rescan_progress_text = None;
                app.delta_rescan_cancel = None;
                app.record_bg_task_run("scan");
                match res {
                    Ok((report, probe_err, refresh_res)) => {
                        if app.meta.as_ref().is_some_and(|m| m.queues.iter().any(|q| q.id == qid)) {
                            app.queue_ui
                                .missing_source_job_ids_by_queue
                                .insert(qid.clone(), report.preserved_missing_job_ids.clone());
                        }
                        let refresh_err = match refresh_res {
                            Ok((meta, rows)) => {
                                app.finish_table_write(&qid, rows_generation, meta, rows, cx);
                                app.transcode.dismissed_pending_probes_banner_tabs.remove(&qid);
                                None
                            }
                            Err(e) => Some(e),
                        };
                        let mode_tag = if report.is_mock {
                            "Mock delta"
                        } else {
                            "Delta rescan"
                        };
                        let skipped_count = report.skipped_paths.len();
                        if let Some(ref rerr) = refresh_err {
                            app.set_error(format!(
                                "{mode_tag} completed (+{} new, {} modified, {} removed), but refreshing the table failed: {rerr}",
                                report.added, report.modified, report.removed
                            ));
                        } else if let Some(ref perr) = probe_err {
                            app.set_error(format!(
                                "{mode_tag} completed (+{} new, {} modified, {} removed), but resuming probes failed: {perr}",
                                report.added, report.modified, report.removed
                            ));
                        } else if skipped_count > 0 {
                            let first_skipped = report.skipped_paths[0].as_str();
                            let extra = if skipped_count > 1 {
                                format!(" (+{} more)", skipped_count - 1)
                            } else {
                                String::new()
                            };
                            if report.scanned_dirs == 0 {
                                app.set_error(format!(
                                    "{mode_tag}: all folders unavailable ({skipped_count} skipped: {first_skipped}{extra})."
                                ));
                            } else {
                                app.set_error(format!(
                                    "{mode_tag} partial ({:.1} ms): +{} new, {} modified, {} removed · {skipped_count} unavailable ({first_skipped}{extra}).",
                                    report.elapsed_ms,
                                    report.added,
                                    report.modified,
                                    report.removed,
                                ));
                            }
                        } else {
                            app.set_status(format!(
                                "{mode_tag} in {:.1} ms · +{} new, {} modified, {} removed · {} unchanged skipped ({} ffprobe calls, {}/{} dirs unchanged).",
                                report.elapsed_ms,
                                report.added,
                                report.modified,
                                report.removed,
                                format_thousands(report.unchanged_files),
                                report.probed_files,
                                report.unchanged_dirs,
                                report.scanned_dirs
                            ));
                        }
                    }
                    Err(_err) if cancel.load(Ordering::Relaxed) => {
                        app.set_status("Rescan stopped.");
                    }
                    Err(err) => {
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn cancel_delta_rescan(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.delta_rescan_cancel {
            cancel.store(true, Ordering::Relaxed);
            self.set_status("Stopping rescan…");
            cx.notify();
        }
    }

    pub(in crate::ui) fn review_before_import() -> bool {
        REVIEW_BEFORE_IMPORT.with(Cell::get)
    }

    pub(in crate::ui) fn toggle_review_before_import(&mut self, cx: &mut Context<Self>) {
        REVIEW_BEFORE_IMPORT.with(|c| c.set(!c.get()));
        cx.notify();
    }

    pub(in crate::ui) fn has_staged_import_review(&self) -> bool {
        self.staged_imports.contains_key(&self.active_queue_id())
    }

    pub(in crate::ui) fn start_staged_import_scan(
        &mut self,
        qid: String,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if qid.is_empty() || paths.is_empty() {
            return;
        }
        if self.staged_imports.contains_key(&qid) || self.import_progress.as_ref().is_some_and(|p| p.queue_id == qid) {
            self.set_error("Finish or cancel this tab’s current import first.");
            cx.notify();
            return;
        }
        let Some(tab) = self.meta.as_ref().and_then(|m| m.queues.iter().find(|t| t.id == qid)) else {
            self.set_error("The destination tab was closed.");
            cx.notify();
            return;
        };
        let recursive = tab.recursive_import;
        let dest_override = tab.destination_root.clone();
        self.staged_imports.insert(qid.clone(), StagedImportUiState {
            scanning: true,
            ..Default::default()
        });
        // The review card owns scan progress, counts and dismissal feedback.
        cx.notify();
        let backend = self.backend.clone();
        let qid_bg = qid.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.start_import_scan(
                        &qid_bg,
                        &paths,
                        Some(recursive),
                        dest_override.as_deref(),
                        Some(true),
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let Some(state) = app.staged_imports.get_mut(&qid) else { return; };
                match res {
                    Ok(scan) if state.stopping || scan.canceled || scan.items.is_empty() => {
                        let stopped = state.stopping || scan.canceled;
                        app.staged_imports.remove(&qid);
                        if !stopped {
                            app.set_status("No new video files found in selected paths.");
                        }
                    }
                    Ok(scan) => {
                        state.scanning = false;
                        for item in scan.items.iter().filter(|it| it.include && !it.duplicate_in_queue) {
                            if state.selected_paths.insert(item.source_path.clone()) {
                                state.selected_bytes = state.selected_bytes.saturating_add(item.input_bytes);
                            }
                        }
                        state.scan_result = Some(scan);
                    }
                    Err(err) => {
                        app.staged_imports.remove(&qid);
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn cancel_staged_import_review(&mut self, cx: &mut Context<Self>) {
        let qid = self.active_queue_id();
        let Some(state) = self.staged_imports.get_mut(&qid) else { return; };
        if state.scanning || state.committing {
            if state.stopping {
                return;
            }
            state.stopping = true;
            if !self.backend.cancel_tab_import(&qid) {
                // A click can beat the background worker’s registration.
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(100)).await;
                        let keep_waiting = this.update(cx, |app, _| {
                            app.staged_imports.get(&qid).is_some_and(|s| s.stopping)
                                && !app.backend.cancel_tab_import(&qid)
                        });
                        if !matches!(keep_waiting, Ok(true)) { break; }
                    }
                }).detach();
            }
        } else {
            self.staged_imports.remove(&qid);
        }
        cx.notify();
    }

    pub(in crate::ui) fn commit_staged_import_review(&mut self, cx: &mut Context<Self>) {
        let qid = self.active_queue_id();
        let Some(st) = self.staged_imports.get_mut(&qid) else { return; };
        if st.scanning || st.committing || st.stopping {
            return;
        }
        let payload = (|| {
            let scan = st.scan_result.as_ref()?;
            let items: Vec<CommitImportItem> = scan
                .items
                .iter()
                .filter(|it| st.selected_paths.contains(&it.source_path))
                .map(|it| CommitImportItem {
                    source_path: it.source_path.clone(),
                    source_rel_path: it.source_rel_path.clone(),
                    source_root: it.source_root.clone(),
                    destination_path: it.destination_path.clone(),
                    input_bytes: it.input_bytes,
                    probe: it.probe.clone(),
                    plan: it.plan.clone(),
                    unreadable_error: it.unreadable_error.clone(),
                })
                .collect();
            if items.is_empty() {
                return None;
            }
            st.committing = true;
            st.commit_progress = Some(media_shack_core::scanner::ImportScanProgress {
                phase: "fingerprinting".to_string(),
                discovered: items.len(),
                probed: 0,
                total: items.len(),
                current_file: String::new(),
            });
            Some((
                scan.destination_root.clone(),
                scan.recipe.clone(),
                items,
            ))
        })();
        let Some((dest_root, recipe, items)) = payload else {
            self.set_error("Select at least one video to commit.");
            cx.notify();
            return;
        };
        let rows_generation = self.tab_rows_load_gen.get(&qid).copied();
        cx.notify();
        let backend = self.backend.clone();
        let qid_bg = qid.clone();
        let shared_progress: Arc<Mutex<Option<media_shack_core::scanner::ImportScanProgress>>> =
            Arc::new(Mutex::new(None));
        let progress_writer = shared_progress.clone();
        let done_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done_reader = done_flag.clone();
        let qid_poll = qid.clone();
        cx.spawn(async move |this, cx| {
            while !done_reader.load(std::sync::atomic::Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if done_reader.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let latest = shared_progress.lock().ok().and_then(|g| g.clone());
                if let Some(prog) = latest {
                    let ok = this.update(cx, |app, cx| {
                        if let Some(state) = app.staged_imports.get_mut(&qid_poll) {
                            if state.committing {
                                state.commit_progress = Some(prog);
                                cx.notify();
                            }
                        }
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let added = backend.commit_staged_import_with_progress(
                        &qid_bg,
                        &dest_root,
                        recipe,
                        items,
                        move |prog| {
                            if let Ok(mut guard) = progress_writer.lock() {
                                *guard = Some(prog);
                            }
                        },
                    )?;
                    let refreshed = backend.ui_meta_snapshot().and_then(|meta| {
                        backend.load_tab_rows(&qid_bg).map(|rows| (meta, rows))
                    });
                    Ok::<_, String>((added.len(), refreshed))
                })
                .await;
            done_flag.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = this.update(cx, |app, cx| {
                match res {
                    Ok((count, refreshed)) => {
                        app.staged_imports.remove(&qid);
                        app.transcode.dismissed_pending_probes_banner_tabs.remove(&qid);
                        match refreshed {
                            Ok((meta, rows)) => {
                                app.finish_table_write(&qid, rows_generation, meta, rows, cx);
                            }
                            Err(error) => {
                                app.reload_meta_only(cx);
                                app.set_error(format!("Imported {count} videos. Could not refresh the list: {error}"));
                            }
                        }
                    }
                    Err(error) => {
                        let canceled = app.staged_imports.get(&qid).is_some_and(|s| s.stopping)
                            && error.to_lowercase().contains("cancel");
                        if let Some(state) = app.staged_imports.get_mut(&qid) {
                            state.committing = false;
                            state.commit_progress = None;
                            state.stopping = false;
                        }
                        if !canceled { app.set_error(error); }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn trigger_resume_pending_probes(&mut self, cx: &mut Context<Self>) {
        if RESUMING_PROBES.with(Cell::get) {
            return;
        }
        RESUMING_PROBES.with(|c| c.set(true));
        self.set_status("Resuming pending ffprobe metadata scans…");
        cx.notify();
        let backend = self.backend.clone();
        let qid = self.active_queue_id();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.resume_pending_probes(0) })
                .await;
            let _ = this.update(cx, |app, cx| {
                RESUMING_PROBES.with(|c| c.set(false));
                match res {
                    Ok(n) => {
                        if n == 0 && !qid.is_empty() {
                            app.transcode
                                .dismissed_pending_probes_banner_tabs
                                .insert(qid.clone());
                        }
                        app.set_status(if n > 0 {
                            format!(
                                "Resumed background ffprobe for {} pending video(s).",
                                format_thousands(n)
                            )
                        } else {
                            "All local videos are already probed or actively probing.".to_string()
                        });
                        if !qid.is_empty() {
                            app.ensure_tab_rows_loaded(&qid, true, cx);
                        }
                    }
                    Err(err) => app.set_error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn render_staged_import_review_card(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let qid = self.active_queue_id();
        let state = self.staged_imports.get(&qid)?;
        let stopping = state.stopping;
        if state.scanning {
            return Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::accent_border())
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .text_color(Palette::text())
                            .child(lucide_icon(
                                IconName::FolderOpen,
                                13.5,
                                Palette::accent_text(),
                            ))
                            .child("Scanning paths for staged import review…"),
                    )
                    .child(modal_btn_when(
                        "staged-imp-cancel-scan",
                        if stopping { "Stopping…" } else { "Cancel" },
                        false,
                        stopping.then_some("Waiting for the import to stop"),
                        cx.listener(|this, _, _, cx| {
                            this.cancel_staged_import_review(cx);
                        }),
                    ))
                    .into_any_element(),
            );
        }
        let scan = state.scan_result.as_ref()?;
        let total_items = scan.items.len();
        let sel_count = state.selected_paths.len();
        let sel_bytes = state.selected_bytes;
        let committing = state.committing;
        let locked = committing.then_some("Wait for this import to finish or cancel it");
        let page = review::review_page("staged-import", total_items, state.page, 40, cx, move |app, index| {
            if let Some(state) = app.staged_imports.get_mut(&qid) {
                state.page = index;
            }
        });

        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::accent_border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(lucide_icon(
                                    IconName::FolderOpen,
                                    13.5,
                                    Palette::accent_text(),
                                ))
                                .child(format!(
                                    "Staged Import Review · {sel_count} / {total_items} selected ({})",
                                    format_bytes(sel_bytes)
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(modal_btn_when(
                                    "staged-imp-sel-all",
                                    "All",
                                    false,
                                    locked,
                                    cx.listener(|app, _, _, cx| {
                                        if let Some(st) = app.staged_imports.get_mut(&app.active_queue_id()) {
                                            if let Some(scan) = &st.scan_result {
                                                st.selected_paths = scan.items.iter().map(|i| i.source_path.clone()).collect();
                                                st.selected_bytes = scan.items.iter().map(|i| i.input_bytes).sum();
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn_when(
                                    "staged-imp-sel-none",
                                    "None",
                                    false,
                                    locked,
                                    cx.listener(|app, _, _, cx| {
                                        if let Some(st) = app.staged_imports.get_mut(&app.active_queue_id()) {
                                            st.selected_paths.clear();
                                            st.selected_bytes = 0;
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn_when(
                                    "staged-imp-cancel",
                                    if stopping { "Stopping…" } else { "Cancel" },
                                    false,
                                    stopping.then_some("Waiting for the import to stop"),
                                    cx.listener(|this, _, _, cx| this.cancel_staged_import_review(cx)),
                                ))
                                .child(modal_btn_when(
                                    "staged-imp-commit",
                                    if committing { "Importing…".to_string() } else { format!("Import {sel_count} Videos") },
                                    true,
                                    locked.or((sel_count == 0).then_some("Select at least one video")),
                                    cx.listener(|this, _, _, cx| this.commit_staged_import_review(cx)),
                                )),
                        ),
                )
                .when(committing, |el| {
                    let prog = state.commit_progress.as_ref();
                    let done = prog.map(|p| p.probed).unwrap_or(0);
                    let total = prog.map(|p| p.total).unwrap_or(sel_count);
                    let phase_str = prog.map(|p| p.phase.as_str()).unwrap_or("fingerprinting");
                    let pct = if total > 0 {
                        ((done as f32 / total as f32) * 100.0).clamp(0.0, 100.0)
                    } else {
                        0.0
                    };
                    let label = if phase_str == "saving" {
                        format!("Saving {total} files to queue…")
                    } else if total > 0 {
                        format!(
                            "Quick hashing {}/{} files ({:.0}%)",
                            format_thousands(done),
                            format_thousands(total),
                            pct
                        )
                    } else {
                        "Importing files…".to_string()
                    };
                    let current_file = prog
                        .map(|p| p.current_file.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("");
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .child(label)
                                    .when(!current_file.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .max_w(px(320.0))
                                                .truncate()
                                                .text_color(Palette::muted())
                                                .child(current_file.to_string()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded(px(2.0))
                                    .bg(Palette::border())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(if phase_str == "saving" {
                                                1.0
                                            } else if total > 0 {
                                                (done as f32 / total as f32).clamp(0.02, 1.0)
                                            } else {
                                                0.15
                                            }))
                                            .bg(Palette::accent()),
                                    ),
                            ),
                    )
                })
                .children(page.controls)
                .child(
                    div()
                        .id("staged-imp-rows")
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .children(page.rows.map(|i| {
                            let item = &scan.items[i];
                            let bytes = item.input_bytes;
                            let checked = state.selected_paths.contains(&item.source_path);
                            let sp = item.source_path.clone();
                            div()
                                .id(ElementId::Name(format!("staged-imp-row:{sp}").into()))
                                .tooltip(shell_tooltip(sp.clone()))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(Palette::canvas())
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(checkbox(
                                            SharedString::from(format!("staged-imp-cb-{i}")),
                                            checked,
                                            cx.listener(move |app, _, _, cx| {
                                                if let Some(st) = app.staged_imports.get_mut(&app.active_queue_id()) {
                                                    if st.committing { return; }
                                                    if st.selected_paths.remove(&sp) {
                                                        st.selected_bytes = st.selected_bytes.saturating_sub(bytes);
                                                    } else {
                                                        st.selected_paths.insert(sp.clone());
                                                        st.selected_bytes = st.selected_bytes.saturating_add(bytes);
                                                    }
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(item.source_rel_path.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(Palette::muted())
                                        .child(format_bytes(item.input_bytes)),
                                )
                        })),
                )
                .into_any_element(),
        )
    }

    pub(in crate::ui) fn render_pending_probes_banner(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.import_progress.is_some() {
            return None;
        }
        let active_qid = self.active_queue_id();
        if self
            .transcode
            .dismissed_pending_probes_banner_tabs
            .contains(&active_qid)
        {
            return None;
        }
        let pending_count = self
            .active_rows()
            .map(|rows| rows.iter().filter(|r| r.needs_probe).count())?;
        if pending_count == 0 {
            return None;
        }
        let busy = RESUMING_PROBES.with(Cell::get);
        let qid_dismiss = active_qid;
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_color(Palette::muted())
                        .child(lucide_icon(
                            IconName::Activity,
                            12.5,
                            Palette::accent_text(),
                        ))
                        .child(format!(
                            "{} video(s) pending media probe metadata",
                            format_thousands(pending_count)
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(modal_btn(
                            "btn-resume-pending-probes",
                            if busy { "Probing…" } else { "Resume Probes" },
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.trigger_resume_pending_probes(cx);
                            }),
                        ))
                        .child(
                            div()
                                .id("bn-dismiss-pending-probes")
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(20.0))
                                .h(px(20.0))
                                .rounded(px(5.0))
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .tooltip(shell_tooltip("Dismiss"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.transcode
                                        .dismissed_pending_probes_banner_tabs
                                        .insert(qid_dismiss.clone());
                                    cx.notify();
                                }))
                                .child(lucide_icon(IconName::X, 12.0, Palette::muted())),
                        ),
                )
                .into_any_element(),
        )
    }
}
