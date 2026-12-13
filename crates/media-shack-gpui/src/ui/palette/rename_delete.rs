use super::{DeleteOutputModalState, DeleteSourceModalState, DequeueJobsModalState, SaveNameKind};
use crate::models::{JobRecord, JobStatus};
use std::collections::{HashMap, HashSet};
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

enum RemovalDialog {
    Source,
    Output { title: String, perm_and_remove: bool },
    Queue,
}

struct RemovalRow {
    source_path: String,
    status: JobStatus,
    source_bytes: u64,
    output: Option<(String, u64)>,
}

impl RemovalRow {
    fn from_job(job: &JobRecord) -> Self {
        Self {
            source_path: job.source_path.clone(),
            status: job.status,
            source_bytes: job.input_bytes,
            output: job_has_deletable_output(job).then(|| {
                let path = if !job.destination_path.is_empty() && job.destination_path != job.source_path {
                    &job.destination_path
                } else {
                    job.staged_path.as_ref().unwrap_or(&job.source_path)
                };
                (path.clone(), job.output_bytes.or(job.staged_bytes).unwrap_or(0))
            }),
        }
    }
}

struct RemovalSelection {
    ids: Vec<String>,
    bytes: u64,
    outputs: usize,
    first_name: String,
}

// O(rows + selected), in selection order. Keep the cached full probes/plans
// behind their Arc and copy only the few fields used in the confirmation.
fn summarize_removal(
    dialog: &RemovalDialog,
    ids: Vec<String>,
    mut rows: HashMap<String, RemovalRow>,
) -> Result<RemovalSelection, String> {
    let mut out = RemovalSelection {
        ids: Vec::new(), bytes: 0, outputs: 0, first_name: String::new(),
    };
    let mut skipped_active = false;
    for id in ids {
        let Some(row) = rows.remove(&id) else { continue };
        let name = match dialog {
            RemovalDialog::Source => {
                if row.source_path.starts_with("mock://") {
                    continue;
                }
                if matches!(row.status, JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing) {
                    skipped_active = true;
                    continue;
                }
                out.bytes = out.bytes.saturating_add(row.source_bytes);
                row.source_path
            }
            RemovalDialog::Output { .. } | RemovalDialog::Queue => {
                if let Some((output, bytes)) = row.output {
                    out.outputs += 1;
                    out.bytes = out.bytes.saturating_add(bytes);
                    if matches!(dialog, RemovalDialog::Queue) { row.source_path } else { output }
                } else if matches!(dialog, RemovalDialog::Queue) {
                    row.source_path
                } else {
                    continue;
                }
            }
        };
        if out.ids.is_empty() {
            out.first_name = std::path::Path::new(&name)
                .file_name().and_then(|n| n.to_str()).unwrap_or(&name).to_owned();
        }
        out.ids.push(id);
    }
    if out.ids.is_empty() {
        return Err(match dialog {
            RemovalDialog::Source if skipped_active => "Cannot delete a video while it is actively processing.",
            RemovalDialog::Source => "No deletable source video selected.",
            RemovalDialog::Output { .. } => "No deletable output file found.",
            RemovalDialog::Queue => "No matching jobs. Refresh the queue and try again.",
        }.to_string());
    }
    Ok(out)
}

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
            "{detail}{} in hash reads", format_bytes_pub(p.bytes_read),
        )));
    }
    panel
}

impl MediaShackApp {
    // Cleanup is serialized by the service. Show the active request, not a
    // newer request waiting for the lock. Never overwrite unrelated errors.
    pub(in crate::ui) fn render_file_verification(&self) -> Div {
        let pending = &self.transcode.file_verifications;
        let Some((label, latest)) = pending.values()
            .max_by_key(|(_, p)| p.as_ref().is_some_and(|p| p.item > 0))
        else { return div() };
        let mut text = label.clone();
        if pending.len() > 1 {
            text.push_str(&format!(" (+{} pending)", pending.len() - 1));
        }
        if let Some(p) = latest {
            text.push_str(&format!(" · {}", p.status));
            if p.items > 1 && p.item > 0 {
                text.push_str(&format!(" ({}/{})", p.item, p.items));
            }
            if let Some(total) = p.pass_total.filter(|n| *n > 0 && p.pass_read <= *n) {
                text.push_str(&format!(" · {} / {} this pass",
                    format_bytes_pub(p.pass_read), format_bytes_pub(total)));
            }
            if p.bytes_read > 0 {
                text.push_str(&format!(" · {} in hash reads", format_bytes_pub(p.bytes_read)));
            }
        }
        div().w_full().px(px(12.0)).py(px(6.0)).text_xs()
            .text_color(Palette::accent_text()).bg(Palette::accent_soft()).child(text)
    }

    // The background worker owns the sender. Drain bursts at a bounded UI
    // cadence and never paint an old request into a replacement dialog.
    pub(super) fn watch_output_removal(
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
                    } else if let Some((_, progress)) =
                        app.transcode.file_verifications.get_mut(&operation_id)
                    {
                        *progress = Some(latest);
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
        self.prepare_removal(job_ids, RemovalDialog::Source, cx);
    }

    fn prepare_removal(
        &mut self,
        mut ids: Vec<String>,
        dialog: RemovalDialog,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() || self.transcode.preparing_removal
            || self.palette.delete_source_modal.is_some()
            || self.palette.delete_output_modal.is_some()
            || self.palette.dequeue_jobs_modal.is_some()
        {
            return;
        }
        let queue_id = self.active_queue_id();
        let source_rows = self.active_rows().cloned();
        let queue_rows = self.queue_ui.queued_jobs_cache.get(&queue_id).cloned();
        self.transcode.preparing_removal = true;
        self.set_status("Checking selected files…");
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (dialog, result) = cx.background_executor().spawn(async move {
                let mut seen = HashSet::with_capacity(ids.len());
                ids.retain(|id| seen.insert(id.clone()));
                let mut rows = HashMap::with_capacity(ids.len());
                if matches!(dialog, RemovalDialog::Source) {
                    if let Some(cached) = source_rows {
                        for row in cached.iter() {
                            if seen.remove(&row.id) {
                                rows.insert(row.id.clone(), RemovalRow {
                                    source_path: row.source_path.clone(), status: row.status,
                                    source_bytes: row.input_bytes, output: None,
                                });
                                if seen.is_empty() { break; }
                            }
                        }
                    }
                } else if let Some(cached) = queue_rows {
                    for job in cached.iter() {
                        if seen.remove(&job.id) {
                            rows.insert(job.id.clone(), RemovalRow::from_job(job));
                            if seen.is_empty() { break; }
                        }
                    }
                }
                // A cache miss must not cause a synchronous get_job + file
                // metadata lookup on the UI thread for every selected ID.
                let missing: Vec<_> = seen.into_iter().collect();
                for chunk in missing.chunks(400) {
                    match backend.get_selected_jobs(chunk) {
                        Ok(jobs) => {
                            for job in jobs {
                                rows.insert(job.id.clone(), RemovalRow::from_job(&job));
                            }
                        }
                        Err(e) => return (dialog, Err(e)),
                    }
                }
                if rows.len() != ids.len() {
                    return (dialog, Err("Selection changed. Refresh and try again.".to_string()));
                }
                let result = summarize_removal(&dialog, ids, rows);
                (dialog, result)
            }).await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.preparing_removal = false;
                if app.active_queue_id() != queue_id {
                    app.set_status("Selection changed. Nothing removed.");
                } else {
                    match result {
                        Ok(summary) => app.show_removal_dialog(dialog, summary, cx),
                        Err(err) => app.set_error(err),
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn show_removal_dialog(
        &mut self,
        dialog: RemovalDialog,
        summary: RemovalSelection,
        cx: &mut Context<Self>,
    ) {
        let RemovalSelection { ids, bytes, outputs, first_name } = summary;
        let count = ids.len();
        self.set_status("Review selected files.");
        match dialog {
            RemovalDialog::Source => {
                self.palette.delete_source_modal = Some(DeleteSourceModalState {
                    job_ids: ids,
                    display_name: if count == 1 { first_name } else { format!("{count} videos") },
                    total_bytes: bytes,
                    busy: false,
                });
            }
            RemovalDialog::Output { title, perm_and_remove } => {
                self.palette.delete_output_modal = Some(DeleteOutputModalState {
                    operation_id: Uuid::new_v4(),
                    progress: None,
                    job_ids: ids,
                    title,
                    display_name: if count == 1 { first_name } else { format!("{count} output files") },
                    total_bytes: bytes,
                    perm_and_remove,
                    busy: false,
                });
            }
            RemovalDialog::Queue => {
                self.palette.dequeue_jobs_modal = Some(DequeueJobsModalState {
                    operation_id: Uuid::new_v4(),
                    progress: None,
                    job_ids: ids,
                    deletable_count: outputs,
                    total_output_bytes: bytes,
                    display_name: if count == 1 { first_name } else { format!("{count} jobs") },
                    busy: false,
                });
                if outputs == 0 {
                    // No file cleanup was requested. Keep the previous
                    // one-click behavior without waiting for the mutex here.
                    self.execute_dequeue_jobs_modal(None, cx);
                }
            }
        }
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
        let Some(state) = self.palette.delete_source_modal.as_ref() else {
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
        self.prepare_removal(job_ids, RemovalDialog::Output { title, perm_and_remove }, cx);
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
        let Some(state) = self.palette.delete_output_modal.as_ref() else {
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
                                .child(state.title.clone()),
                        ),
                )
                .child(div().text_xs().text_color(Palette::text()).child(body))
                .child(if busy {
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

    /// Already-requested queue-only actions never acquire the cleanup lock
    /// on the UI thread, and never gain permission to touch media.
    pub(in crate::ui) fn dequeue_and_keep_files(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() || self.transcode.preparing_removal
            || self.palette.delete_output_modal.is_some()
            || self.palette.delete_source_modal.is_some()
            || self.palette.dequeue_jobs_modal.is_some()
        {
            return;
        }
        self.palette.dequeue_jobs_modal = Some(DequeueJobsModalState {
            operation_id: Uuid::new_v4(),
            progress: None,
            job_ids: ids,
            deletable_count: 0,
            total_output_bytes: 0,
            display_name: String::new(),
            busy: false,
        });
        self.execute_dequeue_jobs_modal(None, cx);
    }

    pub(in crate::ui) fn open_dequeue_jobs_modal(
        &mut self,
        job_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.prepare_removal(job_ids, RemovalDialog::Queue, cx);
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
        if delete_outputs.is_some() {
            self.release_inline_preview_handles();
        }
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
                        if app.transcode.detail_job_id.as_ref().is_some_and(|id| job_ids.contains(id)) {
                            app.transcode.detail_job_id = None;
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
        let Some(state) = self.palette.dequeue_jobs_modal.as_ref() else {
            return div().into_any_element();
        };
        let count = state.job_ids.len();
        let size_str = crate::ui::app_shell::format_bytes_pub(state.total_output_bytes);
        let busy = state.busy;
        let title = if state.deletable_count == 0 {
            "Removing from Queue…".to_owned()
        } else if count == 1 {
            "Remove from Queue?".to_string()
        } else {
            format!("Remove {count} Jobs from Queue?")
        };
        let body = if state.deletable_count == 0 {
            "Keeping all files on disk.".to_owned()
        } else if count == 1 {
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

#[cfg(test)]
mod removal_selection_tests {
    use super::{summarize_removal, RemovalDialog, RemovalRow};
    use crate::models::JobStatus;
    use std::collections::{HashMap, HashSet};

    fn rows() -> HashMap<String, RemovalRow> {
        [
            ("a".to_string(), RemovalRow {
                source_path: "a.mp4".to_string(), status: JobStatus::Completed,
                source_bytes: 6, output: Some(("encoded.mkv".to_string(), 4)),
            }),
            ("b".to_string(), RemovalRow {
                source_path: "b.mp4".to_string(), status: JobStatus::Encoding,
                source_bytes: 3, output: None,
            }),
        ].into_iter().collect()
    }

    #[test]
    #[ignore = "synthetic selection lookup only; run release --ignored --nocapture"]
    fn benchmark_removal_selection_lookup() {
        let ids: Vec<_> = (0..10_000).map(|i| format!("job-{i:05}")).collect();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let old = ids.iter().filter(|id| ids.iter().any(|row| row == *id)).count();
            let old_time = start.elapsed();
            let start = std::time::Instant::now();
            let mut seen: HashSet<_> = ids.iter().cloned().collect();
            let new = ids.iter().filter(|row| seen.remove(*row)).count();
            let new_time = start.elapsed();
            assert_eq!((old, new), (10_000, 10_000));
            eprintln!("10,000 selected IDs: nested {old_time:?}, indexed {new_time:?}");
        }
    }

    #[test]
    fn removal_selection_preserves_order_excludes_active_sources_and_never_recounts() {
        let ids = vec!["b".to_string(), "a".to_string(), "a".to_string()];
        let source = summarize_removal(&RemovalDialog::Source, ids.clone(), rows()).unwrap();
        assert_eq!(source.ids, vec!["a"]);
        assert_eq!(source.bytes, 6);
        let output = summarize_removal(&RemovalDialog::Output {
            title: String::new(), perm_and_remove: false,
        }, ids.clone(), rows()).unwrap();
        assert_eq!(output.ids, vec!["a"]);
        assert_eq!(output.first_name, "encoded.mkv");
        assert_eq!(output.bytes, 4);
        let queue = summarize_removal(&RemovalDialog::Queue, ids, rows()).unwrap();
        assert_eq!(queue.ids, vec!["b", "a"]);
        assert_eq!((queue.outputs, queue.bytes), (1, 4));
    }
}
