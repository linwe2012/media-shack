use super::{MediaShackApp, SidebarTab};
use crate::models::{CleanupOutcome, JobStatus};
use crate::ui::components::{dropdown_menu_header, dropdown_menu_surface};
use crate::ui::theme::Palette;
use gpui_kit::*;

#[derive(Debug, Clone)]
pub(in crate::ui) enum ContextMenuTarget {
    /// Video row / card in Explore, Transcode (list or gallery), or Organize list.
    TabJob {
        job_id: String,
        job_ix: Option<usize>,
        batch_ids: Vec<String>,
    },
    /// Job row in Queue page (flat table or grouped variant view).
    QueueJob {
        job_id: String,
        batch_ids: Vec<String>,
    },
    /// Asset row in Catalog Library.
    LibraryAsset {
        file_key: String,
        filename: String,
        source_path: String,
        batch_keys: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct ContextMenuState {
    pub(in crate::ui) x: f32,
    pub(in crate::ui) y: f32,
    pub(in crate::ui) target: ContextMenuTarget,
}

type CtxActionFn = Box<dyn Fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>) + 'static>;

enum CtxEntry {
    Separator,
    Action {
        id: &'static str,
        label: SharedString,
        danger: bool,
        on_select: CtxActionFn,
    },
}

impl CtxEntry {
    fn action(
        id: &'static str,
        label: impl Into<SharedString>,
        danger: bool,
        on_select: impl Fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>) + 'static,
    ) -> Self {
        Self::Action {
            id,
            label: label.into(),
            danger,
            on_select: Box::new(on_select),
        }
    }
}

fn file_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else {
        "Show in Explorer"
    }
}

impl MediaShackApp {
    fn dismiss_other_menus(&mut self) {
        self.queue_ui.open_menu_job_id = None;
        self.queue_ui.priority_menu_open = false;
        self.queue_ui.cols_menu_open = false;
        self.queue_ui.more_menu_open = false;
        self.forward_menu_open = false;
        self.transcode.enc_actions_menu_open = false;
        self.transcode.metric_bar_menu_open = false;
        self.transcode.tune_menu_open = false;
        self.transcode.aq_menu_open = false;
        self.transcode.custom_flags_menu_open = false;
    }

    pub(in crate::ui) fn open_tab_job_context_menu(
        &mut self,
        pos: Point<Pixels>,
        job_id: String,
        job_ix: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_other_menus();
        let mut batch_ids = Vec::new();
        if self.selected_ids.len() > 1 && self.selected_ids.contains(&job_id) {
            if let Some(rows) = self.active_rows() {
                for &ix in &self.filter.cached_filtered_indices {
                    if let Some(row) = rows.get(ix) {
                        if self.selected_ids.contains(&row.id) {
                            batch_ids.push(row.id.clone());
                        }
                    }
                }
            }
            if batch_ids.len() <= 1 {
                batch_ids = self.selected_ids.iter().cloned().collect();
            }
        } else {
            self.selected_job_id = Some(job_id.clone());
            self.selected_job_index = job_ix.or_else(|| {
                self.active_rows()
                    .and_then(|rows| rows.iter().position(|r| r.id == job_id))
            });
            self.ensure_detail_job_loaded(&job_id, cx);
            self.sync_inline_preview_for_selected(cx);
        }

        self.context_menu = Some(ContextMenuState {
            x: f32::from(pos.x),
            y: f32::from(pos.y),
            target: ContextMenuTarget::TabJob {
                job_id,
                job_ix,
                batch_ids,
            },
        });
        cx.notify();
    }

    pub(in crate::ui) fn open_queue_job_context_menu(
        &mut self,
        pos: Point<Pixels>,
        job_id: String,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_other_menus();
        let mut batch_ids = Vec::new();
        if self.transcode.queue_checked_ids.len() > 1
            && self.transcode.queue_checked_ids.contains(&job_id)
        {
            let qid = self.active_queue_id();
            if let Some(jobs) = self.queue_ui.queued_jobs_cache.get(&qid) {
                for j in jobs.iter() {
                    if self.transcode.queue_checked_ids.contains(&j.id) {
                        batch_ids.push(j.id.clone());
                    }
                }
            }
            if batch_ids.len() <= 1 {
                batch_ids = self.transcode.queue_checked_ids.iter().cloned().collect();
            }
        } else {
            self.selected_job_id = Some(job_id.clone());
            if let Some(rows) = self.active_rows() {
                self.selected_job_index = rows.iter().position(|r| r.id == job_id);
            }
            self.ensure_detail_job_loaded(&job_id, cx);
            self.sync_inline_preview_for_selected(cx);
        }

        self.context_menu = Some(ContextMenuState {
            x: f32::from(pos.x),
            y: f32::from(pos.y),
            target: ContextMenuTarget::QueueJob { job_id, batch_ids },
        });
        cx.notify();
    }

    pub(in crate::ui) fn open_library_context_menu(
        &mut self,
        pos: Point<Pixels>,
        file_key: String,
        filename: String,
        source_path: String,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_other_menus();
        let batch_keys = if self.library_ui.selected_keys.len() > 1
            && self.library_ui.selected_keys.contains(&file_key)
        {
            self.library_ui.selected_keys.iter().cloned().collect()
        } else {
            self.library_ui.active_key = Some(file_key.clone());
            self.library_ui.active_detail = self.backend.catalog_get_asset_detail(&file_key).ok();
            Vec::new()
        };

        self.context_menu = Some(ContextMenuState {
            x: f32::from(pos.x),
            y: f32::from(pos.y),
            target: ContextMenuTarget::LibraryAsset {
                file_key,
                filename,
                source_path,
                batch_keys,
            },
        });
        cx.notify();
    }

    pub(in crate::ui) fn render_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.context_menu.as_ref()?;
        let (header, entries) = match &state.target {
            ContextMenuTarget::TabJob {
                job_id,
                job_ix,
                batch_ids,
            } => self.build_tab_job_menu(job_id, *job_ix, batch_ids),
            ContextMenuTarget::QueueJob { job_id, batch_ids } => {
                self.build_queue_job_menu(job_id, batch_ids)
            }
            ContextMenuTarget::LibraryAsset {
                file_key,
                filename,
                source_path,
                batch_keys,
            } => self.build_library_asset_menu(file_key, filename, source_path, batch_keys),
        };

        if entries.is_empty() {
            return None;
        }

        let item_count = entries
            .iter()
            .filter(|e| matches!(e, CtxEntry::Action { .. }))
            .count();
        let sep_count = entries.len().saturating_sub(item_count);
        let menu_w = 256.0f32;
        let est_h = (36.0 + item_count as f32 * 28.0 + sep_count as f32 * 7.0).min(460.0);
        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(320.0);
        let vh = f32::from(vp.height).max(240.0);
        let pos_x = if state.x + menu_w + 10.0 > vw {
            (state.x - menu_w).clamp(8.0, (vw - menu_w - 8.0).max(8.0))
        } else {
            state.x.max(8.0)
        };
        let pos_y = if state.y + est_h + 10.0 > vh {
            (state.y - est_h).clamp(8.0, (vh - est_h - 8.0).max(8.0))
        } else {
            state.y.max(8.0)
        };

        let mut surface = dropdown_menu_surface(menu_w)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .border_b_1()
                    .border_color(Palette::border())
                    .pb(px(3.0))
                    .mb(px(2.0))
                    .child(dropdown_menu_header(header)),
            );

        for (idx, entry) in entries.into_iter().enumerate() {
            match entry {
                CtxEntry::Separator => {
                    surface = surface.child(div().h(px(1.0)).my(px(2.0)).bg(Palette::border()));
                }
                CtxEntry::Action {
                    id,
                    label,
                    danger,
                    on_select,
                } => {
                    surface = surface.child(
                        div()
                            .id(SharedString::from(format!("ctx-{idx}-{id}")))
                            .flex()
                            .items_center()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(if danger {
                                Palette::danger()
                            } else {
                                Palette::text()
                            })
                            .hover(move |s| {
                                s.bg(if danger {
                                    Palette::danger_soft()
                                } else {
                                    Palette::hover_bg()
                                })
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.context_menu = None;
                                on_select(this, window, cx);
                            }))
                            .child(label),
                    );
                }
            }
        }

        Some(
            deferred(div().absolute().left(px(pos_x)).top(px(pos_y)).child(surface))
                .with_priority(5)
                .into_any_element(),
        )
    }

    fn build_tab_job_menu(
        &self,
        job_id: &str,
        job_ix: Option<usize>,
        batch_ids: &[String],
    ) -> (String, Vec<CtxEntry>) {
        if batch_ids.len() > 1 {
            let count = batch_ids.len();
            let header = format!("{count} videos selected");
            let ids_start = batch_ids.to_vec();
            let ids_fwd = batch_ids.to_vec();
            let ids_pg = batch_ids.to_vec();
            let ids_del = batch_ids.to_vec();
            let ids_rem = batch_ids.to_vec();
            let entries = vec![
                CtxEntry::action(
                    "batch-start",
                    format!("Start / Add {count} to Queue"),
                    false,
                    move |this, _, cx| {
                        let qid = this.active_queue_id();
                        if !qid.is_empty() {
                            this.run_enqueue_with_consent(&qid, &ids_start, None, cx);
                        }
                    },
                ),
                CtxEntry::action(
                    "batch-forward",
                    format!("Forward {count} to Tab…"),
                    false,
                    move |this, _, cx| {
                        this.selected_ids = ids_fwd.iter().cloned().collect();
                        this.persist_selected_ids();
                        this.forward_menu_open = true;
                        cx.notify();
                    },
                ),
                CtxEntry::action(
                    "batch-send-playground",
                    format!("Send {count} to Playground"),
                    false,
                    move |this, _, cx| {
                        let paths: Vec<String> = this
                            .active_rows()
                            .map(|rows| {
                                let id_set: std::collections::HashSet<&str> =
                                    ids_pg.iter().map(|s| s.as_str()).collect();
                                rows.iter()
                                    .filter(|r| {
                                        id_set.contains(r.id.as_str())
                                            && !r.source_path.is_empty()
                                            && !r.source_path.starts_with("mock://")
                                    })
                                    .map(|r| r.source_path.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        this.playground_add_sources_and_open(paths, cx);
                    },
                ),
                CtxEntry::action("batch-clear", "Clear Selection", false, |this, _, cx| {
                    this.selected_ids.clear();
                    this.last_checked_anchor = None;
                    this.persist_selected_ids();
                    cx.notify();
                }),
                CtxEntry::Separator,
                CtxEntry::action(
                    "batch-delete-src",
                    format!("Delete {count} Source Video(s)…"),
                    true,
                    move |this, _, cx| {
                        this.open_delete_source_modal(ids_del.clone(), cx);
                    },
                ),
                CtxEntry::action(
                    "batch-remove-tab",
                    format!("Remove {count} from Tab"),
                    true,
                    move |this, _, cx| {
                        match this.backend.remove_pending_jobs(&ids_rem) {
                            Ok(n) => {
                                for id in &ids_rem {
                                    this.selected_ids.remove(id);
                                }
                                this.persist_selected_ids();
                                this.set_status(format!("Removed {n} item(s) from tab."));
                                let qid = this.active_queue_id();
                                this.reload_meta_only(cx);
                                this.ensure_tab_rows_loaded(&qid, true, cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
            ];
            return (header, entries);
        }

        let Some(row) = self
            .active_rows()
            .and_then(|rows| rows.iter().find(|r| r.id == job_id).cloned())
        else {
            return (String::new(), Vec::new());
        };

        let header = row.filename_ref().to_string();
        let is_mock = row.source_path.starts_with("mock://");
        let is_busy = matches!(
            row.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        let mut entries = Vec::new();

        let id_insp = row.id.clone();
        entries.push(CtxEntry::action(
            "inspect",
            "Inspect Details",
            false,
            move |this, _, cx| {
                this.selected_job_id = Some(id_insp.clone());
                this.selected_job_index = job_ix.or_else(|| {
                    this.active_rows()
                        .and_then(|rows| rows.iter().position(|r| r.id == id_insp))
                });
                this.sidebar_tab = SidebarTab::JobDetails;
                this.sidebar_open = true;
                this.ensure_detail_job_loaded(&id_insp, cx);
                this.sync_inline_preview_for_selected(cx);
                cx.notify();
            },
        ));

        if !is_mock {
            let id_prev = row.id.clone();
            entries.push(CtxEntry::action(
                "preview-popup",
                "Open Video Preview",
                false,
                move |this, _, cx| {
                    this.selected_job_id = Some(id_prev.clone());
                    this.ensure_detail_job_loaded(&id_prev, cx);
                    this.preview.preview_popup_open = true;
                    this.sync_inline_preview_for_selected(cx);
                    cx.notify();
                },
            ));
        }

        if row.status == JobStatus::Completed && !is_mock {
            let id_cmp = row.id.clone();
            entries.push(CtxEntry::action(
                "compare",
                "Delta (Compare Output)",
                false,
                move |this, _, cx| {
                    this.open_preview_compare_for_job(&id_cmp, cx);
                },
            ));
        }

        if matches!(row.status, JobStatus::Listed | JobStatus::Ready) {
            let id_enq = row.id.clone();
            entries.push(CtxEntry::action(
                "enqueue-single",
                "Add to Queue & Start",
                false,
                move |this, _, cx| {
                    let qid = this.active_queue_id();
                    if !qid.is_empty() {
                        this.run_enqueue_with_consent(&qid, std::slice::from_ref(&id_enq), None, cx);
                    }
                },
            ));
        } else if matches!(
            row.status,
            JobStatus::Failed | JobStatus::Interrupted | JobStatus::Canceled | JobStatus::NeedsAttention
        ) {
            let id_ret = row.id.clone();
            entries.push(CtxEntry::action(
                "retry-single",
                "Retry Job",
                false,
                move |this, _, cx| {
                    match this.backend.retry_jobs(std::slice::from_ref(&id_ret)) {
                        Ok(_) => {
                            this.set_status("Queued job for retry.");
                            this.reload_active_queue_data(cx);
                        }
                        Err(e) => this.set_error(e),
                    }
                    cx.notify();
                },
            ));
        }

        if !is_mock {
            let sp_rev = row.source_path.clone();
            entries.push(CtxEntry::action(
                "reveal-source",
                reveal_label(),
                false,
                move |this, _, cx| {
                    if let Err(e) = this.backend.reveal_output(&sp_rev) {
                        this.set_error(e);
                    }
                    cx.notify();
                },
            ));

            let fname_copy = header.clone();
            entries.push(CtxEntry::action(
                "copy-filename",
                "Copy File Name",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(fname_copy.clone()));
                    this.set_status("Copied file name.");
                    cx.notify();
                },
            ));

            let sp_copy = row.source_path.clone();
            entries.push(CtxEntry::action(
                "copy-path",
                "Copy Source Path",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(sp_copy.clone()));
                    this.set_status("Copied source path.");
                    cx.notify();
                },
            ));

            let id_probe = row.id.clone();
            entries.push(CtxEntry::action(
                "reload-probe",
                "Reload ffprobe Metadata",
                false,
                move |this, _, cx| {
                    match this.backend.reload_ffprobe_for_job(&id_probe) {
                        Ok(()) => {
                            this.transcode.detail_job_id = None;
                            this.ensure_detail_job_loaded(&id_probe, cx);
                            let qid = this.active_queue_id();
                            this.ensure_tab_rows_loaded(&qid, true, cx);
                            this.set_status("Reloaded ffprobe metadata.");
                        }
                        Err(e) => this.set_error(e),
                    }
                    cx.notify();
                },
            ));
        }

        let id_fwd = row.id.clone();
        entries.push(CtxEntry::action(
            "forward-single",
            "Forward to Tab…",
            false,
            move |this, _, cx| {
                this.selected_ids.insert(id_fwd.clone());
                this.persist_selected_ids();
                this.forward_menu_open = true;
                cx.notify();
            },
        ));

        if !is_mock {
            let sp_pg = row.source_path.clone();
            entries.push(CtxEntry::action(
                "send-playground",
                "Send to Playground",
                false,
                move |this, _, cx| {
                    this.playground_add_sources_and_open(vec![sp_pg.clone()], cx);
                },
            ));
        }

        if !is_busy {
            entries.push(CtxEntry::Separator);
            if !is_mock {
                let id_ren = row.id.clone();
                entries.push(CtxEntry::action(
                    "rename-source",
                    "Rename Source Video…",
                    false,
                    move |this, window, cx| {
                        this.open_rename_video_modal(id_ren.clone(), window, cx);
                    },
                ));
                let id_del = row.id.clone();
                entries.push(CtxEntry::action(
                    "delete-source",
                    "Delete Source Video…",
                    true,
                    move |this, _, cx| {
                        this.open_delete_source_modal(vec![id_del.clone()], cx);
                    },
                ));
            }
            let id_rem = row.id.clone();
            entries.push(CtxEntry::action(
                "remove-tab",
                "Remove from Tab",
                true,
                move |this, _, cx| {
                    match this
                        .backend
                        .remove_pending_jobs(std::slice::from_ref(&id_rem))
                    {
                        Ok(_) => {
                            this.selected_ids.remove(&id_rem);
                            this.persist_selected_ids();
                            let qid = this.active_queue_id();
                            this.reload_meta_only(cx);
                            this.ensure_tab_rows_loaded(&qid, true, cx);
                        }
                        Err(e) => this.set_error(e),
                    }
                    cx.notify();
                },
            ));
        }

        (header, entries)
    }

    fn build_queue_job_menu(
        &self,
        job_id: &str,
        batch_ids: &[String],
    ) -> (String, Vec<CtxEntry>) {
        if batch_ids.len() > 1 {
            let count = batch_ids.len();
            let header = format!("{count} queued jobs selected");
            let ids_retry = batch_ids.to_vec();
            let ids_stop = batch_ids.to_vec();
            let ids_rem = batch_ids.to_vec();
            let entries = vec![
                CtxEntry::action(
                    "qp-batch-retry",
                    format!("Retry {count} Jobs"),
                    false,
                    move |this, _, cx| {
                        match this.backend.retry_jobs(&ids_retry) {
                            Ok(n) => {
                                this.set_status(format!("Retried {n} job(s)."));
                                this.reload_active_queue_data(cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::action(
                    "qp-batch-stop",
                    format!("Stop {count} Jobs"),
                    false,
                    move |this, _, cx| {
                        let mut stopped = 0usize;
                        let mut last_err = None;
                        for id in &ids_stop {
                            match this.backend.cancel_job_file(id) {
                                Ok(()) => stopped += 1,
                                Err(e) => last_err = Some(e),
                            }
                        }
                        if stopped > 0 {
                            this.set_status(format!("Stopped {stopped} job(s)."));
                            this.reload_active_queue_data(cx);
                        } else if let Some(err) = last_err {
                            this.set_error(err);
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::action("qp-batch-clear", "Clear Selection", false, |this, _, cx| {
                    this.transcode.queue_checked_ids.clear();
                    this.transcode.queue_checked_anchor = None;
                    cx.notify();
                }),
                CtxEntry::Separator,
                CtxEntry::action(
                    "qp-batch-remove",
                    format!("Remove {count} from Queue"),
                    true,
                    move |this, _, cx| {
                        match this.backend.dequeue_jobs(&ids_rem) {
                            Ok(n) => {
                                for id in &ids_rem {
                                    this.transcode.queue_checked_ids.remove(id);
                                }
                                this.set_status(format!(
                                    "Removed {n} item(s) from Queue (still in Video List)."
                                ));
                                this.reload_active_queue_data(cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
            ];
            return (header, entries);
        }

        let qid = self.active_queue_id();
        let Some(job) = self
            .queue_ui
            .queued_jobs_cache
            .get(&qid)
            .and_then(|jobs| jobs.iter().find(|j| j.id == job_id))
            .cloned()
        else {
            return (String::new(), Vec::new());
        };

        let header = file_basename(if job.source_rel_path.is_empty() {
            &job.source_path
        } else {
            &job.source_rel_path
        })
        .to_string();
        let is_mock = job.source_path.starts_with("mock://");
        let is_busy = matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        let is_waiting = matches!(job.status, JobStatus::Ready | JobStatus::Queued);
        let is_stoppable = is_busy || is_waiting;
        let has_staged_partial = job
            .staged_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty());
        let has_deletable_output = job.status == JobStatus::Completed
            && job.cleanup_outcome != CleanupOutcome::Trashed
            && !job.destination_path.is_empty()
            && job.destination_path != job.source_path;
        let can_manage_source =
            !is_mock && !is_busy && job.cleanup_outcome != CleanupOutcome::Trashed;

        let mut entries = Vec::new();
        let jid_insp = job.id.clone();
        entries.push(CtxEntry::action(
            "qp-inspect",
            "Inspect Details",
            false,
            move |this, _, cx| {
                this.selected_job_id = Some(jid_insp.clone());
                if let Some(rows) = this.active_rows() {
                    this.selected_job_index = rows.iter().position(|r| r.id == jid_insp);
                }
                this.sidebar_tab = SidebarTab::JobDetails;
                this.sidebar_open = true;
                this.ensure_detail_job_loaded(&jid_insp, cx);
                this.sync_inline_preview_for_selected(cx);
                cx.notify();
            },
        ));

        if !is_mock && (job.status == JobStatus::Completed || has_staged_partial) {
            let j_cmp = job.clone();
            entries.push(CtxEntry::action(
                "qp-compare",
                if job.status == JobStatus::Completed {
                    "Delta (Compare Output)"
                } else {
                    "Compare Staged"
                },
                false,
                move |this, window, cx| {
                    this.handle_queue_row_overflow_action(&j_cmp, "compare", window, cx);
                },
            ));
        }

        if is_stoppable {
            let jid_stop = job.id.clone();
            entries.push(CtxEntry::action(
                "qp-stop",
                "Stop Job",
                false,
                move |this, _, cx| {
                    if let Err(e) = this.backend.cancel_job_file(&jid_stop) {
                        this.set_error(e);
                    } else {
                        this.reload_active_queue_data(cx);
                    }
                    cx.notify();
                },
            ));
        }

        if matches!(
            job.status,
            JobStatus::Failed
                | JobStatus::Interrupted
                | JobStatus::Canceled
                | JobStatus::NeedsAttention
                | JobStatus::BelowSavingsTarget
        ) {
            let jid_retry = job.id.clone();
            entries.push(CtxEntry::action(
                "qp-retry",
                "Retry Job",
                false,
                move |this, _, cx| {
                    match this.backend.retry_jobs(std::slice::from_ref(&jid_retry)) {
                        Ok(_) => this.reload_active_queue_data(cx),
                        Err(e) => this.set_error(e),
                    }
                    cx.notify();
                },
            ));
            if job.status == JobStatus::Failed && !job.recipe.tolerant_decode && !has_staged_partial
            {
                let j_tol = job.clone();
                entries.push(CtxEntry::action(
                    "qp-retry-tol",
                    "Retry Tolerant (skip corrupt frames)",
                    false,
                    move |this, window, cx| {
                        this.handle_queue_row_overflow_action(
                            &j_tol,
                            "retry-tolerant",
                            window,
                            cx,
                        );
                    },
                ));
            }
        }

        if job.status != JobStatus::Listed && job.status != JobStatus::BelowSavingsTarget {
            let j_req = job.clone();
            entries.push(CtxEntry::action(
                "qp-requeue",
                "Re-queue with current setup",
                false,
                move |this, window, cx| {
                    this.handle_queue_row_overflow_action(&j_req, "requeue", window, cx);
                },
            ));
        }

        if !is_mock {
            if job.cleanup_outcome != CleanupOutcome::Trashed {
                let j_src = job.clone();
                entries.push(CtxEntry::action(
                    "qp-rev-src",
                    "Reveal Original",
                    false,
                    move |this, window, cx| {
                        this.handle_queue_row_overflow_action(&j_src, "reveal-source", window, cx);
                    },
                ));
            }
            if job.status == JobStatus::Completed && !job.destination_path.is_empty() {
                let j_out = job.clone();
                entries.push(CtxEntry::action(
                    "qp-rev-out",
                    "Reveal Output",
                    false,
                    move |this, window, cx| {
                        this.handle_queue_row_overflow_action(&j_out, "reveal-output", window, cx);
                    },
                ));
            } else if has_staged_partial {
                let j_stg = job.clone();
                entries.push(CtxEntry::action(
                    "qp-rev-stg",
                    "Reveal Staged Output",
                    false,
                    move |this, window, cx| {
                        this.handle_queue_row_overflow_action(&j_stg, "reveal-staged", window, cx);
                    },
                ));
            }

            let fname_copy = header.clone();
            entries.push(CtxEntry::action(
                "qp-copy-filename",
                "Copy File Name",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(fname_copy.clone()));
                    this.set_status("Copied file name.");
                    cx.notify();
                },
            ));
            let src_copy = job.source_path.clone();
            entries.push(CtxEntry::action(
                "qp-copy-src",
                "Copy Source Path",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(src_copy.clone()));
                    this.set_status("Copied source path.");
                    cx.notify();
                },
            ));
            if !job.destination_path.is_empty() {
                let dst_copy = job.destination_path.clone();
                entries.push(CtxEntry::action(
                    "qp-copy-dst",
                    "Copy Output Path",
                    false,
                    move |this, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(dst_copy.clone()));
                        this.set_status("Copied output path.");
                        cx.notify();
                    },
                ));
            }
        }

        if has_deletable_output || can_manage_source || !is_busy || has_staged_partial {
            entries.push(CtxEntry::Separator);
        }

        if has_deletable_output {
            let j_dt = job.clone();
            entries.push(CtxEntry::action(
                "qp-del-out-trash",
                "Delete Output (Move to Trash)",
                true,
                move |this, window, cx| {
                    this.handle_queue_row_overflow_action(
                        &j_dt,
                        "delete-output-trash",
                        window,
                        cx,
                    );
                },
            ));
            let j_dp = job.clone();
            entries.push(CtxEntry::action(
                "qp-del-out-perm",
                "Delete Output Permanently",
                true,
                move |this, window, cx| {
                    this.handle_queue_row_overflow_action(
                        &j_dp,
                        "delete-output-perm",
                        window,
                        cx,
                    );
                },
            ));
        } else if has_staged_partial && !is_busy {
            let j_pt = job.clone();
            entries.push(CtxEntry::action(
                "qp-del-partial",
                "Delete Partial Output (Trash)",
                true,
                move |this, window, cx| {
                    this.handle_queue_row_overflow_action(
                        &j_pt,
                        "delete-output-trash",
                        window,
                        cx,
                    );
                },
            ));
        }

        if can_manage_source {
            let j_ren = job.clone();
            entries.push(CtxEntry::action(
                "qp-ren-src",
                "Rename Source Video…",
                false,
                move |this, window, cx| {
                    this.handle_queue_row_overflow_action(&j_ren, "rename-source", window, cx);
                },
            ));
            let j_del = job.clone();
            entries.push(CtxEntry::action(
                "qp-del-src",
                "Delete Source Video…",
                true,
                move |this, window, cx| {
                    this.handle_queue_row_overflow_action(&j_del, "delete-source", window, cx);
                },
            ));
        }

        if !is_busy {
            let j_rem = job.clone();
            let rem_label = if job.status == JobStatus::Completed {
                "Remove from Queue (Keep File)"
            } else {
                "Remove from Queue"
            };
            entries.push(CtxEntry::action(
                "qp-remove",
                rem_label,
                true,
                move |this, window, cx| {
                    this.handle_queue_row_overflow_action(&j_rem, "remove", window, cx);
                },
            ));
        }

        (header, entries)
    }

    fn build_library_asset_menu(
        &self,
        file_key: &str,
        filename: &str,
        source_path: &str,
        batch_keys: &[String],
    ) -> (String, Vec<CtxEntry>) {
        if batch_keys.len() > 1 {
            let count = batch_keys.len();
            let header = format!("{count} catalog items selected");
            let k_send = batch_keys.to_vec();
            let k_tags = batch_keys.to_vec();
            let k_side = batch_keys.to_vec();
            let k_int = batch_keys.to_vec();
            let entries = vec![
                CtxEntry::action(
                    "lib-batch-send",
                    format!("Send {count} to Current Tab"),
                    false,
                    move |this, _, cx| {
                        let qid = this.active_queue_id();
                        match this.backend.transcode_enqueue_from_catalog(&qid, &k_send) {
                            Ok(n) => {
                                this.set_status(format!(
                                    "Added {n} catalog video(s) to current tab."
                                ));
                                this.ensure_tab_rows_loaded(&qid, true, cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::action(
                    "lib-batch-verify",
                    format!("Verify Integrity ({count})"),
                    false,
                    move |this, _, cx| {
                        match this.backend.verify_files_integrity_batch(&k_int, false) {
                            Ok(task) => this.set_status(format!(
                                "Queued integrity verification for {} file(s) ({}).",
                                k_int.len(),
                                task.state
                            )),
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::action("lib-batch-tags", "Sync OS Tags", false, move |this, _, cx| {
                    match this.backend.metadata_sync_os_tags(&k_tags, "push") {
                        Ok(r) => this.set_status(format!("Synced OS tags for {} file(s).", r.len())),
                        Err(e) => this.set_error(e),
                    }
                    cx.notify();
                }),
                CtxEntry::action(
                    "lib-batch-sidecars",
                    "Export JSON/XMP Sidecars",
                    false,
                    move |this, _, cx| {
                        match this.backend.metadata_export_sidecars(&k_side) {
                            Ok(n) => this.set_status(format!("Exported sidecars for {n} file(s).")),
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::Separator,
                CtxEntry::action("lib-batch-clear", "Clear Selection", false, |this, _, cx| {
                    this.library_ui.selected_keys.clear();
                    this.library_ui.last_checked_anchor = None;
                    cx.notify();
                }),
            ];
            return (header, entries);
        }

        let header = filename.to_string();
        let fk_send = file_key.to_string();
        let fk_int = file_key.to_string();
        let fk_tags = file_key.to_string();
        let fk_side = file_key.to_string();
        let mut entries = vec![CtxEntry::action(
            "lib-send",
            "Send to Current Tab",
            false,
            move |this, _, cx| {
                let qid = this.active_queue_id();
                match this
                    .backend
                    .transcode_enqueue_from_catalog(&qid, std::slice::from_ref(&fk_send))
                {
                    Ok(n) => {
                        this.set_status(format!("Added {n} catalog video(s) to current tab."));
                        this.ensure_tab_rows_loaded(&qid, true, cx);
                    }
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            },
        )];

        if !source_path.is_empty() && !source_path.starts_with("mock://") {
            let sp_rev = source_path.to_string();
            entries.push(CtxEntry::action(
                "lib-reveal",
                reveal_label(),
                false,
                move |this, _, cx| {
                    if let Err(e) = this.backend.reveal_output(&sp_rev) {
                        this.set_error(e);
                    }
                    cx.notify();
                },
            ));
            let fname_copy = filename.to_string();
            entries.push(CtxEntry::action(
                "lib-copy-filename",
                "Copy File Name",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(fname_copy.clone()));
                    this.set_status("Copied file name.");
                    cx.notify();
                },
            ));
            let sp_copy = source_path.to_string();
            entries.push(CtxEntry::action(
                "lib-copy-path",
                "Copy Source Path",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(sp_copy.clone()));
                    this.set_status("Copied source path.");
                    cx.notify();
                },
            ));
        }

        entries.push(CtxEntry::action(
            "lib-verify",
            "Verify Integrity (Tracked)",
            false,
            move |this, _, cx| {
                match this
                    .backend
                    .verify_files_integrity_batch(std::slice::from_ref(&fk_int), false)
                {
                    Ok(task) => this.set_status(format!(
                        "Queued integrity verification ({}).",
                        task.state
                    )),
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            },
        ));
        entries.push(CtxEntry::action(
            "lib-tags",
            "Sync OS Tags",
            false,
            move |this, _, cx| {
                match this
                    .backend
                    .metadata_sync_os_tags(std::slice::from_ref(&fk_tags), "push")
                {
                    Ok(r) => this.set_status(format!("Synced OS tags for {} file(s).", r.len())),
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            },
        ));
        entries.push(CtxEntry::action(
            "lib-sidecars",
            "Export JSON/XMP Sidecars",
            false,
            move |this, _, cx| {
                match this
                    .backend
                    .metadata_export_sidecars(std::slice::from_ref(&fk_side))
                {
                    Ok(n) => this.set_status(format!("Exported sidecars for {n} file(s).")),
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            },
        ));

        (header, entries)
    }
}
