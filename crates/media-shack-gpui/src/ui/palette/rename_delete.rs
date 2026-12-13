use super::{DeleteOutputModalState, DeleteSourceModalState, DequeueJobsModalState, SaveNameKind};
use crate::models::JobStatus;
use crate::queue_ops::OutputRemovalProgress;
use crate::ui::app_shell::format_bytes_pub;
use crate::ui::components::progress_bar;
use std::sync::mpsc;
use std::time::Duration;
use uuid::Uuid;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{lucide_icon, modal_backdrop, modal_btn};
use crate::ui::queue_view::row_menu::job_has_deletable_output;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

fn output_removal_progress(progress: Option<&OutputRemovalProgress>) -> Div {
    let panel = div().flex().flex_col().gap(px(6.0)).text_xs().text_color(Palette::text());
    let Some(p) = progress else {
        return panel.child("Preparing…");
    };
    let status = if p.items > 1 && p.item > 0 {
        format!("{} ({}/{})", p.status, p.item, p.items)
    } else {
        p.status.to_string()
    };
    let mut panel = panel.child(status);
    let mut detail = String::new();
    if let Some(total) = p.pass_total.filter(|n| *n > 0 && p.pass_read <= *n) {
        panel = panel.child(progress_bar(p.pass_read as f32 / total as f32, 5.0, Palette::accent()));
        detail = format!("{} / {} this pass · ", format_bytes_pub(p.pass_read), format_bytes_pub(total));
    }
    if p.bytes_read > 0 {
        panel = panel.child(div().text_color(Palette::muted()).child(format!(
            "{detail}{} read in total", format_bytes_pub(p.bytes_read),
        )));
    }
    panel
}

impl MediaShackApp {
    // The background worker owns the sender. Drain bursts at a bounded UI
    // cadence and never paint an old request into a replacement dialog.
    fn watch_output_removal(
        operation_id: Uuid,
        cx: &mut Context<Self>,
    ) -> mpsc::Sender<OutputRemovalProgress> {
        let (tx, rx) = mpsc::channel::<OutputRemovalProgress>();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let first = match rx.try_recv() {
                    Ok(p) => p,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                };
                let latest = rx.try_iter().last().unwrap_or(first);
                let keep = this.update(cx, |app, cx| {
                    if let Some(m) = app.palette.delete_output_modal.as_mut()
                        .filter(|m| m.operation_id == operation_id && m.busy)
                    {
                        m.progress = Some(latest);
                    } else if let Some(m) = app.palette.dequeue_jobs_modal.as_mut()
                        .filter(|m| m.operation_id == operation_id && m.busy)
                    {
                        m.progress = Some(latest);
                    } else {
                        return false;
                    }
                    cx.notify();
                    true
                });
                if !keep.unwrap_or(false) {
                    break;
                }
            }
        }).detach();
        tx
    }

    pub(in crate::ui) fn open_rename_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else {
            return;
        };
        let cur = tab.name.clone();
        self.palette.rename_tab_id = Some(tab.id);
        self.palette.rename_tab_input.update(cx, |s, cx| {
            s.set_value(cur, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(in crate::ui) fn open_save_name_modal(
        &mut self,
        kind: SaveNameKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette.save_name_kind = Some(kind);
        self.palette.save_name_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(in crate::ui) fn open_rename_video_modal(
        &mut self,
        job_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let info = self
            .active_rows()
            .and_then(|rows| rows.iter().find(|r| r.id == job_id))
            .map(|r| (r.source_path.clone(), r.status))
            .or_else(|| {
                self.backend
                    .get_job(&job_id)
                    .ok()
                    .flatten()
                    .map(|j| (j.source_path, j.status))
            });
        let Some((source_path, status)) = info else {
            self.set_error("Video not found.");
            cx.notify();
            return;
        };
        if source_path.starts_with("mock://") {
            self.set_error("Cannot rename mock preview items.");
            cx.notify();
            return;
        }
        if matches!(
            status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        ) {
            self.set_error("Cannot rename a video while it is actively processing.");
            cx.notify();
            return;
        }
        let orig_name = std::path::Path::new(&source_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&source_path)
            .to_string();
        self.palette.rename_video_job_id = Some(job_id);
        self.palette.rename_video_orig_name = orig_name.clone();
        self.palette.rename_video_busy = false;
        self.palette.rename_video_input.update(cx, |s, cx| {
            s.set_value(orig_name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(in crate::ui) fn commit_rename_video(&mut self, cx: &mut Context<Self>) {
        if self.palette.rename_video_busy {
            return;
        }
        let Some(job_id) = self.palette.rename_video_job_id.clone() else {
            return;
        };
        let new_name = self
            .palette
            .rename_video_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if new_name.is_empty() {
            self.set_error("Filename cannot be empty.");
            cx.notify();
            return;
        }
        if new_name == self.palette.rename_video_orig_name {
            self.palette.rename_video_job_id = None;
            cx.notify();
            return;
        }
        self.palette.rename_video_busy = true;
        self.release_inline_preview_handles();
        cx.notify();
        let backend = self.backend.clone();
        let job_id_bg = job_id.clone();
        let new_name_bg = new_name.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.rename_job_source(&job_id_bg, &new_name_bg) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.palette.rename_video_busy = false;
                match res {
                    Ok(updated) => {
                        app.palette.rename_video_job_id = None;
                        if app.transcode.detail_job_id.as_deref() == Some(job_id.as_str()) {
                            app.transcode.detail_job_record = Some(updated.clone());
                        }
                        let final_name = std::path::Path::new(&updated.source_path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&new_name)
                            .to_string();
                        app.set_status(format!("Renamed video to \"{final_name}\"."));
                        let qid = app.active_queue_id();
                        app.ensure_tab_rows_loaded(&qid, true, cx);
                        app.reload_active_queue_data(cx);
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

    pub(in crate::ui) fn open_delete_source_modal(
        &mut self,
        job_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let mut seen = std::collections::HashSet::new();
        let mut eligible_ids = Vec::new();
        let mut total_bytes: u64 = 0;
        let mut first_name = String::new();
        let mut skipped_active = 0usize;

        for jid in job_ids {
            if !seen.insert(jid.clone()) {
                continue;
            }
            let info = self
                .active_rows()
                .and_then(|rows| rows.iter().find(|r| r.id == jid))
                .map(|r| (r.source_path.clone(), r.status, r.input_bytes))
                .or_else(|| {
                    self.backend
                        .get_job(&jid)
                        .ok()
                        .flatten()
                        .map(|j| (j.source_path, j.status, j.input_bytes))
                });
            let Some((source_path, status, bytes)) = info else {
                continue;
            };
            if source_path.starts_with("mock://") {
                continue;
            }
            if matches!(
                status,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            ) {
                skipped_active += 1;
                continue;
            }
            if first_name.is_empty() {
                first_name = std::path::Path::new(&source_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&source_path)
                    .to_string();
            }
            total_bytes = total_bytes.saturating_add(bytes);
            eligible_ids.push(jid);
        }

        if eligible_ids.is_empty() {
            if skipped_active > 0 {
                self.set_error("Cannot delete a video while it is actively processing.");
            } else {
                self.set_error("No deletable source video selected.");
            }
            cx.notify();
            return;
        }

        let display_name = if eligible_ids.len() == 1 {
            first_name
        } else {
            format!("{} videos", eligible_ids.len())
        };
        self.palette.delete_source_modal = Some(DeleteSourceModalState {
            job_ids: eligible_ids,
            display_name,
            total_bytes,
            busy: false,
        });
        cx.notify();
    }

    pub(in crate::ui) fn execute_delete_source_modal(
        &mut self,
        permanent: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.palette.delete_source_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        let job_ids = state.job_ids.clone();
        let delete_set: std::collections::HashSet<String> = job_ids.iter().cloned().collect();

        // Pre-compute next surviving video in the filtered list for smooth triage auto-advance.
        let next_select_id: Option<String> = self.active_rows().and_then(|rows| {
            let filtered = &self.filter.cached_filtered_indices;
            let anchor_pos = self
                .selected_job_id
                .as_deref()
                .filter(|sid| delete_set.contains(*sid))
                .and_then(|sid| {
                    filtered
                        .iter()
                        .position(|&ri| rows.get(ri).is_some_and(|r| r.id == sid))
                })
                .or_else(|| {
                    filtered
                        .iter()
                        .position(|&ri| rows.get(ri).is_some_and(|r| delete_set.contains(&r.id)))
                })?;
            filtered[anchor_pos + 1..]
                .iter()
                .filter_map(|&ri| rows.get(ri))
                .find(|r| !delete_set.contains(&r.id))
                .or_else(|| {
                    filtered[..anchor_pos]
                        .iter()
                        .rev()
                        .filter_map(|&ri| rows.get(ri))
                        .find(|r| !delete_set.contains(&r.id))
                })
                .map(|r| r.id.clone())
        });

        self.release_inline_preview_handles();
        cx.notify();
        let backend = self.backend.clone();
        let move_to_trash = !permanent;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.delete_job_sources(&job_ids, move_to_trash) })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(results) => {
                    app.palette.delete_source_modal = None;
                    let ok_ids: std::collections::HashSet<String> = results
                        .iter()
                        .filter(|(_, r)| r.is_ok())
                        .map(|(id, _)| id.clone())
                        .collect();
                    let ok_cnt = ok_ids.len();
                    let errs: Vec<String> = results
                        .iter()
                        .filter_map(|(_, r)| r.as_ref().err().cloned())
                        .collect();
                    for id in &ok_ids {
                        app.selected_ids.remove(id);
                        app.transcode.queue_checked_ids.remove(id);
                    }
                    app.persist_selected_ids();
                    if app
                        .transcode
                        .detail_job_id
                        .as_ref()
                        .is_some_and(|id| ok_ids.contains(id))
                    {
                        app.transcode.detail_job_id = None;
                        app.transcode.detail_job_record = None;
                    }
                    if app
                        .selected_job_id
                        .as_ref()
                        .is_some_and(|id| ok_ids.contains(id))
                    {
                        app.selected_job_id = next_select_id;
                        app.selected_job_index = None;
                        if app.selected_job_id.is_none() {
                            app.preview.preview_popup_open = false;
                        }
                    }
                    if errs.is_empty() {
                        let action = if permanent {
                            "Permanently deleted"
                        } else {
                            "Moved to Trash:"
                        };
                        app.set_status(format!("{action} {ok_cnt} video(s)."));
                    } else if ok_cnt > 0 {
                        app.set_error(format!(
                            "Deleted {ok_cnt} / {} video(s). First error: {}",
                            results.len(),
                            errs[0]
                        ));
                    } else {
                        app.set_error(errs[0].clone());
                    }
                    let qid = app.active_queue_id();
                    app.ensure_tab_rows_loaded(&qid, true, cx);
                    app.reload_active_queue_data(cx);
                    cx.notify();
                }
                Err(err) => {
                    if let Some(m) = app.palette.delete_source_modal.as_mut() {
                        m.busy = false;
                    }
                    app.set_error(err);
                    cx.notify();
                }
            });
        })
        .detach();
    }


    pub(super) fn render_rename_tab_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let qid = self.palette.rename_tab_id.clone().unwrap_or_default();
        modal_backdrop(
            "rename-tab-backdrop",
            cx.listener(|this, _, _, cx| {
                this.palette.rename_tab_id = None;
                cx.notify();
            }),
            div()
                .w(px(380.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child("Rename Tab"),
                )
                .child(Input::new(&self.palette.rename_tab_input).with_size(ComponentSize::Small))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "rename-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.palette.rename_tab_id = None;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "rename-commit",
                            "Save Name",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let name = this.palette.rename_tab_input.read(cx).value().to_string();
                                if let Err(err) = this.backend.rename_queue_tab(&qid, &name) {
                                    this.set_error(err);
                                } else {
                                    this.palette.rename_tab_id = None;
                                    this.reload_meta_only(cx);
                                }
                                cx.notify();
                            }),
                        )),
                ),
        )
    }

    pub(super) fn render_rename_video_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.palette.rename_video_busy;
        let orig = self.palette.rename_video_orig_name.clone();
        modal_backdrop(
            "rename-video-backdrop",
            cx.listener(|this, _, _, cx| {
                if !this.palette.rename_video_busy {
                    this.palette.rename_video_job_id = None;
                    cx.notify();
                }
            }),
            div()
                .w(px(440.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::Pencil, 15.0, Palette::accent_text()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Rename Video on Disk"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(format!(
                            "Current: {orig}. Extension is preserved automatically if omitted."
                        )),
                )
                .child(
                    Input::new(&self.palette.rename_video_input).with_size(ComponentSize::Small),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "rename-video-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if !this.palette.rename_video_busy {
                                    this.palette.rename_video_job_id = None;
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(modal_btn(
                            "rename-video-commit",
                            if busy { "Renaming…" } else { "Rename" },
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.commit_rename_video(cx);
                            }),
                        )),
                ),
        )
    }

    pub(super) fn render_delete_source_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.palette.delete_source_modal.clone() else {
            return div().into_any_element();
        };
        let count = state.job_ids.len();
        let size_str = crate::ui::app_shell::format_bytes_pub(state.total_bytes);
        let busy = state.busy;
        let title = if count == 1 {
            "Delete Source Video?".to_string()
        } else {
            format!("Delete {count} Source Videos?")
        };
        let body = if count == 1 {
            format!(
                "Choose whether to move \"{}\" ({size_str}) to OS Trash (recoverable) or permanently delete it from disk.",
                state.display_name
            )
        } else {
            format!(
                "Choose whether to move {} ({size_str} total) to OS Trash (recoverable) or permanently delete them from disk.",
                state.display_name
            )
        };
        modal_backdrop(
            "delete-source-backdrop",
            cx.listener(|this, _, _, cx| {
                if this.palette.delete_source_modal.as_ref().is_none_or(|m| !m.busy) {
                    this.palette.delete_source_modal = None;
                    cx.notify();
                }
            }),
            div()
                .w(px(480.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::danger())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::Trash, 16.0, Palette::danger()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(title),
                        ),
                )
                .child(div().text_xs().text_color(Palette::text()).child(body))
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("Protected files and actively encoding jobs are skipped automatically."),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "delete-source-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if this.palette.delete_source_modal.as_ref().is_none_or(|m| !m.busy) {
                                    this.palette.delete_source_modal = None;
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(
                            div()
                                .id("delete-source-permanent")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .border_1()
                                .border_color(Palette::danger())
                                .hover(|s| s.bg(Palette::danger()).text_color(gpui::rgb(0xffffff)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::danger())
                                .when(busy, |el| el.opacity(0.5))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.execute_delete_source_modal(true, cx);
                                }))
                                .child(if busy {
                                    "Deleting…"
                                } else {
                                    "Delete Permanently"
                                }),
                        )
                        .child(modal_btn(
                            "delete-source-trash",
                            if busy { "Moving…" } else { "Move to Trash" },
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.execute_delete_source_modal(false, cx);
                            }),
                        )),
                ),
        )
        .into_any_element()
    }

    pub(in crate::ui) fn open_delete_output_modal(
        &mut self,
        job_ids: Vec<String>,
        title: String,
        perm_and_remove: bool,
        cx: &mut Context<Self>,
    ) {
        let qid = self.active_queue_id();
        let mut seen = std::collections::HashSet::new();
        let mut eligible_ids = Vec::new();
        let mut total_bytes: u64 = 0;
        let mut first_name = String::new();

        for jid in job_ids {
            if !seen.insert(jid.clone()) {
                continue;
            }
            let job_opt = self
                .queue_ui
                .queued_jobs_cache
                .get(&qid)
                .and_then(|jobs| jobs.iter().find(|j| j.id == jid).cloned())
                .or_else(|| self.backend.get_job(&jid).ok().flatten());
            let Some(job) = job_opt else {
                continue;
            };
            if !job_has_deletable_output(&job) {
                continue;
            }
            if first_name.is_empty() {
                let p = if !job.destination_path.is_empty() && job.destination_path != job.source_path {
                    job.destination_path.as_str()
                } else {
                    job.staged_path.as_deref().unwrap_or(job.source_path.as_str())
                };
                first_name = std::path::Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(p)
                    .to_string();
            }
            total_bytes = total_bytes
                .saturating_add(job.output_bytes.or(job.staged_bytes).unwrap_or(0));
            eligible_ids.push(jid);
        }

        if eligible_ids.is_empty() {
            self.set_error("No deletable output file found.");
            cx.notify();
            return;
        }

        let display_name = if eligible_ids.len() == 1 {
            first_name
        } else {
            format!("{} output files", eligible_ids.len())
        };
        if self.palette.delete_output_modal.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        self.palette.delete_output_modal = Some(DeleteOutputModalState {
            operation_id: Uuid::new_v4(),
            progress: None,
            job_ids: eligible_ids,
            title,
            display_name,
            total_bytes,
            perm_and_remove,
            busy: false,
        });
        cx.notify();
    }

    pub(in crate::ui) fn execute_delete_output_modal(
        &mut self,
        move_to_trash: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.palette.delete_output_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        let perm_and_remove = state.perm_and_remove;
        if !perm_and_remove && self.transcode.batch_review_in_flight {
            return;
        }
        state.busy = true;
        let operation_id = state.operation_id;
        let job_ids = state.job_ids.clone();
        if !perm_and_remove {
            self.run_batch_reviewable_op(
                super::BatchReviewAction::DeleteOutputs { move_to_trash },
                job_ids,
                false,
                false,
                cx,
            );
            return;
        }
        self.release_inline_preview_handles();
        let tx = Self::watch_output_removal(operation_id, cx);
        cx.notify();

        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let ids_bg = job_ids.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.dequeue_jobs_with_cleanup(&ids_bg, Some(false), |progress| {
                        let _ = tx.send(progress.clone());
                    })
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.palette.delete_output_modal.as_ref().is_some_and(|m| m.operation_id == operation_id) {
                    app.palette.delete_output_modal = None;
                }
                match res {
                    Ok(0) => app.set_error("No jobs were removed. Refresh the queue and try again."),
                    Ok(n) if n != job_ids.len() => {
                        app.set_error(format!("Removed {n} of {} items. Check the remaining jobs.", job_ids.len()));
                        app.reload_active_queue_data(cx);
                    }
                    Ok(n) => {
                        for id in &job_ids {
                            app.transcode.queue_checked_ids.remove(id);
                        }
                        app.set_status(format!(
                            "Removed {n} job(s) from Queue. Original videos kept."
                        ));
                        app.reload_active_queue_data(cx);
                    }
                    Err(err) => app.set_error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_delete_output_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.palette.delete_output_modal.clone() else {
            return div().into_any_element();
        };
        let count = state.job_ids.len();
        let size_str = crate::ui::app_shell::format_bytes_pub(state.total_bytes);
        let busy = state.busy;
        let perm_and_remove = state.perm_and_remove;
        let body = if perm_and_remove {
            format!(
                "This will permanently delete \"{}\" ({size_str}) from disk (bypassing Trash) and remove the job from the queue. The original source video will not be modified.",
                state.display_name
            )
        } else if count == 1 {
            format!(
                "Choose whether to move \"{}\" ({size_str}) to OS Trash (recoverable) or permanently delete it from disk. The original source video will not be modified.",
                state.display_name
            )
        } else {
            format!(
                "Choose whether to move {} ({size_str} total) to OS Trash (recoverable) or permanently delete them from disk. Original source videos will not be modified.",
                state.display_name
            )
        };
        modal_backdrop(
            "delete-output-backdrop",
            cx.listener(|this, _, _, cx| {
                if this.palette.delete_output_modal.as_ref().is_none_or(|m| !m.busy) {
                    this.palette.delete_output_modal = None;
                    cx.notify();
                }
            }),
            div()
                .w(px(480.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::danger())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::Trash, 16.0, Palette::danger()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(state.title),
                        ),
                )
                .child(div().text_xs().text_color(Palette::text()).child(body))
                .child(if busy && perm_and_remove {
                    output_removal_progress(state.progress.as_ref())
                } else {
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "delete-output-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if this.palette.delete_output_modal.as_ref().is_none_or(|m| !m.busy) {
                                    this.palette.delete_output_modal = None;
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(
                            div()
                                .id("delete-output-permanent")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .border_1()
                                .border_color(Palette::danger())
                                .hover(|s| s.bg(Palette::danger()).text_color(gpui::rgb(0xffffff)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::danger())
                                .when(busy, |el| el.opacity(0.5))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.execute_delete_output_modal(false, cx);
                                }))
                                .child(if busy {
                                    "Deleting…"
                                } else if perm_and_remove {
                                    "Delete Permanently & Remove"
                                } else {
                                    "Delete Permanently"
                                }),
                        )
                        .when(!perm_and_remove, |d| {
                            d.child(modal_btn(
                                "delete-output-trash",
                                if busy { "Moving…" } else { "Move to Trash" },
                                true,
                                cx.listener(|this, _, _, cx| {
                                    this.execute_delete_output_modal(true, cx);
                                }),
                            ))
                        })
                }),
        )
        .into_any_element()
    }

    pub(in crate::ui) fn open_dequeue_jobs_modal(
        &mut self,
        job_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if job_ids.is_empty() {
            return;
        }
        let qid = self.active_queue_id();
        let mut deletable_count = 0usize;
        let mut total_output_bytes = 0u64;
        let mut first_name = String::new();

        for jid in &job_ids {
            let job_opt = self
                .queue_ui
                .queued_jobs_cache
                .get(&qid)
                .and_then(|jobs| jobs.iter().find(|j| &j.id == jid).cloned())
                .or_else(|| self.backend.get_job(jid).ok().flatten());
            if let Some(job) = job_opt {
                if first_name.is_empty() {
                    first_name = std::path::Path::new(&job.source_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&job.source_path)
                        .to_string();
                }
                if job_has_deletable_output(&job) {
                    deletable_count += 1;
                    total_output_bytes = total_output_bytes
                        .saturating_add(job.output_bytes.or(job.staged_bytes).unwrap_or(0));
                }
            }
        }

        if deletable_count == 0 {
            match self.backend.dequeue_jobs(&job_ids) {
                Ok(n) => {
                    for id in &job_ids {
                        self.transcode.queue_checked_ids.remove(id);
                    }
                    self.set_status(format!(
                        "Removed {n} item(s) from Queue (still in Video List)."
                    ));
                    self.reload_active_queue_data(cx);
                }
                Err(e) => self.set_error(e),
            }
            cx.notify();
            return;
        }

        let display_name = if job_ids.len() == 1 {
            first_name
        } else {
            format!("{} jobs", job_ids.len())
        };
        if self.palette.dequeue_jobs_modal.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        self.palette.dequeue_jobs_modal = Some(DequeueJobsModalState {
            operation_id: Uuid::new_v4(),
            progress: None,
            job_ids,
            deletable_count,
            total_output_bytes,
            display_name,
            busy: false,
        });
        cx.notify();
    }

    pub(in crate::ui) fn execute_dequeue_jobs_modal(
        &mut self,
        delete_outputs: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.palette.dequeue_jobs_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        let operation_id = state.operation_id;
        let job_ids = state.job_ids.clone();
        self.release_inline_preview_handles();
        let tx = Self::watch_output_removal(operation_id, cx);
        cx.notify();

        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let ids_bg = job_ids.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.dequeue_jobs_with_cleanup(&ids_bg, delete_outputs, |progress| {
                        let _ = tx.send(progress.clone());
                    })
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.palette.dequeue_jobs_modal.as_ref().is_some_and(|m| m.operation_id == operation_id) {
                    app.palette.dequeue_jobs_modal = None;
                }
                match res {
                    Ok(0) => app.set_error("No jobs were removed. Refresh the queue and try again."),
                    Ok(n) if n != job_ids.len() => {
                        app.set_error(format!("Removed {n} of {} items. Check the remaining jobs.", job_ids.len()));
                        app.reload_active_queue_data(cx);
                    }
                    Ok(n) => {
                        for id in &job_ids {
                            app.transcode.queue_checked_ids.remove(id);
                        }
                        let msg = match delete_outputs {
                            Some(true) => format!(
                                "Removed {n} job(s) from Queue and moved output(s) to Trash."
                            ),
                            Some(false) => format!(
                                "Removed {n} job(s) from Queue and permanently deleted output(s)."
                            ),
                            None => format!(
                                "Removed {n} item(s) from Queue (kept output files on disk)."
                            ),
                        };
                        app.set_status(msg);
                        app.reload_active_queue_data(cx);
                    }
                    Err(err) => app.set_error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_dequeue_jobs_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.palette.dequeue_jobs_modal.clone() else {
            return div().into_any_element();
        };
        let count = state.job_ids.len();
        let size_str = crate::ui::app_shell::format_bytes_pub(state.total_output_bytes);
        let busy = state.busy;
        let title = if count == 1 {
            "Remove from Queue?".to_string()
        } else {
            format!("Remove {count} Jobs from Queue?")
        };
        let body = if count == 1 {
            format!(
                "\"{}\" has an encoded or partial output file on disk ({size_str}). Choose what to do with the output file when removing from the queue:",
                state.display_name
            )
        } else {
            format!(
                "{} of {} selected jobs have encoded or partial output files on disk ({size_str} total). Choose what to do with those output files:",
                state.deletable_count, count
            )
        };
        modal_backdrop(
            "dequeue-jobs-backdrop",
            cx.listener(|this, _, _, cx| {
                if this.palette.dequeue_jobs_modal.as_ref().is_none_or(|m| !m.busy) {
                    this.palette.dequeue_jobs_modal = None;
                    cx.notify();
                }
            }),
            div()
                .w(px(520.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::Trash, 16.0, Palette::warn()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(title),
                        ),
                )
                .child(div().text_xs().text_color(Palette::text()).child(body))
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("Original source videos will not be modified."),
                )
                .child(if busy {
                    output_removal_progress(state.progress.as_ref())
                } else {
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "dequeue-jobs-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if this.palette.dequeue_jobs_modal.as_ref().is_none_or(|m| !m.busy) {
                                    this.palette.dequeue_jobs_modal = None;
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(modal_btn(
                            "dequeue-jobs-keep",
                            if busy { "Removing…" } else { "Keep Files (Queue Only)" },
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.execute_dequeue_jobs_modal(None, cx);
                            }),
                        ))
                        .child(
                            div()
                                .id("dequeue-jobs-permanent")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .border_1()
                                .border_color(Palette::danger())
                                .hover(|s| s.bg(Palette::danger()).text_color(gpui::rgb(0xffffff)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::danger())
                                .when(busy, |el| el.opacity(0.5))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.execute_dequeue_jobs_modal(Some(false), cx);
                                }))
                                .child(if busy {
                                    "Deleting…"
                                } else {
                                    "Delete Permanently"
                                }),
                        )
                        .child(modal_btn(
                            "dequeue-jobs-trash",
                            if busy { "Moving…" } else { "Move Outputs to Trash" },
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.execute_dequeue_jobs_modal(Some(true), cx);
                            }),
                        ))
                }),
        )
        .into_any_element()
    }

    pub(super) fn render_save_name_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.palette.save_name_kind.unwrap_or(SaveNameKind::Preset);
        let title = if kind == SaveNameKind::Preset {
            "Save Encoding Preset"
        } else {
            "Save Workflow Profile"
        };
        modal_backdrop(
            "save-name-backdrop",
            cx.listener(|this, _, _, cx| {
                this.palette.save_name_kind = None;
                cx.notify();
            }),
            div()
                .w(px(380.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(title),
                )
                .child(Input::new(&self.palette.save_name_input).with_size(ComponentSize::Small))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "save-name-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.palette.save_name_kind = None;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "save-name-commit",
                            "Save",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let name = this.palette.save_name_input.read(cx).value().to_string();
                                let Some(tab) = this.active_tab().cloned() else {
                                    return;
                                };
                                let res = if kind == SaveNameKind::Preset {
                                    this.backend
                                        .save_named_preset(&name, &tab.recipe)
                                        .map(|p| format!("Saved preset '{}'.", p.name))
                                } else {
                                    this.backend
                                        .save_profile_from_queue(&tab.id, &name, None)
                                        .map(|p| format!("Saved workflow profile '{}'.", p.name))
                                };
                                match res {
                                    Ok(msg) => {
                                        this.palette.save_name_kind = None;
                                        this.set_status(msg);
                                        this.reload_meta_only(cx);
                                    }
                                    Err(err) => {
                                        this.set_error(err);
                                        cx.notify();
                                    }
                                }
                            }),
                        )),
                ),
        )
    }


    pub(super) fn render_confirm_quit_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let suspended_cnt = self.backend.suspended_job_count();
        let (title_text, body_text) = if suspended_cnt > 0 {
            (
                "Suspended Transcoding Tasks",
                format!(
                    "You have {suspended_cnt} suspended transcoding task(s). Closing Media Shack will terminate them and any suspended tasks will have to restart from the beginning."
                ),
            )
        } else {
            (
                "Active Encode in Progress",
                "An encode or queue is currently running. Stop active encodes and quit Media Shack?"
                    .to_string(),
            )
        };
        modal_backdrop(
            "confirm-quit-backdrop",
            cx.listener(|this, _, _, cx| {
                this.confirm_quit_open = false;
                cx.notify();
            }),
            div()
                .w(px(440.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::warn())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::TriangleAlert, 16.0, Palette::warn()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(title_text),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(body_text),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "quit-keep-encoding",
                            "Keep Encoding",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.confirm_quit_open = false;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "quit-stop-and-exit",
                            "Stop & Quit",
                            true,
                            cx.listener(|this, _, _, cx| {
                                let _ = this.backend.stop_for_quit();
                                cx.quit();
                            }),
                        )),
                ),
        )
    }

}
