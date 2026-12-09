use super::helpers::*;
use super::MediaShackApp;
use crate::backend::{Backend, ImportPhase, ImportProgressSnapshot};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
                    self.filter.cached_filtered_indices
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

    pub(in crate::ui) fn refresh_tab_drive_status(&mut self, queue_id: &str, cx: &mut Context<Self>) {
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
        if cfg!(debug_assertions) && !self.settings.ui_settings.allow_external_files {
            self.status_message = Some(
                "Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        if self.import_progress.is_some() {
            self.status_message = Some("An import is already in progress.".to_string());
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
                app.start_real_import(qid, paths, label, false, cx);
            });
        })
        .detach();
    }

    pub(in crate::ui) fn trigger_add_folder(&mut self, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) && !self.settings.ui_settings.allow_external_files {
            self.status_message = Some(
                "Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        if self.import_progress.is_some() {
            self.status_message = Some("An import is already in progress.".to_string());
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
                app.start_real_import(qid, paths, label, true, cx);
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
        let initial = ImportProgressSnapshot {
            queue_id: qid.clone(),
            source_label: source_label.clone(),
            phase: ImportPhase::ScanningFiles,
            dirs_scanned: 0,
            files_found: 0,
            skipped_existing: 0,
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
        self.status_message = None;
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
                        app.transcode.active_progress = meta.active_progress.clone();
                        app.meta = Some(meta);
                        app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                        app.last_from_cache = false;
                        app.rebuild_filtered_cache();
        app.ensure_posters_warmed_for_active_tab(cx);
                        if report.canceled {
                            app.status_message = Some(format!(
                                "Import canceled ({} dir(s) scanned).",
                                report.scanned_dirs
                            ));
                        } else if is_folder {
                            app.status_message = Some(format!(
                                "Scanned {} ({} dir(s)) in {:.0} ms · +{} video(s) ({} probed, {} skipped).",
                                report.source_label,
                                report.scanned_dirs,
                                report.elapsed_ms,
                                format_thousands(report.added),
                                format_thousands(report.probed),
                                report.skipped_existing
                            ));
                        } else {
                            app.status_message = Some(format!(
                                "Loaded +{} video(s) ({} probed, {} already in tab) in {:.0} ms.",
                                format_thousands(report.added),
                                format_thousands(report.probed),
                                report.skipped_existing,
                                report.elapsed_ms
                            ));
                        }
                    }
                    Err(err) => app.status_message = Some(err),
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
                "Step 1 of 3 · Scanning folders for video files…".to_string(),
                format!(
                    "{} dir(s) · {} video(s) found",
                    format_thousands(prog.dirs_scanned),
                    format_thousands(prog.files_found),
                ),
            ),
            ImportPhase::ProbingMetadata => {
                let pct = if prog.probed_total > 0 {
                    ((prog.probed_done as f64 / prog.probed_total as f64) * 100.0).clamp(0.0, 100.0)
                } else {
                    100.0
                };
                (
                    1usize,
                    "Step 2 of 3 · Reading video metadata (ffprobe)…".to_string(),
                    format!(
                        "{} / {} ({:.0}%)",
                        format_thousands(prog.probed_done),
                        format_thousands(prog.probed_total),
                        pct,
                    ),
                )
            }
            ImportPhase::SavingCatalog => (
                2usize,
                "Step 3 of 3 · Saving videos to catalog…".to_string(),
                format!("{} video(s)", format_thousands(prog.files_found)),
            ),
        };

        let progress_ratio: Option<f32> = match prog.phase {
            ImportPhase::ScanningFiles => None,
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
            ImportPhase::ProbingMetadata => "Probing:",
            ImportPhase::SavingCatalog => "Status:",
        };

        let steps = [
            (0usize, "1. Scan Files"),
            (1usize, "2. Read Metadata (ffprobe)"),
            (2usize, "3. Save Catalog"),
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
                                    .cursor_pointer()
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
        self.status_message = Some(format!("Removing {source_path} from tab…"));
        cx.notify();
        let backend = self.backend.clone();
        let qid_bg = qid.clone();
        let src_bg = source_path.clone();
        let kind_bg = kind.clone();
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
                        let remaining_ids: std::collections::HashSet<String> =
                            rows.iter().map(|r| r.id.clone()).collect();
                        app.selected_ids.retain(|id| remaining_ids.contains(id));
                        app.transcode.active_progress = meta.active_progress.clone();
                        app.meta = Some(meta);
                        app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                        app.last_from_cache = false;
                        app.rebuild_filtered_cache();
                        app.refresh_organize_overview(&qid);
                        app.status_message = Some(if removed > 0 {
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
                        app.status_message = Some(format!("Remove folder failed: {err}"));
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
        self.status_message = Some(match target_source.as_deref() {
            Some(p) => format!("Rescanning {p}…"),
            None => "Running incremental delta rescan…".to_string(),
        });
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let qid_bg = qid.clone();
            let src_bg = target_source.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let report = backend.delta_rescan_tab_source(&qid_bg, src_bg.as_deref())?;
                    let meta = backend.ui_meta_snapshot()?;
                    let rows = backend.load_tab_rows(&qid_bg)?;
                    Ok::<_, String>((report, meta, rows))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.is_rescanning = false;
                app.record_bg_task_run("scan");
                match res {
                    Ok((report, meta, rows)) => {
                        app.queue_ui
                            .missing_source_job_ids_by_queue
                            .insert(qid.clone(), report.preserved_missing_job_ids.clone());
                        app.transcode.active_progress = meta.active_progress.clone();
                        app.meta = Some(meta);
                        app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                        app.last_from_cache = false;
                        app.rebuild_filtered_cache();
        app.ensure_posters_warmed_for_active_tab(cx);
                        let mode_tag = if report.is_mock {
                            "Mock delta"
                        } else {
                            "Delta rescan"
                        };
                        app.status_message = Some(format!(
                            "{mode_tag} in {:.1} ms · +{} new, {} modified, {} missing · {} unchanged skipped ({} ffprobe calls, {}/{} dirs unchanged).",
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
                    Err(err) => {
                        app.status_message = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
