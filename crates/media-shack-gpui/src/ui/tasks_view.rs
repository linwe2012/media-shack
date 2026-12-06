use super::app_shell::{format_bytes_pub, lucide_icon, MediaShackApp};
use crate::analysis::CacheStats;
use crate::tasks::{ResourceBudgets, TaskRecord};
use crate::ui::palette::{modal_backdrop, modal_btn};
use crate::ui::theme::Palette;
use crate::updater::{UpdateCheckResult, UpdateDownloadProgress};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Debug, Clone, Default)]
pub struct TasksUiState {
    pub tasks: Vec<TaskRecord>,
    pub budgets: Option<ResourceBudgets>,
    pub cache_stats: Option<CacheStats>,
    pub update_result: Option<UpdateCheckResult>,
    pub updating: bool,
    pub update_progress: Option<UpdateDownloadProgress>,
    pub update_error: Option<String>,
    pub update_downloaded_path: Option<String>,
    pub update_confirm_force: bool,
}

impl MediaShackApp {
    pub(super) fn refresh_tasks_and_cache(&mut self, cx: &mut Context<Self>) {
        if let Ok(t) = self.backend.tasks_list() {
            self.tasks_ui.tasks = t;
        }
        if let Ok(b) = self.backend.tasks_get_budgets() {
            self.tasks_ui.budgets = Some(b);
        }
        if let Ok(c) = self.backend.cache_get_stats() {
            self.tasks_ui.cache_stats = Some(c);
        }
        cx.notify();
    }

    pub(super) fn render_tasks_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        modal_backdrop(
            "tasks-modal-backdrop",
            cx.listener(|this, _, _, cx| {
                this.tasks_modal_open = false;
                cx.notify();
            }),
            div()
                .w(px(700.0))
                .max_h(px(620.0))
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
                .child(self.render_tasks_panel_body(true, cx)),
        )
    }

    pub(super) fn render_tasks_panel_body(&self, show_close: bool, cx: &mut Context<Self>) -> Div {
        let tu = &self.tasks_ui;
        let budgets = tu.budgets.clone().unwrap_or_default();
        let active_tasks_cnt = tu
            .tasks
            .iter()
            .filter(|t| matches!(t.state.as_str(), "queued" | "running" | "paused"))
            .count();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(lucide_icon(IconName::ListTodo, 16.0, Palette::accent_text()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Task Manager, Resource Budgets & Cache"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(active_tasks_cnt > 0, |d| {
                                d.child(
                                    div()
                                        .id("tm-stop-all")
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .text_xs()
                                        .text_color(Palette::danger())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let _ = this.backend.tasks_cancel_all();
                                            this.refresh_tasks_and_cache(cx);
                                        }))
                                        .child(format!("Stop All ({active_tasks_cnt})")),
                                )
                            })
                            .child(modal_btn(
                                "tm-refresh",
                                "Refresh",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.refresh_tasks_and_cache(cx);
                                }),
                            ))
                            .when(show_close, |d| {
                                d.child(modal_btn(
                                    "tm-close",
                                    "Close",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.tasks_modal_open = false;
                                        cx.notify();
                                    }),
                                ))
                            }),
                    ),
            )
                // Resource Budgets
                .child({
                    let b_cpu_dec = budgets.clone();
                    let b_cpu_inc = budgets.clone();
                    let b_gpu_dec = budgets.clone();
                    let b_gpu_inc = budgets.clone();
                    let b_mem_dec = budgets.clone();
                    let b_mem_inc = budgets.clone();
                    let b_ff_dec = budgets.clone();
                    let b_ff_inc = budgets.clone();
                    let b_io_dec = budgets.clone();
                    let b_io_inc = budgets.clone();
                    let b_cache_dec = budgets.clone();
                    let b_cache_inc = budgets.clone();
                    let b_thr = budgets.clone();
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .bg(Palette::surface_elevated())
                        .border_1()
                        .border_color(Palette::border())
                        .text_xs()
                        .child(
                            div()
                                .text_color(Palette::text())
                                .child(format!(
                                    "CPU: {} · GPU: {} · RAM: {} MB · Disk I/O: {} · FFmpeg: {} · Cache: {} MB",
                                    budgets.cpu_workers,
                                    budgets.gpu_concurrency,
                                    budgets.memory_limit_mb,
                                    budgets.disk_io_concurrency,
                                    budgets.max_ffmpeg_processes,
                                    budgets.cache_max_mb
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.0))
                                .child(modal_btn(
                                    "tm-cpu-dec",
                                    "− CPU",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_cpu_dec.clone();
                                        next.cpu_workers = next.cpu_workers.saturating_sub(1).max(1);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-cpu-inc",
                                    "+ CPU",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_cpu_inc.clone();
                                        next.cpu_workers = (next.cpu_workers + 1).min(32);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-gpu-dec",
                                    "− GPU",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_gpu_dec.clone();
                                        next.gpu_concurrency = next.gpu_concurrency.saturating_sub(1).max(1);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-gpu-inc",
                                    "+ GPU",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_gpu_inc.clone();
                                        next.gpu_concurrency = (next.gpu_concurrency + 1).min(8);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-mem-dec",
                                    "−512M RAM",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_mem_dec.clone();
                                        next.memory_limit_mb = next.memory_limit_mb.saturating_sub(512).max(512);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-mem-inc",
                                    "+512M RAM",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_mem_inc.clone();
                                        next.memory_limit_mb = (next.memory_limit_mb + 512).min(65_536);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-ff-dec",
                                    "− FFmpeg",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_ff_dec.clone();
                                        next.max_ffmpeg_processes = next.max_ffmpeg_processes.saturating_sub(1).max(1);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-ff-inc",
                                    "+ FFmpeg",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_ff_inc.clone();
                                        next.max_ffmpeg_processes = (next.max_ffmpeg_processes + 1).min(8);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-io-dec",
                                    "− I/O",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_io_dec.clone();
                                        next.disk_io_concurrency = next.disk_io_concurrency.saturating_sub(1).max(1);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-io-inc",
                                    "+ I/O",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_io_inc.clone();
                                        next.disk_io_concurrency = (next.disk_io_concurrency + 1).min(16);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-cache-dec",
                                    "−256M Cache",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_cache_dec.clone();
                                        next.cache_max_mb = next.cache_max_mb.saturating_sub(256).max(256);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-cache-inc",
                                    "+256M Cache",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_cache_inc.clone();
                                        next.cache_max_mb = (next.cache_max_mb + 256).min(32_768);
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "tm-throttle",
                                    if budgets.throttle_analysis_while_transcoding {
                                        "Throttle During Encode: On"
                                    } else {
                                        "Throttle During Encode: Off"
                                    },
                                    budgets.throttle_analysis_while_transcoding,
                                    cx.listener(move |this, _, _, cx| {
                                        let mut next = b_thr.clone();
                                        next.throttle_analysis_while_transcoding =
                                            !next.throttle_analysis_while_transcoding;
                                        match this.backend.tasks_save_budgets(next) {
                                            Ok(saved) => this.tasks_ui.budgets = Some(saved),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                )),
                        )
                })
                // Cache & Hash Cache
                .when_some(tu.cache_stats.as_ref(), |d, cs| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .child(
                                div()
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Visual & Analysis Cache: {} ({} files)",
                                        format_bytes_pub(cs.total_bytes),
                                        cs.file_count
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(5.0))
                                    .child(modal_btn(
                                        "tm-clear-hash",
                                        "Clear Hash Cache",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            match this.backend.clear_hash_cache() {
                                                Ok(n) => this.set_status(format!("Cleared {n} cached file hashes.")),
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "tm-clear-cache",
                                        "Clear Visual Cache",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            match this.backend.cache_clear() {
                                                Ok(freed) => {
                                                    this.set_status(format!("Freed {} visual cache.", format_bytes_pub(freed)));
                                                    this.refresh_tasks_and_cache(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                })
                // Background Tasks List
                .child(
                    div()
                        .flex_1()
                        .min_h(px(180.0))
                        .max_h(px(280.0))
                        .w_full()
                        .overflow_hidden()
                        .child(
                    div()
                        .id("tm-tasks-list")
                        .size_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .when(tu.tasks.is_empty(), |d| {
                            d.child(
                                div()
                                    .p(px(16.0))
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("No background scan/AI/integrity tasks recorded yet."),
                            )
                        })
                        .children(tu.tasks.iter().enumerate().map(|(i, t)| {
                            let tid_p = t.id.clone();
                            let tid_r = t.id.clone();
                            let tid_c = t.id.clone();
                            let is_paused = t.state == "paused";
                            let is_active = matches!(t.state.as_str(), "queued" | "running" | "paused");
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child(format!(
                                                    "{} [{}] · {:.0}%",
                                                    t.task_type, t.state, t.progress_pct
                                                )),
                                        )
                                        .when_some(t.throughput_label.as_ref(), |d2, lbl| {
                                            d2.child(div().text_color(Palette::muted()).child(lbl.clone()))
                                        }),
                                )
                                .when(is_active, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(modal_btn(
                                                SharedString::from(format!("tm-pr-{i}")),
                                                if is_paused { "Resume" } else { "Pause" },
                                                false,
                                                cx.listener(move |this, _, _, cx| {
                                                    let _ = if is_paused {
                                                        this.backend.tasks_resume(&tid_p)
                                                    } else {
                                                        this.backend.tasks_pause(&tid_r)
                                                    };
                                                    this.refresh_tasks_and_cache(cx);
                                                }),
                                            ))
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("tm-cx-{i}")))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::danger_soft())
                                                    .border_1()
                                                    .border_color(Palette::danger())
                                                    .text_xs()
                                                    .text_color(Palette::danger())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let _ = this.backend.tasks_cancel(&tid_c);
                                                        this.refresh_tasks_and_cache(cx);
                                                    }))
                                                    .child("Stop"),
                                            ),
                                    )
                                })
                        }))
                        .overflow_y_scrollbar(),
                        ),
                )
    }
}
