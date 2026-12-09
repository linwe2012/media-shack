use super::helpers::{format_bytes_pub, format_duration_pub};
use super::MediaShackApp;
use crate::models::{ContainerFormat, VideoTransform};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use media_shack_core::video_ops::{
    default_merge_output_path, default_rotate_output_path, is_mpeg_ts_path, sort_paths_naturally,
    MergeMode, MergePreflightReport, MergeRequest, RotateMode, RotateRequest, VideoOpProgress,
    VideoOpResult,
};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum EditSubTool {
    #[default]
    Merge,
    Rotate,
}

pub(in crate::ui) struct EditUiState {
    pub sub_tool: EditSubTool,
    pub synced_queue_id: String,
    pub merge_order: Vec<String>,
    pub merge_excluded: HashSet<String>,
    pub merge_mode: MergeMode,
    pub merge_container: ContainerFormat,
    pub merge_add_chapters: bool,
    pub preflight: Option<MergePreflightReport>,
    pub preflight_busy: bool,
    pub rotate_path: Option<String>,
    pub rotate_transform: VideoTransform,
    pub rotate_mode: RotateMode,
    pub rotate_container: ContainerFormat,
    pub op_busy: bool,
    pub op_progress: Option<VideoOpProgress>,
    pub op_result: Option<VideoOpResult>,
    pub op_error: Option<String>,
}

impl Default for EditUiState {
    fn default() -> Self {
        Self {
            sub_tool: EditSubTool::Merge,
            synced_queue_id: String::new(),
            merge_order: Vec::new(),
            merge_excluded: HashSet::new(),
            merge_mode: MergeMode::Auto,
            merge_container: ContainerFormat::Mkv,
            merge_add_chapters: true,
            preflight: None,
            preflight_busy: false,
            rotate_path: None,
            rotate_transform: VideoTransform::Rotate90Cw,
            rotate_mode: RotateMode::LosslessMetadata,
            rotate_container: ContainerFormat::Mkv,
            op_busy: false,
            op_progress: None,
            op_result: None,
            op_error: None,
        }
    }
}

fn short_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

impl MediaShackApp {
    /// Returns the ordered list of real source paths in the active tab, respecting any
    /// user-applied reordering for the current tab.
    pub(in crate::ui) fn effective_edit_merge_paths(&self) -> Vec<String> {
        let qid = self.active_queue_id();
        let Some(rows) = self.active_rows() else {
            return Vec::new();
        };
        let mut live_paths = Vec::with_capacity(rows.len());
        let mut live_set = HashSet::with_capacity(rows.len());
        for row in rows.iter() {
            if !row.source_path.is_empty()
                && !row.source_path.starts_with("mock://")
                && live_set.insert(row.source_path.clone())
            {
                live_paths.push(row.source_path.clone());
            }
        }
        if self.edit_ui.synced_queue_id != qid || self.edit_ui.merge_order.is_empty() {
            return live_paths;
        }
        let mut ordered = Vec::with_capacity(live_paths.len());
        let mut seen = HashSet::with_capacity(live_paths.len());
        for p in &self.edit_ui.merge_order {
            if live_set.contains(p) && seen.insert(p.clone()) {
                ordered.push(p.clone());
            }
        }
        for p in live_paths {
            if seen.insert(p.clone()) {
                ordered.push(p);
            }
        }
        ordered
    }

    fn effective_included_merge_paths(&self) -> Vec<String> {
        let qid = self.active_queue_id();
        let all = self.effective_edit_merge_paths();
        if self.edit_ui.synced_queue_id != qid {
            return all;
        }
        all.into_iter()
            .filter(|p| !self.edit_ui.merge_excluded.contains(p))
            .collect()
    }

    fn effective_rotate_target(&self) -> Option<String> {
        let all = self.effective_edit_merge_paths();
        if let Some(ref p) = self.edit_ui.rotate_path {
            if all.iter().any(|x| x == p) {
                return Some(p.clone());
            }
        }
        if let Some(ix) = self.selected_job_index {
            if let Some(row) = self.active_rows().and_then(|r| r.get(ix)) {
                if !row.source_path.starts_with("mock://") {
                    return Some(row.source_path.clone());
                }
            }
        }
        all.into_iter().next()
    }

    fn ensure_edit_order_synced(&mut self) {
        let qid = self.active_queue_id();
        let ordered = self.effective_edit_merge_paths();
        if self.edit_ui.synced_queue_id != qid {
            self.edit_ui.synced_queue_id = qid;
            self.edit_ui.merge_excluded.clear();
            self.edit_ui.preflight = None;
        }
        self.edit_ui.merge_order = ordered;
    }

    pub(in crate::ui) fn run_edit_merge_preflight(&mut self, cx: &mut Context<Self>) {
        if self.edit_ui.preflight_busy || self.edit_ui.op_busy {
            return;
        }
        let inputs = self.effective_included_merge_paths();
        if inputs.len() < 2 {
            self.edit_ui.op_error = Some("Select at least 2 clips to check compatibility.".to_string());
            cx.notify();
            return;
        }
        self.edit_ui.preflight_busy = true;
        self.edit_ui.op_error = None;
        cx.notify();

        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.service.edit_analyze_merge(inputs) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.preflight_busy = false;
                match res {
                    Ok(report) => {
                        app.edit_ui.merge_container = report.recommended_container;
                        app.edit_ui.preflight = Some(report);
                    }
                    Err(err) => {
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn run_edit_merge(&mut self, cx: &mut Context<Self>) {
        if self.edit_ui.op_busy {
            return;
        }
        let inputs = self.effective_included_merge_paths();
        if inputs.len() < 2 {
            self.edit_ui.op_error = Some("Select at least 2 clips to merge.".to_string());
            cx.notify();
            return;
        }
        let req = MergeRequest {
            queue_id: self.active_queue_id(),
            input_paths: inputs,
            output_path: None,
            container: self.edit_ui.merge_container,
            mode: self.edit_ui.merge_mode,
            add_chapters: self.edit_ui.merge_add_chapters,
        };
        self.edit_ui.op_busy = true;
        self.edit_ui.op_error = None;
        self.edit_ui.op_result = None;
        self.edit_ui.op_progress = Some(VideoOpProgress {
            op_id: String::new(),
            queue_id: req.queue_id.clone(),
            kind: "merge".to_string(),
            stage: "Preparing merge…".to_string(),
            percent: 0.0,
            out_time_secs: 0.0,
            total_duration_secs: None,
            bytes_written: 0,
        });
        cx.notify();

        let progress_slot: Arc<Mutex<Option<VideoOpProgress>>> = Arc::new(Mutex::new(None));
        let done_flag = Arc::new(AtomicBool::new(false));
        let poll_slot = progress_slot.clone();
        let poll_done = done_flag.clone();
        cx.spawn(async move |this, cx| {
            while !poll_done.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let latest = poll_slot.lock().ok().and_then(|g| g.clone());
                if let Some(prog) = latest {
                    if this
                        .update(cx, |app, cx| {
                            if app.edit_ui.op_busy {
                                app.edit_ui.op_progress = Some(prog);
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();

        let backend = self.backend.clone();
        let worker_slot = progress_slot;
        let worker_done = done_flag;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let out = backend.service.edit_run_merge(req, move |prog| {
                        if let Ok(mut g) = worker_slot.lock() {
                            *g = Some(prog);
                        }
                    });
                    worker_done.store(true, Ordering::Release);
                    out
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.op_busy = false;
                app.edit_ui.op_progress = None;
                match res {
                    Ok(result) => {
                        app.set_status(format!(
                            "Merged output saved to {}",
                            short_name(&result.output_path)
                        ));
                        app.edit_ui.op_result = Some(result);
                    }
                    Err(err) => {
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn run_edit_rotate(&mut self, cx: &mut Context<Self>) {
        if self.edit_ui.op_busy {
            return;
        }
        let Some(input_path) = self.effective_rotate_target() else {
            self.edit_ui.op_error = Some("Select a video clip to rotate or flip.".to_string());
            cx.notify();
            return;
        };
        if !self.edit_ui.rotate_transform.is_active() {
            self.edit_ui.op_error = Some("Choose a rotation or flip direction first.".to_string());
            cx.notify();
            return;
        }
        let req = RotateRequest {
            queue_id: self.active_queue_id(),
            input_path,
            output_path: None,
            transform: self.edit_ui.rotate_transform,
            mode: self.edit_ui.rotate_mode,
            container: self.edit_ui.rotate_container,
        };
        self.edit_ui.op_busy = true;
        self.edit_ui.op_error = None;
        self.edit_ui.op_result = None;
        self.edit_ui.op_progress = Some(VideoOpProgress {
            op_id: String::new(),
            queue_id: req.queue_id.clone(),
            kind: "rotate".to_string(),
            stage: "Preparing transform…".to_string(),
            percent: 0.0,
            out_time_secs: 0.0,
            total_duration_secs: None,
            bytes_written: 0,
        });
        cx.notify();

        let progress_slot: Arc<Mutex<Option<VideoOpProgress>>> = Arc::new(Mutex::new(None));
        let done_flag = Arc::new(AtomicBool::new(false));
        let poll_slot = progress_slot.clone();
        let poll_done = done_flag.clone();
        cx.spawn(async move |this, cx| {
            while !poll_done.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let latest = poll_slot.lock().ok().and_then(|g| g.clone());
                if let Some(prog) = latest {
                    if this
                        .update(cx, |app, cx| {
                            if app.edit_ui.op_busy {
                                app.edit_ui.op_progress = Some(prog);
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();

        let backend = self.backend.clone();
        let worker_slot = progress_slot;
        let worker_done = done_flag;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let out = backend.service.edit_run_rotate(req, move |prog| {
                        if let Ok(mut g) = worker_slot.lock() {
                            *g = Some(prog);
                        }
                    });
                    worker_done.store(true, Ordering::Release);
                    out
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.op_busy = false;
                app.edit_ui.op_progress = None;
                match res {
                    Ok(result) => {
                        app.set_status(format!(
                            "Saved rotated video to {}",
                            short_name(&result.output_path)
                        ));
                        app.edit_ui.op_result = Some(result);
                    }
                    Err(err) => {
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn cancel_edit_op(&mut self, cx: &mut Context<Self>) {
        if self.backend.service.edit_cancel_op(None) {
            self.set_status("Canceling active Edit operation…");
            cx.notify();
        }
    }

    pub(in crate::ui) fn render_edit_workspace(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sub_tool = self.edit_ui.sub_tool;
        let all_paths = self.effective_edit_merge_paths();
        let included_paths = self.effective_included_merge_paths();
        let ts_count = all_paths
            .iter()
            .filter(|p| is_mpeg_ts_path(Path::new(p)))
            .count();

        let mut scroll_col = div()
            .id("edit-workspace-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(12.0))
            .pr(px(4.0))
            // Header + sub-tool switcher
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(
                                        IconName::SlidersHorizontal,
                                        15.0,
                                        Palette::accent_text(),
                                    ))
                                    .child("Edit Videos — Fast Lossless Tools"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "{} clip(s) loaded{} · Originals are never modified.",
                                        all_paths.len(),
                                        if ts_count > 0 {
                                            format!(" ({ts_count} MPEG-TS/M2TS)")
                                        } else {
                                            String::new()
                                        }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .p(px(3.0))
                            .rounded(px(8.0))
                            .bg(Palette::seg_track())
                            .border_1()
                            .border_color(Palette::border())
                            .child(choice_pill(
                                "edit-subtool-merge",
                                "Merge Clips",
                                sub_tool == EditSubTool::Merge,
                                cx.listener(|this, _, _, cx| {
                                    this.edit_ui.sub_tool = EditSubTool::Merge;
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "edit-subtool-rotate",
                                "Rotate / Flip",
                                sub_tool == EditSubTool::Rotate,
                                cx.listener(|this, _, _, cx| {
                                    this.edit_ui.sub_tool = EditSubTool::Rotate;
                                    cx.notify();
                                }),
                            )),
                    ),
            );

        // Live progress banner with working Cancel
        if let Some(ref prog) = self.edit_ui.op_progress {
            let pct = prog.percent.clamp(0.0, 100.0);
            scroll_col = scroll_col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::accent_soft())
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
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child(format!(
                                        "{} · {:.0}% · {} written",
                                        prog.stage,
                                        pct,
                                        format_bytes_pub(prog.bytes_written)
                                    )),
                            )
                            .child(modal_btn(
                                "edit-cancel-op",
                                "Cancel",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.cancel_edit_op(cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(6.0))
                            .rounded_full()
                            .bg(Palette::canvas())
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative((pct as f32 / 100.0).clamp(0.02, 1.0)))
                                    .rounded_full()
                                    .bg(Palette::accent()),
                            ),
                    ),
            );
        }

        // Inline error notice
        if let Some(ref err) = self.edit_ui.op_error {
            scroll_col = scroll_col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(Palette::danger_soft())
                    .border_1()
                    .border_color(Palette::danger())
                    .text_xs()
                    .text_color(Palette::danger())
                    .child(div().flex_1().min_w_0().child(err.clone()))
                    .child(
                        div()
                            .id("edit-dismiss-err")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit_ui.op_error = None;
                                cx.notify();
                            }))
                            .child(lucide_icon(IconName::X, 12.0, Palette::danger())),
                    ),
            );
        }

        // Completed result card with Reveal button
        if let Some(ref res) = self.edit_ui.op_result {
            let reveal_path = res.output_path.clone();
            scroll_col = scroll_col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::ok_soft())
                    .border_1()
                    .border_color(Palette::ok())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::ok())
                                            .truncate()
                                            .child(format!(
                                                "Completed in {:.1}s · {}",
                                                res.elapsed_secs,
                                                short_name(&res.output_path)
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                format_bytes_pub(res.output_bytes),
                                                res.output_path
                                            )),
                                    ),
                            )
                            .child(modal_btn(
                                "edit-reveal-output",
                                "Reveal in Folder",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if let Err(err) = this.backend.reveal_output(&reveal_path) {
                                        this.set_error(err);
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .children(res.warnings.iter().map(|w| {
                        div()
                            .text_xs()
                            .text_color(Palette::warn())
                            .child(format!("Note: {w}"))
                    })),
            );
        }

        if sub_tool == EditSubTool::Merge {
            scroll_col = scroll_col.child(self.render_edit_merge_panel(
                &all_paths,
                &included_paths,
                cx,
            ));
        } else {
            scroll_col = scroll_col.child(self.render_edit_rotate_panel(&all_paths, cx));
        }

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(scroll_col.overflow_y_scrollbar())
    }

    fn render_edit_merge_panel(
        &self,
        all_paths: &[String],
        included_paths: &[String],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = self.active_rows();
        let suggested_out = default_merge_output_path(included_paths, self.edit_ui.merge_container);
        let can_run = included_paths.len() >= 2 && !self.edit_ui.op_busy;

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            // 1. Ordered Clip Sequence Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Clip Sequence ({} of {} included)",
                                        included_paths.len(),
                                        all_paths.len()
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(modal_btn(
                                        "edit-merge-select-all",
                                        "Select All",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.ensure_edit_order_synced();
                                            this.edit_ui.merge_excluded.clear();
                                            this.edit_ui.preflight = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "edit-merge-clear-all",
                                        "Clear",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.ensure_edit_order_synced();
                                            for p in &this.edit_ui.merge_order {
                                                this.edit_ui.merge_excluded.insert(p.clone());
                                            }
                                            this.edit_ui.preflight = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "edit-merge-natural-sort",
                                        "Natural Sort (00001→00002)",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.ensure_edit_order_synced();
                                            this.edit_ui.merge_order =
                                                sort_paths_naturally(&this.edit_ui.merge_order);
                                            this.edit_ui.preflight = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "edit-merge-check-compat",
                                        if self.edit_ui.preflight_busy {
                                            "Checking…"
                                        } else {
                                            "Check Compatibility"
                                        },
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.run_edit_merge_preflight(cx);
                                        }),
                                    )),
                            ),
                    )
                    .children(all_paths.iter().enumerate().map(|(idx, path)| {
                        let included = !self.edit_ui.merge_excluded.contains(path)
                            || self.edit_ui.synced_queue_id != self.active_queue_id();
                        let row_meta = rows
                            .and_then(|r| r.iter().find(|j| j.source_path == *path));
                        let codec_str = row_meta
                            .map(|r| {
                                if r.video_codec.is_empty() {
                                    "—".to_string()
                                } else {
                                    r.video_codec.clone()
                                }
                            })
                            .unwrap_or_else(|| "—".to_string());
                        let res_str = row_meta
                            .map(|r| r.resolution_label())
                            .unwrap_or_else(|| "—".to_string());
                        let dur_str = row_meta
                            .map(|r| format_duration_pub(r.duration_secs))
                            .unwrap_or_else(|| "—".to_string());
                        let size_str = row_meta
                            .map(|r| format_bytes_pub(r.effective_bytes()))
                            .unwrap_or_else(|| "—".to_string());
                        let is_ts = is_mpeg_ts_path(Path::new(path));
                        let p_toggle = path.clone();
                        let p_up = path.clone();
                        let p_down = path.clone();
                        let can_up = idx > 0;
                        let can_down = idx + 1 < all_paths.len();

                        div()
                            .id(SharedString::from(format!("edit-clip-row-{idx}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(if included {
                                Palette::canvas()
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(Palette::border())
                            .when(!included, |d| d.opacity(0.6))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(checkbox(
                                        SharedString::from(format!("edit-clip-chk-{idx}")),
                                        included,
                                        cx.listener(move |this, _, _, cx| {
                                            this.ensure_edit_order_synced();
                                            if this.edit_ui.merge_excluded.contains(&p_toggle) {
                                                this.edit_ui.merge_excluded.remove(&p_toggle);
                                            } else {
                                                this.edit_ui.merge_excluded.insert(p_toggle.clone());
                                            }
                                            this.edit_ui.preflight = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .w(px(22.0))
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(Palette::muted())
                                            .child(format!("#{}", idx + 1)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .truncate()
                                                            .child(short_name(path)),
                                                    )
                                                    .when(is_ts, |d| {
                                                        d.child(
                                                            div()
                                                                .px(px(5.0))
                                                                .py(px(1.0))
                                                                .rounded_full()
                                                                .bg(Palette::accent_soft())
                                                                .text_size(px(10.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Palette::accent_text())
                                                                .child("TS/M2TS"),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .truncate()
                                                    .child(format!(
                                                        "{codec_str} · {res_str} · {dur_str} · {size_str}"
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("edit-up-{idx}")))
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .when(can_up, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ensure_edit_order_synced();
                                                        if let Some(pos) = this
                                                            .edit_ui
                                                            .merge_order
                                                            .iter()
                                                            .position(|x| x == &p_up)
                                                        {
                                                            if pos > 0 {
                                                                this.edit_ui
                                                                    .merge_order
                                                                    .swap(pos, pos - 1);
                                                                this.edit_ui.preflight = None;
                                                                cx.notify();
                                                            }
                                                        }
                                                    }))
                                            })
                                            .when(!can_up, |d| d.opacity(0.35))
                                            .child(lucide_icon(
                                                IconName::ChevronUp,
                                                12.0,
                                                Palette::text(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("edit-down-{idx}")))
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .when(can_down, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ensure_edit_order_synced();
                                                        if let Some(pos) = this
                                                            .edit_ui
                                                            .merge_order
                                                            .iter()
                                                            .position(|x| x == &p_down)
                                                        {
                                                            if pos + 1
                                                                < this.edit_ui.merge_order.len()
                                                            {
                                                                this.edit_ui
                                                                    .merge_order
                                                                    .swap(pos, pos + 1);
                                                                this.edit_ui.preflight = None;
                                                                cx.notify();
                                                            }
                                                        }
                                                    }))
                                            })
                                            .when(!can_down, |d| d.opacity(0.35))
                                            .child(lucide_icon(
                                                IconName::ChevronDown,
                                                12.0,
                                                Palette::text(),
                                            )),
                                    ),
                            )
                    })),
            )
            // 2. Preflight Compatibility Card (if run)
            .when_some(self.edit_ui.preflight.as_ref(), |el, report| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(if report.all_compatible {
                            Palette::ok_soft()
                        } else {
                            Palette::warn_soft()
                        })
                        .border_1()
                        .border_color(if report.all_compatible {
                            Palette::ok()
                        } else {
                            Palette::warn()
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if report.all_compatible {
                                    Palette::ok()
                                } else {
                                    Palette::warn()
                                })
                                .child(if report.all_compatible {
                                    format!(
                                        "All {} clips compatible for lossless merge · {} · {}",
                                        report.clips.len(),
                                        format_duration_pub(Some(report.total_duration_secs)),
                                        format_bytes_pub(report.total_bytes)
                                    )
                                } else {
                                    "Stream mismatch detected — review warnings before lossless merge"
                                        .to_string()
                                }),
                        )
                        .children(report.warnings.iter().map(|w| {
                            div()
                                .text_xs()
                                .text_color(Palette::text())
                                .child(format!("• {w}"))
                        }))
                        .children(report.blocking_errors.iter().map(|e| {
                            div()
                                .text_xs()
                                .text_color(Palette::danger())
                                .child(format!("✕ {e}"))
                        })),
                )
            })
            // 3. Merge Settings & Single Primary CTA Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Merge Strategy"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(choice_pill(
                                                "edit-mm-auto",
                                                "Auto",
                                                self.edit_ui.merge_mode == MergeMode::Auto,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_mode = MergeMode::Auto;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-mm-ts",
                                                "Seamless TS/M2TS",
                                                self.edit_ui.merge_mode == MergeMode::SeamlessTs,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_mode =
                                                        MergeMode::SeamlessTs;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-mm-std",
                                                "Standard Concat",
                                                self.edit_ui.merge_mode
                                                    == MergeMode::StandardConcat,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_mode =
                                                        MergeMode::StandardConcat;
                                                    cx.notify();
                                                }),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Output Container"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(choice_pill(
                                                "edit-mc-mkv",
                                                "MKV (Recommended)",
                                                self.edit_ui.merge_container
                                                    == ContainerFormat::Mkv,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_container =
                                                        ContainerFormat::Mkv;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-mc-mp4",
                                                "MP4",
                                                self.edit_ui.merge_container
                                                    == ContainerFormat::Mp4,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_container =
                                                        ContainerFormat::Mp4;
                                                    cx.notify();
                                                }),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Chapters"),
                                    )
                                    .child(toggle_chip(
                                        "edit-merge-chapters",
                                        if self.edit_ui.merge_add_chapters {
                                            "✓ Add chapter markers per clip"
                                        } else {
                                            "Add chapter markers per clip"
                                        },
                                        self.edit_ui.merge_add_chapters,
                                        cx.listener(|this, _, _, cx| {
                                            this.edit_ui.merge_add_chapters =
                                                !this.edit_ui.merge_add_chapters;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(format!("Output: {suggested_out}")),
                            )
                            .child(
                                div()
                                    .when(!can_run, |d| d.opacity(0.5))
                                    .child(modal_btn(
                                        "edit-run-merge-btn",
                                        if self.edit_ui.op_busy {
                                            "Merging…".to_string()
                                        } else {
                                            format!("Merge {} Clips", included_paths.len())
                                        },
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            if can_run {
                                                this.run_edit_merge(cx);
                                            }
                                        }),
                                    )),
                            ),
                    ),
            )
    }

    fn render_edit_rotate_panel(
        &self,
        all_paths: &[String],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let target = self.effective_rotate_target();
        let target_is_ts = target
            .as_deref()
            .is_some_and(|p| is_mpeg_ts_path(Path::new(p)));
        let suggested_out = target
            .as_deref()
            .map(|p| {
                default_rotate_output_path(
                    p,
                    self.edit_ui.rotate_transform,
                    self.edit_ui.rotate_container,
                )
            })
            .unwrap_or_else(|| "—".to_string());
        let can_run =
            target.is_some() && self.edit_ui.rotate_transform.is_active() && !self.edit_ui.op_busy;

        let transforms = [
            (VideoTransform::Rotate90Cw, "90° CW"),
            (VideoTransform::Rotate180, "180°"),
            (VideoTransform::Rotate90Ccw, "90° CCW"),
            (VideoTransform::FlipHorizontal, "Flip H"),
            (VideoTransform::FlipVertical, "Flip V"),
        ];

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            // 1. Target Clip Picker
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child("Target Clip"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(all_paths.iter().enumerate().map(|(i, p)| {
                                let is_sel = target.as_deref() == Some(p.as_str());
                                let p_pick = p.clone();
                                choice_pill(
                                    SharedString::from(format!("edit-rot-clip-{i}")),
                                    short_name(p),
                                    is_sel,
                                    cx.listener(move |this, _, _, cx| {
                                        this.edit_ui.rotate_path = Some(p_pick.clone());
                                        cx.notify();
                                    }),
                                )
                            })),
                    ),
            )
            // 2. Transform Options & Single Primary CTA
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("Orientation / Flip"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(transforms.into_iter().enumerate().map(
                                        |(i, (tr, lbl))| {
                                            choice_pill(
                                                SharedString::from(format!("edit-rot-tr-{i}")),
                                                lbl,
                                                self.edit_ui.rotate_transform == tr,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.edit_ui.rotate_transform = tr;
                                                    cx.notify();
                                                }),
                                            )
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Rotation Method"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(choice_pill(
                                                "edit-rm-meta",
                                                "Lossless Metadata (Instant)",
                                                self.edit_ui.rotate_mode
                                                    == RotateMode::LosslessMetadata,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.rotate_mode =
                                                        RotateMode::LosslessMetadata;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-rm-bake",
                                                "Bake Pixels (Re-encode HEVC)",
                                                self.edit_ui.rotate_mode == RotateMode::BakePixels,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.rotate_mode =
                                                        RotateMode::BakePixels;
                                                    cx.notify();
                                                }),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Output Container"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(choice_pill(
                                                "edit-rc-mkv",
                                                "MKV",
                                                self.edit_ui.rotate_container
                                                    == ContainerFormat::Mkv,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.rotate_container =
                                                        ContainerFormat::Mkv;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-rc-mp4",
                                                "MP4",
                                                self.edit_ui.rotate_container
                                                    == ContainerFormat::Mp4,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.rotate_container =
                                                        ContainerFormat::Mp4;
                                                    cx.notify();
                                                }),
                                            )),
                                    ),
                            ),
                    )
                    .when(
                        target_is_ts && self.edit_ui.rotate_mode == RotateMode::LosslessMetadata,
                        |el| {
                            el.child(
                                div()
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::warn_soft())
                                    .border_1()
                                    .border_color(Palette::warn())
                                    .text_xs()
                                    .text_color(Palette::warn())
                                    .child(format!(
                                        "MPEG-TS / M2TS containers do not support rotation metadata; this clip will be losslessly remuxed to .{}.",
                                        self.edit_ui.rotate_container.ext()
                                    )),
                            )
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(format!("Output: {suggested_out}")),
                            )
                            .child(
                                div()
                                    .when(!can_run, |d| d.opacity(0.5))
                                    .child(modal_btn(
                                        "edit-run-rotate-btn",
                                        if self.edit_ui.op_busy {
                                            "Applying…".to_string()
                                        } else {
                                            "Apply Transform".to_string()
                                        },
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            if can_run {
                                                this.run_edit_rotate(cx);
                                            }
                                        }),
                                    )),
                            ),
                    ),
            )
    }

    pub(in crate::ui) fn render_edit_setup_panel(
        &self,
        el: Stateful<Div>,
        _cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        el.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(lucide_icon(
                            IconName::SlidersHorizontal,
                            12.5,
                            Palette::accent_text(),
                        ))
                        .child("Edit Mode Guide"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("• Merge Clips: Joins .m2ts, .mts, .ts, .mp4, and .mkv clips losslessly (-c copy). Use Seamless TS/M2TS for FAT32 camcorder splits, or Standard Concat for chapter markers."),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("• Rotate / Flip: Lossless Metadata updates the display matrix instantaneously without re-encoding. .m2ts/.ts files auto-remux into .mkv or .mp4. Bake Pixels transposes pixels with HEVC for universal compatibility."),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("• Non-destructive: Outputs are written atomically beside the first input clip so originals stay untouched."),
                ),
        )
    }
}
