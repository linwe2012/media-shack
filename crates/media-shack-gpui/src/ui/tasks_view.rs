use super::app_shell::{format_bytes_pub, MediaShackApp};
use super::slider::{MediaSlider, MediaSliderEvent};
use crate::analysis::CacheStats;
use crate::tasks::{ResourceBudgets, TaskRecord};
use crate::ui::components::{lucide_icon, modal_backdrop, modal_btn};
use crate::ui::theme::Palette;
use crate::updater::{UpdateCheckResult, UpdateDownloadProgress};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Clone, Default)]
pub struct TasksUiState {
    pub tasks: Vec<TaskRecord>,
    pub loaded: bool,
    pub refresh_failed: bool,
    pub refreshing: bool,
    pub refresh_again: bool,
    pub stats_refreshing: bool,
    pub encryption_saving: bool,
    pub encryption_from_privacy: bool,
    pub checking_conversion: bool,
    pub encryption_error: Option<String>,
    pub budgets: Option<ResourceBudgets>,
    pub cache_stats: Option<CacheStats>,
    pub cpu_workers_slider: Option<Entity<MediaSlider>>,
    pub disk_io_slider: Option<Entity<MediaSlider>>,
    pub cache_mb_slider: Option<Entity<MediaSlider>>,
    pub update_result: Option<UpdateCheckResult>,
    pub updating: bool,
    pub update_progress: Option<UpdateDownloadProgress>,
    pub update_error: Option<String>,
    pub update_downloaded_path: Option<String>,
    pub update_confirm_force: bool,
}

impl TasksUiState {
    pub fn preview_conversion(&self) -> Option<&TaskRecord> {
        self.tasks.iter().find(|t| t.is_preview_conversion())
    }

    pub fn conversion_busy(&self) -> bool {
        self.encryption_saving || self.checking_conversion ||
            self.preview_conversion().is_some_and(TaskRecord::is_active)
    }

    pub fn should_poll(&self) -> bool {
        self.refresh_failed || self.checking_conversion || self.tasks.iter().any(TaskRecord::is_active)
    }
}

impl MediaShackApp {
    pub(super) fn ensure_tasks_sliders(&mut self, cx: &mut Context<Self>) {
        let budgets = self.tasks_ui.budgets.clone().unwrap_or_default();
        if self.tasks_ui.cpu_workers_slider.is_none() {
            let s = cx.new(|_| MediaSlider::new(1.0, 32.0, 1.0, budgets.cpu_workers as f32));
            cx.subscribe(&s, |this, _, ev: &MediaSliderEvent, cx| {
                let MediaSliderEvent::Change(val) = *ev;
                let mut next = this.tasks_ui.budgets.clone().unwrap_or_default();
                next.cpu_workers = (val.round() as usize).clamp(1, 32);
                match this.backend.tasks_save_budgets(next) {
                    Ok(saved) => this.tasks_ui.budgets = Some(saved),
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            })
            .detach();
            self.tasks_ui.cpu_workers_slider = Some(s);
        }
        if self.tasks_ui.disk_io_slider.is_none() {
            let s = cx.new(|_| MediaSlider::new(1.0, 8.0, 1.0, budgets.disk_io_concurrency as f32));
            cx.subscribe(&s, |this, _, ev: &MediaSliderEvent, cx| {
                let MediaSliderEvent::Change(val) = *ev;
                let mut next = this.tasks_ui.budgets.clone().unwrap_or_default();
                next.disk_io_concurrency = (val.round() as usize).clamp(1, 8);
                match this.backend.tasks_save_budgets(next) {
                    Ok(saved) => this.tasks_ui.budgets = Some(saved),
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            })
            .detach();
            self.tasks_ui.disk_io_slider = Some(s);
        }
        if self.tasks_ui.cache_mb_slider.is_none() {
            let s = cx.new(|_| MediaSlider::new(256.0, 16384.0, 256.0, budgets.cache_max_mb as f32));
            cx.subscribe(&s, |this, _, ev: &MediaSliderEvent, cx| {
                let MediaSliderEvent::Change(val) = *ev;
                let mut next = this.tasks_ui.budgets.clone().unwrap_or_default();
                next.cache_max_mb = (val.round() as usize).clamp(256, 16384);
                match this.backend.tasks_save_budgets(next) {
                    Ok(saved) => this.tasks_ui.budgets = Some(saved),
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            })
            .detach();
            self.tasks_ui.cache_mb_slider = Some(s);
        }
    }

    // Read the task registry separately from the (potentially very large)
    // cache tree. Invalidations coalesce; a slow read cannot clear newer work.
    pub(super) fn refresh_background_tasks(&mut self, cx: &mut Context<Self>) {
        if self.tasks_ui.refreshing {
            self.tasks_ui.refresh_again = true;
            return;
        }
        self.tasks_ui.refreshing = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let rows = cx.background_executor().spawn(async move { backend.tasks_list() }).await;
            let _ = this.update(cx, |app, cx| {
                app.tasks_ui.refreshing = false;
                if std::mem::take(&mut app.tasks_ui.refresh_again) {
                    app.refresh_background_tasks(cx);
                    return;
                }
                match rows {
                    Ok(rows) => {
                        app.tasks_ui.tasks = rows;
                        app.tasks_ui.loaded = true;
                        app.tasks_ui.refresh_failed = false;
                        app.tasks_ui.checking_conversion = false;
                    }
                    // Keep the last known snapshot instead of reporting a false Idle.
                    Err(_) => app.tasks_ui.refresh_failed = true,
                }
                app.notify_settings_view(cx);
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn refresh_tasks_and_cache(&mut self, cx: &mut Context<Self>) {
        self.refresh_background_tasks(cx);
        if let Ok(b) = self.backend.tasks_get_budgets() {
            self.tasks_ui.budgets = Some(b);
        }
        if !self.tasks_ui.stats_refreshing {
            self.tasks_ui.stats_refreshing = true;
            let backend = self.backend.clone();
            cx.spawn(async move |this, cx| {
                let stats = cx.background_executor().spawn(async move { backend.cache_get_stats() }).await;
                let _ = this.update(cx, |app, cx| {
                    app.tasks_ui.stats_refreshing = false;
                    if let Ok(stats) = stats { app.tasks_ui.cache_stats = Some(stats); }
                    app.notify_settings_view(cx);
                    cx.notify();
                });
            }).detach();
        }
        self.ensure_tasks_sliders(cx);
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
            .filter(|t| t.is_controllable())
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
                            .child(lucide_icon(
                                IconName::ListTodo,
                                16.0,
                                Palette::accent_text(),
                            ))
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
                                            match this.backend.tasks_cancel_all() {
                                                Ok(n) => this.set_status(format!(
                                                    "Stopped {n} background task(s)."
                                                )),
                                                Err(e) => this.set_error(e),
                                            }
                                            this.refresh_tasks_and_cache(cx);
                                        }))
                                        .child(format!("Stop tasks ({active_tasks_cnt})")),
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
            // Resource Budgets (sliders)
            .child({
                let b_thr = budgets.clone();
                let cache_label = if budgets.cache_max_mb >= 1024 {
                    format!("{:.1} GB", budgets.cache_max_mb as f64 / 1024.0)
                } else {
                    format!("{} MB", budgets.cache_max_mb)
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(Palette::surface_elevated())
                    .border_1()
                    .border_color(Palette::border())
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Organize Resource Budgets"),
                            )
                            .child(modal_btn(
                                "tm-throttle",
                                if budgets.throttle_analysis_while_transcoding {
                                    "Pause Analysis During Encode: On"
                                } else {
                                    "Pause Analysis During Encode: Off"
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
                    .when_some(tu.cpu_workers_slider.clone(), |d, slider| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .child("CPU Workers (duplicate scan & analysis)"),
                                        )
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_text())
                                                .child(format!("{}", budgets.cpu_workers)),
                                        ),
                                )
                                .child(slider),
                        )
                    })
                    .when_some(tu.disk_io_slider.clone(), |d, slider| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .child("Disk I/O Concurrency (folder scans & integrity)"),
                                        )
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_text())
                                                .child(format!("{}", budgets.disk_io_concurrency)),
                                        ),
                                )
                                .child(slider),
                        )
                    })
                    .when_some(tu.cache_mb_slider.clone(), |d, slider| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .child("Analysis Cache Budget"),
                                        )
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_text())
                                                .child(cache_label),
                                        ),
                                )
                                .child(slider),
                        )
                    })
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
                        .child(div().text_color(Palette::text()).child(format!(
                            "Visual & Analysis Cache: {} ({} files)",
                            format_bytes_pub(cs.total_bytes),
                            cs.file_count
                        )))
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
                                            Ok(n) => this.set_status(format!(
                                                "Cleared {n} cached file hashes."
                                            )),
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
                                                this.set_status(format!(
                                                    "Freed {} visual cache.",
                                                    format_bytes_pub(freed)
                                                ));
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
                                        .child(
                                            "No background tasks recorded yet.",
                                        ),
                                )
                            })
                            .children(tu.tasks.iter().map(|t| {
                                let i = &t.id;
                                let tid_p = t.id.clone();
                                let tid_r = t.id.clone();
                                let tid_c = t.id.clone();
                                let is_paused = t.state == "paused";
                                let can_control = t.is_controllable();
                                let is_recoverable = matches!(
                                    t.state.as_str(),
                                    "failed" | "partial" | "interrupted" | "canceled"
                                );
                                let is_error_state =
                                    matches!(t.state.as_str(), "failed" | "partial" | "interrupted");
                                let is_library_task = t.task_type.contains("scan_library")
                                    || t.category == "scan"
                                    || t.category == "catalog";
                                let recovery_hint = task_recovery_workspace(&t.task_type, &t.category);
                                let detail_msg = t.error_message.clone().or_else(|| {
                                    match t.state.as_str() {
                                        "failed" => Some("Task failed — no details recorded.".to_string()),
                                        "interrupted" => Some("Interrupted before completion — re-run from its workspace.".to_string()),
                                        "canceled" => Some("Canceled before completion.".to_string()),
                                        _ => None,
                                    }
                                });
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if is_error_state {
                                        Palette::danger()
                                    } else {
                                        Palette::border()
                                    })
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(if t.has_measured_progress() {
                                                        format!("{} [{}] · {:.0}%", t.display_name(), t.state, t.progress_pct)
                                                    } else {
                                                        format!("{} [{}]", t.display_name(), t.state)
                                                    }),
                                            )
                                            .when_some(t.throughput_label.as_ref().filter(|_| !is_recoverable), |d2, lbl| {
                                                d2.child(
                                                    div()
                                                        .text_color(Palette::muted())
                                                        .child(lbl.clone()),
                                                )
                                            })
                                            .when_some(detail_msg, |d2, msg| {
                                                d2.child(
                                                    div()
                                                        .text_color(if is_error_state {
                                                            Palette::danger()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .child(msg),
                                                )
                                            }),
                                    )
                                    .when(t.is_active() && !can_control, |d| d.child("Cannot stop after launch"))
                                    .when(can_control, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .gap(px(4.0))
                                                .child(modal_btn(
                                                    SharedString::from(format!("tm-pr-{i}")),
                                                    if is_paused { "Resume" } else { "Pause" },
                                                    false,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let res = if is_paused {
                                                            this.backend.tasks_resume(&tid_p)
                                                        } else {
                                                            this.backend.tasks_pause(&tid_r)
                                                        };
                                                        if let Err(e) = res {
                                                            this.set_error(e);
                                                        }
                                                        this.refresh_tasks_and_cache(cx);
                                                    }),
                                                ))
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "tm-cx-{i}"
                                                        )))
                                                        .px(px(8.0))
                                                        .py(px(3.0))
                                                        .rounded(px(6.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::danger_soft())
                                                        .border_1()
                                                        .border_color(Palette::danger())
                                                        .text_xs()
                                                        .text_color(Palette::danger())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Err(e) = this
                                                                    .backend
                                                                    .tasks_cancel(&tid_c)
                                                                {
                                                                    this.set_error(e);
                                                                }
                                                                this.refresh_tasks_and_cache(cx);
                                                            },
                                                        ))
                                                        .child("Stop"),
                                                ),
                                        )
                                    })
                                    .when(is_recoverable, |d| {
                                        d.child(if is_library_task {
                                            modal_btn(
                                                SharedString::from(format!("tm-go-{i}")),
                                                "Open Library",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.library_view_active = true;
                                                    this.tasks_modal_open = false;
                                                    cx.notify();
                                                }),
                                            )
                                            .into_any_element()
                                        } else {
                                            div()
                                                .px(px(7.0))
                                                .py(px(3.0))
                                                .rounded(px(6.0))
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_color(Palette::muted())
                                                .child(format!("Re-run in {recovery_hint}"))
                                                .into_any_element()
                                        })
                                    })
                                    .when(t.state == "completed", |d| {
                                        d.child(
                                            div()
                                                .text_color(Palette::muted())
                                                .child("Done"),
                                        )
                                    })
                            }))
                            .overflow_y_scrollbar(),
                    ),
            )
    }
}

fn task_recovery_workspace(task_type: &str, category: &str) -> &'static str {
    let tt = task_type.to_ascii_lowercase();
    let cat = category.to_ascii_lowercase();
    if tt == "cache_encryption_migration" {
        "Settings → Cache Management"
    } else if tt.contains("duplicate") || cat == "duplicates" {
        "Duplicates"
    } else if tt.contains("scan_library") || cat == "scan" || cat == "catalog" {
        "Library"
    } else if tt.contains("ocr") || cat == "ocr" || tt.contains("semantic") || tt.contains("face") {
        "Organize"
    } else if tt.contains("repair") || cat == "repair" {
        "Repair"
    } else if tt.contains("integrity") || cat == "integrity" {
        "Integrity"
    } else {
        "its workspace"
    }
}
