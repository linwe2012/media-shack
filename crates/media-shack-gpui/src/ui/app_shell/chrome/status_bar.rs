use super::super::helpers::*;
use super::super::MediaShackApp;
use crate::backend::ImportPhase;
use crate::models::JobStatus;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use chrono::{DateTime, Local, Utc};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;

fn format_bg_last_run(ts_secs: Option<i64>, running_now: bool) -> String {
    if running_now {
        return "Running now".to_string();
    }
    let Some(ts) = ts_secs.filter(|&v| v > 0) else {
        return "Last ran: Never".to_string();
    };
    let now = Utc::now().timestamp();
    let diff = (now - ts).max(0);
    let local_str = DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| {
            let local: DateTime<Local> = dt.into();
            if diff < 86_400 {
                local.format("%H:%M").to_string()
            } else {
                local.format("%b %d · %H:%M").to_string()
            }
        })
        .unwrap_or_default();
    if diff < 60 {
        "Last ran just now".to_string()
    } else if diff < 3_600 {
        format!("Last ran {}m ago · {local_str}", diff / 60)
    } else if diff < 86_400 {
        format!("Last ran {}h ago · {local_str}", diff / 3_600)
    } else {
        format!("Last ran {local_str}")
    }
}

impl MediaShackApp {
    pub(in crate::ui) fn render_status_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vw: f32 = window.viewport_size().width.into();
        let show_status_text = vw >= 780.0;
        let show_tools = vw >= 780.0;
        let show_sandbox = vw >= 560.0;
        let power_active = self
            .meta
            .as_ref()
            .map(|s| s.power_assertion_active)
            .unwrap_or(false);
        let tools_ok = self
            .meta
            .as_ref()
            .map(|s| s.tools.discovered)
            .unwrap_or(false);
        let tools_label: String = if tools_ok {
            let short_ver = self
                .meta
                .as_ref()
                .and_then(|s| s.tools.capabilities.as_ref())
                .and_then(|c| extract_ffmpeg_short_version(&c.ffmpeg_version));
            match short_ver {
                Some(ver) => format!("FFmpeg v{ver}"),
                None => "FFmpeg ready".to_string(),
            }
        } else {
            "Install FFmpeg".to_string()
        };

        // (label, optional_percent_0_to_100, accent_tone)
        let mut active_tasks: Vec<(String, Option<f64>, bool)> = Vec::new();
        if let Some(ref prog) = self.import_progress {
            match prog.phase {
                ImportPhase::ScanningFiles => active_tasks.push((
                    format!(
                        "Scanning files · {} dir(s) · {} found",
                        format_thousands(prog.dirs_scanned),
                        format_thousands(prog.files_found),
                    ),
                    None,
                    true,
                )),
                ImportPhase::ProbingMetadata => {
                    let pct = if prog.probed_total > 0 {
                        ((prog.probed_done as f64 / prog.probed_total as f64) * 100.0)
                            .clamp(0.0, 100.0)
                    } else {
                        100.0
                    };
                    active_tasks.push((
                        format!(
                            "Probing {}/{} · {}",
                            format_thousands(prog.probed_done),
                            format_thousands(prog.probed_total),
                            prog.current_item
                        ),
                        Some(pct),
                        true,
                    ));
                }
                ImportPhase::SavingCatalog => {
                    active_tasks.push(("Saving catalog…".to_string(), Some(98.0), true));
                }
            }
        }
        for kind in [
            crate::backend_ext::OrganizeOpKind::TabDuplicates,
            crate::backend_ext::OrganizeOpKind::Watermarks,
            crate::backend_ext::OrganizeOpKind::TagSuggestions,
            crate::backend_ext::OrganizeOpKind::Faces,
            crate::backend_ext::OrganizeOpKind::CatalogDuplicates,
        ] {
            if let Some(op) = self.organize_ui.active_ops.get(&kind) {
                let mut lbl = if op.phase.is_empty() {
                    op.label.clone()
                } else {
                    format!("{}: {}", op.label, op.phase)
                };
                if op.total > 0 {
                    lbl.push_str(&format!(
                        " {}/{}",
                        format_thousands(op.done),
                        format_thousands(op.total)
                    ));
                }
                active_tasks.push((lbl, op.pct, true));
            }
        }
        if self.is_generating_stress {
            active_tasks.push(("Generating 100k…".to_string(), None, false));
        }
        if self.is_rescanning {
            active_tasks.push(("Rescanning…".to_string(), None, true));
        }
        if self.reloading_ffprobe_tab {
            active_tasks.push(("Reloading ffprobe…".to_string(), None, false));
        }
        if self.settings.ocr_downloading {
            let prog = crate::intelligence::get_model_download_progress("ocr");
            let pct = prog.as_ref().and_then(|p| p.percent);
            let lbl = match pct {
                Some(p) => format!("Downloading PP-OCRv6 ({p:.0}%)…"),
                None => "Downloading PP-OCRv6…".to_string(),
            };
            active_tasks.push((lbl, pct, false));
        }
        if self.organize_ui.vision_downloading {
            let prog = crate::intelligence::get_model_download_progress("vision");
            let pct = prog.as_ref().and_then(|p| p.percent);
            let lbl = match pct {
                Some(p) => format!("Downloading SigLIP 2 ({p:.0}%)…"),
                None => "Downloading SigLIP 2…".to_string(),
            };
            active_tasks.push((lbl, pct, false));
        }
        if self.organize_ui.face_downloading {
            let prog = crate::intelligence::get_model_download_progress("face");
            let pct = prog.as_ref().and_then(|p| p.percent);
            let lbl = match pct {
                Some(p) => format!("Downloading Face Models ({p:.0}%)…"),
                None => "Downloading Face Models…".to_string(),
            };
            active_tasks.push((lbl, pct, false));
        }
        if self.preview.preview_frame_loading {
            let file_name = self
                .transcode.detail_job_record
                .as_ref()
                .filter(|j| self.preview.preview_job_id.as_deref() == Some(j.id.as_str()))
                .map(|j| {
                    std::path::Path::new(&j.source_path)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| j.source_rel_path.clone())
                })
                .unwrap_or_else(|| "media".to_string());
            active_tasks.push((format!("Loading preview · {file_name}"), None, true));
        }
        if self.preview.poster_bg_loading_active || !self.preview.poster_inflight_keys.is_empty() {
            let total = self.preview.poster_warm_total.max(self.preview.poster_inflight_keys.len());
            let done = self.preview.poster_warm_done.min(total);
            let pct = if total > 0 {
                Some(((done as f64 / total as f64) * 100.0).clamp(0.0, 99.0))
            } else {
                None
            };
            active_tasks.push((format!("Loading previews {done}/{total}"), pct, false));
        }
        if self.loading_tab_id.is_some() {
            active_tasks.push(("Loading tab…".to_string(), None, false));
        }
        for source in &self.transcode.replace_in_flight_sources {
            let name = std::path::Path::new(source)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| source.clone());
            active_tasks.push((format!("Replacing original · {name}"), None, true));
        }

        let running_encodes = self.ordered_running_encodes();

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(26.0))
            .pl(px(12.0))
            .pr(px(0.0))
            .bg(Palette::tab_strip())
            .border_t_1()
            .border_color(Palette::border())
            .text_size(px(11.5))
            .text_color(Palette::muted())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_start()
                    .flex_1()
                    .h_full()
                    .gap(px(10.0))
                    .child(if let Some(oldest) = running_encodes.first().cloned() {
                        let total_running = running_encodes.len();
                        let file_name = oldest.file_name;
                        let pct_opt = oldest.pct;
                        let extra = total_running.saturating_sub(1);
                        let verb = match oldest.status {
                            JobStatus::Verifying => "Verifying",
                            JobStatus::Publishing => "Publishing",
                            _ => "Encoding",
                        };
                        let tip = if extra > 0 {
                            format!("{verb} {file_name} (+{extra} more) — click to view all running tasks")
                        } else {
                            format!("{verb} {file_name} — click to inspect")
                        };
                        div()
                            .id("btn-status-running-encodes")
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.0))
                            .h(px(22.0))
                            .px(px(6.0))
                            .ml(px(-6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(if self.transcode.running_encodes_popover_open {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .border_1()
                            .border_color(if self.transcode.running_encodes_popover_open {
                                Palette::accent_border()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| {
                                s.bg(Palette::accent_soft())
                                    .border_color(Palette::accent_border())
                            })
                            .text_size(px(11.5))
                            .tooltip(shell_tooltip(tip))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lineage_popover_open = false;
                                this.transcode.running_encodes_popover_open = !this.transcode.running_encodes_popover_open;
                                cx.notify();
                            }))
                            .child(status_dot(6.0, Palette::accent()))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .flex_shrink_0()
                                    .child(verb),
                            )
                            .child(
                                div()
                                    .max_w(px(180.0))
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::text())
                                    .child(file_name),
                            )
                            .when_some(pct_opt, |d, pct| {
                                let clamped = pct.clamp(0.0, 100.0);
                                let ratio = (clamped / 100.0).clamp(0.03, 1.0) as f32;
                                d.child(
                                    progress_bar(ratio, 4.0, Palette::accent())
                                        .w(px(44.0))
                                        .bg(Palette::canvas()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child(format!("{:.0}%", clamped)),
                                )
                            })
                            .when(extra > 0, |d| {
                                d.child(
                                    pill_badge(format!("+{extra}"), Palette::accent(), rgb(0xffffff))
                                        .px(px(5.0))
                                        .py(px(0.0))
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD),
                                )
                            })
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .flex_shrink_0()
                            .child(status_dot(
                                6.0,
                                if power_active {
                                    Palette::warn()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .when(show_status_text, |el| {
                                el.child(
                                    div()
                                        .text_color(Palette::text())
                                        .child(if power_active { "Awake" } else { "Idle" }),
                                )
                            })
                            .into_any_element()
                    })

                    .children(active_tasks.into_iter().map(|(lbl, pct_opt, accent)| {
                        let is_preview_batch = lbl.starts_with("Loading previews");
                        let on_demand_preview = self.preview.preview_frame_loading.then(|| {
                            self.transcode.detail_job_record
                                .as_ref()
                                .filter(|j| self.preview.preview_job_id.as_deref() == Some(j.id.as_str()))
                                .map(|j| j.source_path.clone())
                        }).flatten();
                        let mut preview_jobs = self.preview.poster_warm_sources.clone();
                        if let Some(src) = on_demand_preview.as_ref() {
                            if !preview_jobs.contains(src) {
                                preview_jobs.insert(0, src.clone());
                            }
                        }
                        let preview_open = self.preview.preview_jobs_popover_open;
                        let inflight = self.preview.poster_inflight_keys.clone();
                        let cached = self.preview.poster_cache_paths.keys().cloned().collect::<HashSet<_>>();
                        let failed = self.preview.poster_error_by_source.keys().cloned().collect::<HashSet<_>>();
                        let failure_reasons = self.preview.poster_error_by_source.clone();
                        let fg = if accent {
                            Palette::accent_text()
                        } else {
                            Palette::text()
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(8.0))
                            .py(px(1.5))
                            .rounded_full()
                            .bg(if accent {
                                Palette::accent_soft()
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(if accent {
                                Palette::accent_border()
                            } else {
                                Palette::border()
                            })
                            .text_size(px(11.0))
                            .text_color(fg)
                            .when(is_preview_batch, |d| {
                                d.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    this.preview.preview_jobs_popover_open = !this.preview.preview_jobs_popover_open;
                                    cx.notify();
                                }))
                            })
                            .child(lucide_icon(IconName::RefreshCw, 10.0, fg))
                            .child(
                                div()
                                    .max_w(px(220.0))
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(lbl),
                            )
                            .when(is_preview_batch && preview_open, |d| {
                                d.child(deferred(
                                    div()
                                        .absolute()
                                        .bottom(px(36.0))
                                        .left_0()
                                        .w(px(360.0))
                                        .max_h(px(320.0))
                                        .p(px(8.0))
                                        .rounded(px(9.0))
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(Palette::border_strong())
                                        .shadow_md()
                                        .id("preview-jobs-list")
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(Palette::text()).child(format!("Preview jobs · {}", preview_jobs.len())))
                                        .children(preview_jobs.into_iter().enumerate().map(|(idx, src)| {
                                            let name = std::path::Path::new(&src)
                                                .file_name()
                                                .map(|n| n.to_string_lossy().to_string())
                                                .unwrap_or_else(|| src.clone());
                                            let state = if on_demand_preview.as_deref() == Some(src.as_str()) { "Selected preview" } else if inflight.contains(&src) { "Working" } else if failed.contains(&src) { "Retry available" } else if cached.contains(&src) { "Ready" } else { "Queued" };
                                            let retry_src = src.clone();
                                            let error_hint = failure_reasons.get(&src).cloned().unwrap_or_else(|| src.clone());
                                            div()
                                                .id(SharedString::from(format!("preview-warm-job-{idx}")))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .py(px(3.0))
                                                .text_xs()
                                                .tooltip(shell_tooltip(error_hint.clone()))
                                                .when(state == "Retry available", |d| {
                                                    d.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.retry_poster_for_source(retry_src.clone(), None, cx);
                                                    }))
                                                })
                                                .child(div().flex_1().min_w_0().truncate().text_color(Palette::text()).child(name))
                                                .child(div().flex_shrink_0().max_w(px(180.0)).truncate().text_color(if state == "Retry available" { Palette::warn() } else { Palette::muted() }).child(if state == "Retry available" { format!("Retry · {error_hint}") } else { state.to_string() }))
                                        }))
                                ))
                            })
                            .when_some(pct_opt, |d, pct| {
                                let clamped = pct.clamp(0.0, 100.0);
                                let ratio = (clamped / 100.0).clamp(0.03, 1.0) as f32;
                                d.child(
                                    progress_bar(ratio, 4.0, Palette::accent())
                                        .w(px(44.0))
                                        .bg(Palette::canvas()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child(format!("{:.0}%", clamped)),
                                )
                            })
                    }))
                    .child({
                        let bg_open = self.settings.bg_tasks_popover_open;
                        let p = &self.settings.bg_task_policy;
                        let managed_active = self
                            .tasks_ui.tasks
                            .iter()
                            .filter(|t| matches!(t.state.as_str(), "running" | "queued"))
                            .count();
                        let active_cnt = managed_active
                            + usize::from(self.preview.poster_bg_loading_active)
                            + usize::from(self.is_rescanning)
                            + usize::from(self.loading_tab_id.is_some())
                            + usize::from(self.import_progress.is_some())
                            + self.organize_ui.active_ops.len()
                            + usize::from(self.preview.preview_frame_loading)
                            + usize::from(self.settings.ocr_downloading)
                            + usize::from(self.organize_ui.vision_downloading)
                            + usize::from(self.organize_ui.face_downloading)
                            + self.transcode.replace_in_flight_sources.len();
                        let paused_cnt = self
                            .tasks_ui.tasks
                            .iter()
                            .filter(|t| t.state == "paused")
                            .count()
                            + usize::from(p.previews_enabled && p.previews_paused)
                            + usize::from(p.probing_enabled && p.probing_paused)
                            + usize::from(p.analysis_enabled && p.analysis_paused)
                            + usize::from(p.ocr_enabled && p.ocr_paused)
                            + usize::from(p.scan_enabled && p.scan_paused);
                        let disabled_cnt = usize::from(!p.previews_enabled)
                            + usize::from(!p.probing_enabled)
                            + usize::from(!p.analysis_enabled)
                            + usize::from(!p.ocr_enabled)
                            + usize::from(!p.scan_enabled);
                        let summary = if active_cnt > 0 {
                            if active_cnt == 1 && self.preview.poster_bg_loading_active && self.preview.poster_warm_total > 0 {
                                format!("Previews {}/{}", self.preview.poster_warm_done, self.preview.poster_warm_total)
                            } else {
                                format!("{active_cnt} running")
                            }
                        } else if paused_cnt > 0 {
                            "Paused".to_string()
                        } else if disabled_cnt > 0 {
                            format!("Idle · {disabled_cnt} off")
                        } else {
                            "Idle".to_string()
                        };
                        div()
                            .id("btn-status-bg-tasks")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .h_full()
                            .cursor_pointer()
                            .border_l_1()
                            .border_color(Palette::border())
                            .bg(if bg_open {
                                Palette::text().opacity(0.11)
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(move |s| {
                                s.bg(if bg_open {
                                    Palette::text().opacity(0.16)
                                } else {
                                    Palette::text().opacity(0.08)
                                })
                            })
                            .tooltip(shell_tooltip(
                                "Manage all background and asynchronous tasks (pause, stop, or disable)",
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lineage_popover_open = false;
                                this.transcode.running_encodes_popover_open = false;
                                this.settings.bg_tasks_popover_open = !this.settings.bg_tasks_popover_open;
                                if this.settings.bg_tasks_popover_open {
                                    this.refresh_tasks_and_cache(cx);
                                }
                                cx.notify();
                            }))
                            .child(if active_cnt > 0 {
                                lucide_icon(IconName::RefreshCw, 11.0, Palette::accent_text())
                                    .into_any_element()
                            } else {
                                status_dot(
                                    6.0,
                                    if paused_cnt > 0 || disabled_cnt > 0 {
                                        Palette::warn()
                                    } else {
                                        Palette::muted().opacity(0.55)
                                    },
                                )
                                .into_any_element()
                            })
                            .child(
                                div()
                                    .text_color(Palette::text())
                                    .child("Background Tasks"),
                            )
                            .child(
                                div()
                                    .text_color(Palette::muted())
                                    .child(format!("· {summary}")),
                            )
                    }),
            )
            .when_some(self.render_status_bar_lineage_center(vw, cx), |el, center| {
                el.child(center)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .flex_1()
                    .gap(px(0.0))
                    .h_full()
                    .when(cfg!(debug_assertions) && show_sandbox, |el| {
                        let sandbox_on = !self.settings.ui_settings.allow_external_files;
                        el.child(
                            div()
                                .id("btn-status-sandbox")
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(12.0))
                                .h_full()
                                .cursor_pointer()
                                .hover(|s| s.bg(Palette::text().opacity(0.08)))
                                .text_color(if sandbox_on {
                                    Palette::accent_text()
                                } else {
                                    Palette::warn()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.ui_settings.allow_external_files =
                                        !this.settings.ui_settings.allow_external_files;
                                    this.persist_settings();
                                    this.set_status(if this.settings.ui_settings.allow_external_files {
                                        "Sandbox Mode disabled (Dev) — external local file & folder access is now allowed."
                                    } else {
                                        "Sandbox Mode enabled (Dev) — restricted to isolated mock catalog."
                                    });
                                    cx.notify();
                                }))
                                .child(status_dot(
                                    6.0,
                                    if sandbox_on {
                                        Palette::accent()
                                    } else {
                                        Palette::warn()
                                    },
                                ))
                                .child(if sandbox_on {
                                    "Sandbox"
                                } else {
                                    "Sandbox: Off"
                                }),
                        )
                        .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    })
                    .when(self.settings.ui_settings.show_cpu_usage && vw >= 640.0, |el| {
                        let cpu_pct = self.settings.cpu_usage_pct;
                        let lbl = match cpu_pct {
                            Some(p) => format!("CPU {:.0}%", p.round()),
                            None => "CPU …".to_string(),
                        };
                        let tone = match cpu_pct {
                            Some(p) if p >= 85.0 => Palette::warn(),
                            Some(p) if p >= 40.0 => Palette::accent(),
                            _ => Palette::muted(),
                        };
                        el.child(
                            div()
                                .id("status-cpu-usage")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(10.0))
                                .h_full()
                                .text_color(Palette::muted())
                                .tooltip(shell_tooltip("System CPU utilization (all logical cores)"))
                                .child(status_dot(6.0, tone))
                                .child(div().text_color(Palette::text()).child(lbl)),
                        )
                        .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    })
                    .when(show_tools, |el| {
                        el.child(
                            div()
                                .id("btn-recheck-tools")
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(12.0))
                                .h_full()
                                .cursor_pointer()
                                .hover(|s| s.bg(Palette::text().opacity(0.08)))
                                .text_color(Palette::text())
                                .tooltip(shell_tooltip(if tools_ok {
                                    "Inspect or locate FFmpeg and ffprobe"
                                } else {
                                    "FFmpeg & ffprobe missing — click to download or locate"
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.tools_modal_open = true;
                                    cx.notify();
                                }))
                                .child(status_dot(
                                    6.0,
                                    if tools_ok {
                                        Palette::ok()
                                    } else {
                                        Palette::danger()
                                    },
                                ))
                                .child(tools_label),
                        )
                        .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    })
                    .child({
                        let unread_total = self.message_history.iter().filter(|m| !m.read).count();
                        let unread_errs = self
                            .message_history
                            .iter()
                            .filter(|m| !m.read && m.is_error)
                            .count();
                        let msg_open = self.message_center_open;
                        let dot_color = if unread_errs > 0 {
                            Palette::danger()
                        } else if unread_total > 0 {
                            Palette::accent()
                        } else {
                            Palette::muted().opacity(0.55)
                        };
                        div()
                            .id("btn-status-messages")
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(10.0))
                            .h_full()
                            .cursor_pointer()
                            .bg(if msg_open {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(move |s| {
                                s.bg(if msg_open {
                                    Palette::accent().opacity(0.22)
                                } else {
                                    Palette::text().opacity(0.08)
                                })
                            })
                            .text_color(if msg_open {
                                Palette::accent_text()
                            } else {
                                Palette::text()
                            })
                            .tooltip(shell_tooltip("Open Message Center"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lineage_popover_open = false;
                                this.transcode.running_encodes_popover_open = false;
                                this.settings.bg_tasks_popover_open = false;
                                this.message_center_open = !this.message_center_open;
                                if this.message_center_open {
                                    for m in &mut this.message_history {
                                        m.read = true;
                                    }
                                }
                                cx.notify();
                            }))
                            .child(status_dot(6.0, dot_color))
                            .child("Messages")
                            .when(unread_total > 0, |el| {
                                el.child(
                                    pill_badge(
                                        unread_total.to_string(),
                                        if unread_errs > 0 {
                                            Palette::danger_soft()
                                        } else {
                                            Palette::accent_soft()
                                        },
                                        if unread_errs > 0 {
                                            Palette::danger()
                                        } else {
                                            Palette::accent_text()
                                        },
                                    )
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::BOLD),
                                )
                            })
                    })
                    .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    .child(
                        div()
                            .id("btn-open-palette")
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(10.0))
                            .h_full()
                            .cursor_pointer()
                            .bg(if self.palette.palette_open {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover({
                                let is_open = self.palette.palette_open;
                                move |s| {
                                    s.bg(if is_open {
                                        Palette::accent().opacity(0.22)
                                    } else {
                                        Palette::text().opacity(0.08)
                                    })
                                }
                            })
                            .text_color(if self.palette.palette_open {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .tooltip(shell_tooltip("Open Command Palette (Cmd+P)"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_palette(window, cx);
                            }))
                            .child(lucide_icon(
                                IconName::Command,
                                12.0,
                                if self.palette.palette_open {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .child("Command"),
                    )
                    .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    .child(
                        div()
                            .id("btn-open-settings-tab")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(36.0))
                            .h_full()
                            .cursor_pointer()
                            .bg(if self.settings.settings_open {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover({
                                let is_open = self.settings.settings_open;
                                move |s| {
                                    s.bg(if is_open {
                                        Palette::accent().opacity(0.22)
                                    } else {
                                        Palette::text().opacity(0.08)
                                    })
                                }
                            })
                            .tooltip(shell_tooltip("Open Settings Tab (Theme, Updates, FFmpeg, Privacy)"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.settings_tab_mounted = true;
                                this.settings.settings_open = true;
                                this.library_view_active = false;
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                IconName::Settings,
                                14.0,
                                if self.settings.settings_open {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            )),
                    ),
            )
    }

    pub(in crate::ui) fn render_bg_tasks_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let policy = self.settings.bg_task_policy.clone();
        let managed: Vec<media_shack_core::tasks::TaskRecord> = self
            .tasks_ui.tasks
            .iter()
            .filter(|t| matches!(t.state.as_str(), "queued" | "running" | "paused"))
            .cloned()
            .collect();
        let mut other_active: Vec<String> = Vec::new();
        if let Some(progress) = &self.import_progress {
            other_active.push(match progress.phase {
                ImportPhase::ScanningFiles => format!("Scanning · {} file(s) found", progress.files_found),
                ImportPhase::ProbingMetadata => format!("Probing {}/{} · {}", progress.probed_done, progress.probed_total, progress.current_item),
                ImportPhase::SavingCatalog => "Saving imported files".to_string(),
            });
        }
        other_active.extend(self.organize_ui.active_ops.values().map(|op| {
            if op.phase.is_empty() { op.label.clone() } else { format!("{} · {}", op.label, op.phase) }
        }));
        if self.is_rescanning {
            other_active.push("Rescanning folder".to_string());
        }
        if self.preview.preview_frame_loading {
            other_active.push("Loading selected preview".to_string());
        }
        if self.settings.ocr_downloading {
            other_active.push("Downloading OCR model".to_string());
        }
        if self.organize_ui.vision_downloading {
            other_active.push("Downloading vision model".to_string());
        }
        if self.organize_ui.face_downloading {
            other_active.push("Downloading face models".to_string());
        }
        if self.loading_tab_id.is_some() {
            other_active.push("Loading tab".to_string());
        }
        for source in &self.transcode.replace_in_flight_sources {
            let name = std::path::Path::new(source)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| source.clone());
            other_active.push(format!("Replacing original · {name}"));
        }
        let active_cnt = managed
            .iter()
            .filter(|t| matches!(t.state.as_str(), "running" | "queued"))
            .count()
            + usize::from(self.preview.poster_bg_loading_active)
            + other_active.len();
        let has_cancellable_work = !managed.is_empty()
            || self.preview.poster_bg_loading_active
            || self.import_cancel.is_some()
            || !self.organize_ui.active_op_controls.is_empty()
            || self.is_rescanning
            || self.has_staged_import_review();
        let disabled_cnt = usize::from(!policy.previews_enabled)
            + usize::from(!policy.probing_enabled)
            + usize::from(!policy.analysis_enabled)
            + usize::from(!policy.ocr_enabled)
            + usize::from(!policy.scan_enabled);
        let all_paused = (!policy.previews_enabled || policy.previews_paused)
            && (!policy.probing_enabled || policy.probing_paused)
            && (!policy.analysis_enabled || policy.analysis_paused)
            && (!policy.ocr_enabled || policy.ocr_paused)
            && (!policy.scan_enabled || policy.scan_paused)
            && disabled_cnt < 5;
        let summary = if active_cnt > 0 {
            format!("{active_cnt} active")
        } else if all_paused {
            "Paused".to_string()
        } else if disabled_cnt > 0 {
            format!("Idle · {disabled_cnt} off")
        } else {
            "Idle".to_string()
        };

        let policy_rows: [(&'static str, &'static str, &'static str, bool, bool); 5] = [
            ("previews", "Preview Thumbnails", "Background poster & preview caching", policy.previews_enabled, policy.previews_paused),
            ("probing", "Media Probing", "Background ffprobe metadata inspection", policy.probing_enabled, policy.probing_paused),
            ("analysis", "Visual Analysis", "Filmstrips, hashes & duplicate scan", policy.analysis_enabled, policy.analysis_paused),
            ("ocr", "OCR Indexing", "Frame & subtitle text extraction", policy.ocr_enabled, policy.ocr_paused),
            ("scan", "Folder Rescan", "Background folder & catalog scanning", policy.scan_enabled, policy.scan_paused),
        ];

        popover_backdrop(
            "status-bg-tasks-backdrop",
            cx.listener(|this, _, _, cx| {
                this.settings.bg_tasks_popover_open = false;
                cx.notify();
            }),
                div()
                    .id("status-bg-tasks-popover")
                    .w(px(470.0))
                    .max_w(relative(0.92))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border_strong())
                    .shadow_2xl()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Header
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .px(px(14.0))
                            .py(px(10.0))
                            .bg(Palette::surface_elevated())
                            .border_b_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Background Tasks"),
                                    )
                                    .child(div().text_color(Palette::muted()).child(summary)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("bg-pop-pause-all")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = this.settings.bg_task_policy.clone();
                                                let pause = !all_paused;
                                                next.previews_paused = pause;
                                                next.probing_paused = pause;
                                                next.analysis_paused = pause;
                                                next.ocr_paused = pause;
                                                next.scan_paused = pause;
                                                this.apply_bg_task_policy(next, cx);
                                            }))
                                            .child(if all_paused { "Resume All" } else { "Pause All" }),
                                    )
                                    .when(has_cancellable_work, |el| {
                                        el.child(
                                            div()
                                                .id("bg-pop-stop-all")
                                                .px(px(8.0))
                                                .py(px(3.0))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(Palette::danger_soft())
                                                .border_1()
                                                .border_color(Palette::danger())
                                                .text_xs()
                                                .text_color(Palette::danger())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cancel_background_poster_warming();
                                                    if let Some(cancel) = &this.import_cancel {
                                                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                                                    }
                                                    this.backend.cancel_import_scan();
                                                    this.cancel_delta_rescan(cx);
                                                    for (cancel, pause) in this.organize_ui.active_op_controls.values() {
                                                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                                                        pause.store(false, std::sync::atomic::Ordering::Relaxed);
                                                    }
                                                    if let Err(err) = this.backend.tasks_cancel_all() {
                                                        this.set_error(err);
                                                    }
                                                    if this.has_staged_import_review() {
                                                        this.cancel_staged_import_review(cx);
                                                    }
                                                    this.refresh_tasks_and_cache(cx);
                                                    cx.notify();
                                                }))
                                                .child("Stop cancellable tasks"),
                                        )
                                    }),
                            ),
                    )
                    // Body
                    .child(
                        div()
                            .id("bg-tasks-pop-body")
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .px(px(14.0))
                            .py(px(12.0))
                            .max_h(px(440.0))
                            .overflow_y_scroll()
                            // Active & Queued section
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("ACTIVE & QUEUED"),
                                    )
                                    .child(if active_cnt == 0 && managed.is_empty() {
                                        div()
                                            .px(px(10.0))
                                            .py(px(8.0))
                                            .rounded(px(8.0))
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("All background tasks are idle.")
                                            .into_any_element()
                                    } else {
                                        div()
                                            .flex()
                                            .flex_col()
                                            .rounded(px(8.0))
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .overflow_hidden()
                                            .when(!self.preview.poster_warm_sources.is_empty(), |el| {
                                                let done = if self.preview.poster_bg_loading_active {
                                                    self.preview.poster_warm_done
                                                } else {
                                                    self.preview.poster_warm_sources.iter().filter(|source| {
                                                        self.preview.poster_cache_paths.contains_key(*source)
                                                            || self.preview.poster_error_by_source.contains_key(*source)
                                                    }).count()
                                                };
                                                let total = if self.preview.poster_bg_loading_active {
                                                    self.preview.poster_warm_total.max(self.preview.poster_warm_sources.len()).max(1)
                                                } else {
                                                    self.preview.poster_warm_sources.len().max(1)
                                                };
                                                let pct = (done as f32 / total as f32).clamp(0.03, 1.0);
                                                el.child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(5.0))
                                                        .px(px(10.0))
                                                        .py(px(8.0))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(8.0))
                                                                .text_xs()
                                                                .child(
                                                                    div()
                                                                        .text_color(Palette::text())
                                                                        .child(format!("Preview Thumbnails · {done}/{total}")),
                                                                )
                                                                .child(if self.preview.poster_bg_loading_active {
                                                                    div()
                                                                        .id("bg-stop-previews-live")
                                                                        .px(px(6.0))
                                                                        .py(px(2.0))
                                                                        .rounded(px(5.0))
                                                                        .cursor_pointer()
                                                                        .bg(Palette::danger_soft())
                                                                        .border_1()
                                                                        .border_color(Palette::danger())
                                                                        .text_size(px(10.5))
                                                                        .text_color(Palette::danger())
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.cancel_background_poster_warming();
                                                                            cx.notify();
                                                                        }))
                                                                        .child("Stop")
                                                                        .into_any_element()
                                                                } else {
                                                                    div()
                                                                        .px(px(6.0))
                                                                        .py(px(2.0))
                                                                        .rounded(px(5.0))
                                                                        .bg(Palette::surface())
                                                                        .text_size(px(10.5))
                                                                        .text_color(Palette::muted())
                                                                        .child("Complete")
                                                                        .into_any_element()
                                                                }),
                                                        )
                                                        .when(self.preview.poster_bg_loading_active, |el| {
                                                            el.child(
                                                                progress_bar(pct, 4.0, Palette::accent())
                                                                    .bg(Palette::canvas()),
                                                            )
                                                        })
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(3.0))
                                                                .mt(px(3.0))
                                                                .children(self.preview.poster_warm_sources.iter().cloned().enumerate().map(|(job_idx, source)| {
                                                                    let name = std::path::Path::new(&source)
                                                                        .file_name()
                                                                        .map(|s| s.to_string_lossy().to_string())
                                                                        .unwrap_or_else(|| source.clone());
                                                                    let failed = self.preview.poster_error_by_source.get(&source).cloned();
                                                                    let state = if failed.is_some() {
                                                                        "Failed"
                                                                    } else if self.preview.poster_cache_paths.contains_key(&source) {
                                                                        "Ready"
                                                                    } else if self.preview.poster_inflight_keys.contains(&source) {
                                                                        "Working"
                                                                    } else {
                                                                        "Queued"
                                                                    };
                                                                    let retry_source = source.clone();
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(8.0))
                                                                        .text_size(px(10.5))
                                                                        .child(div().flex_1().truncate().text_color(Palette::text()).child(name))
                                                                        .child(div().text_color(if failed.is_some() { Palette::danger() } else { Palette::muted() }).child(state))
                                                                        .when_some(failed, |el, error| {
                                                                            el.child(div().flex_1().truncate().text_color(Palette::danger()).child(error.clone()))
                                                                                .child(
                                                                                    div()
                                                                                        .id(SharedString::from(format!("bg-preview-retry-{job_idx}")))
                                                                                        .px(px(5.0))
                                                                                        .py(px(2.0))
                                                                                        .rounded(px(4.0))
                                                                                        .cursor_pointer()
                                                                                        .text_color(Palette::accent())
                                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                                            this.retry_poster_for_source(retry_source.clone(), None, cx);
                                                                                        }))
                                                                                        .child("Retry"),
                                                                                )
                                                                        })
                                                                }))
                                                        ),
                                                )
                                            })
                                            .children(other_active.iter().enumerate().map(|(idx, label)| {
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .px(px(10.0))
                                                    .py(px(7.0))
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .when(idx > 0, |d| d.border_t_1().border_color(Palette::border()))
                                                    .child(label.clone())
                                            }))
                                            .children(managed.into_iter().enumerate().map(|(idx, t)| {
                                                let tid_p = t.id.clone();
                                                let tid_c = t.id.clone();
                                                let is_paused = t.state == "paused";
                                                let ratio = ((t.progress_pct / 100.0).clamp(0.03, 1.0)) as f32;
                                                let show_sep = idx > 0 || self.preview.poster_bg_loading_active;
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(8.0))
                                                    .when(show_sep, |d| d.border_t_1().border_color(Palette::border()))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(8.0))
                                                            .text_xs()
                                                            .child(
                                                                div()
                                                                    .text_color(Palette::text())
                                                                    .truncate()
                                                                    .child(format!("{} ({})", t.task_type, t.category)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.0))
                                                                    .flex_shrink_0()
                                                                    .child(div().text_color(Palette::muted()).child(format!("{:.0}%", t.progress_pct)))
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(format!("bg-t-pr-{idx}")))
                                                                            .px(px(6.0))
                                                                            .py(px(2.0))
                                                                            .rounded(px(5.0))
                                                                            .cursor_pointer()
                                                                            .bg(Palette::surface())
                                                                            .border_1()
                                                                            .border_color(Palette::border())
                                                                            .text_size(px(10.5))
                                                                            .text_color(Palette::text())
                                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                                let res = if is_paused {
                                                                                    this.backend.tasks_resume(&tid_p)
                                                                                } else {
                                                                                    this.backend.tasks_pause(&tid_p)
                                                                                };
                                                                                if let Err(err) = res {
                                                                                    this.set_error(err);
                                                                                }
                                                                                this.refresh_tasks_and_cache(cx);
                                                                                cx.notify();
                                                                            }))
                                                                            .child(if is_paused { "Resume" } else { "Pause" }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(format!("bg-t-st-{idx}")))
                                                                            .px(px(6.0))
                                                                            .py(px(2.0))
                                                                            .rounded(px(5.0))
                                                                            .cursor_pointer()
                                                                            .bg(Palette::danger_soft())
                                                                            .border_1()
                                                                            .border_color(Palette::danger())
                                                                            .text_size(px(10.5))
                                                                            .text_color(Palette::danger())
                                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                                if let Err(err) = this.backend.tasks_cancel(&tid_c) {
                                                                                    this.set_error(err);
                                                                                }
                                                                                this.refresh_tasks_and_cache(cx);
                                                                                cx.notify();
                                                                            }))
                                                                            .child("Stop"),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        progress_bar(ratio, 4.0, Palette::accent())
                                                            .bg(Palette::canvas()),
                                                    )
                                            }))
                                            .into_any_element()
                                    }),
                            )
                            // Task Controls (single unified box with 1px internal dividers)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("TASK CONTROLS"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .rounded(px(8.0))
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .overflow_hidden()
                                            .children(policy_rows.into_iter().enumerate().map(|(idx, (key, title, desc, enabled, paused))| {
                                                let running_now = (key == "previews" && self.preview.poster_bg_loading_active)
                                                    || (key == "scan" && self.is_rescanning)
                                                    || self.tasks_ui.tasks.iter().any(|t| {
                                                        t.state == "running"
                                                            && media_shack_core::tasks::policy_group_for_task(&t.task_type, &t.category) == key
                                                    });
                                                let last_run_ts = [
                                                    self.settings.bg_last_run_at.get(key).copied(),
                                                    self.tasks_ui
                                                        .tasks
                                                        .iter()
                                                        .filter(|t| {
                                                            media_shack_core::tasks::policy_group_for_task(&t.task_type, &t.category) == key
                                                        })
                                                        .map(|t| t.completed_at.unwrap_or(t.updated_at))
                                                        .max(),
                                                ]
                                                .into_iter()
                                                .flatten()
                                                .max();
                                                let last_run_lbl = format_bg_last_run(last_run_ts, running_now);
                                                let (state_lbl, state_bg, state_fg) = if !enabled {
                                                    ("Disabled", Palette::danger_soft(), Palette::danger())
                                                } else if paused {
                                                    ("Paused", Palette::warn_soft(), Palette::warn())
                                                } else if running_now {
                                                    ("Running", Palette::accent_soft(), Palette::accent_text())
                                                } else {
                                                    ("Idle", Palette::surface(), Palette::muted())
                                                };
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(10.0))
                                                    .px(px(10.0))
                                                    .py(px(8.0))
                                                    .when(idx > 0, |d| d.border_t_1().border_color(Palette::border()))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(2.0))
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(6.0))
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(Palette::text())
                                                                            .child(title),
                                                                    )
                                                                    .child(
                                                                        pill_badge(state_lbl, state_bg, state_fg)
                                                                            .py(px(1.0))
                                                                            .text_size(px(10.0))
                                                                            .font_weight(FontWeight::SEMIBOLD),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.0))
                                                                    .text_color(Palette::muted())
                                                                    .truncate()
                                                                    .child(desc),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(10.0))
                                                                    .text_color(Palette::muted())
                                                                    .truncate()
                                                                    .child(last_run_lbl),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.0))
                                                            .flex_shrink_0()
                                                            .when(enabled, |d| {
                                                                d.child(
                                                                    div()
                                                                        .id(SharedString::from(format!("bg-pol-pause-{key}")))
                                                                        .px(px(7.0))
                                                                        .py(px(2.5))
                                                                        .rounded(px(5.0))
                                                                        .cursor_pointer()
                                                                        .bg(Palette::surface())
                                                                        .border_1()
                                                                        .border_color(Palette::border())
                                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                                        .text_size(px(10.5))
                                                                        .text_color(Palette::text())
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let mut next = this.settings.bg_task_policy.clone();
                                                                            match key {
                                                                                "previews" => next.previews_paused = !next.previews_paused,
                                                                                "probing" => next.probing_paused = !next.probing_paused,
                                                                                "analysis" => next.analysis_paused = !next.analysis_paused,
                                                                                "ocr" => next.ocr_paused = !next.ocr_paused,
                                                                                "scan" => next.scan_paused = !next.scan_paused,
                                                                                _ => {}
                                                                            }
                                                                            this.apply_bg_task_policy(next, cx);
                                                                        }))
                                                                        .child(if paused { "Resume" } else { "Pause" }),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .id(SharedString::from(format!("bg-pol-en-{key}")))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        let mut next = this.settings.bg_task_policy.clone();
                                                                        match key {
                                                                            "previews" => {
                                                                                next.previews_enabled = !next.previews_enabled;
                                                                                next.previews_paused = false;
                                                                            }
                                                                            "probing" => {
                                                                                next.probing_enabled = !next.probing_enabled;
                                                                                next.probing_paused = false;
                                                                            }
                                                                            "analysis" => {
                                                                                next.analysis_enabled = !next.analysis_enabled;
                                                                                next.analysis_paused = false;
                                                                            }
                                                                            "ocr" => {
                                                                                next.ocr_enabled = !next.ocr_enabled;
                                                                                next.ocr_paused = false;
                                                                            }
                                                                            "scan" => {
                                                                                next.scan_enabled = !next.scan_enabled;
                                                                                next.scan_paused = false;
                                                                            }
                                                                            _ => {}
                                                                        }
                                                                        this.apply_bg_task_policy(next, cx);
                                                                    }))
                                                                    .child(render_toggle_pill(enabled)),
                                                            ),
                                                    )
                                            })),
                                    ),
                            ),
                    ),
        )
        .items_start()
        .pl(px(14.0))
        .pb(px(34.0))
    }

    pub(in crate::ui) fn render_message_center_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use super::super::state::MessageCenterFilter;
        let filter = self.message_center_filter;
        let total_count = self.message_history.len();
        let items: Vec<_> = self
            .message_history
            .iter()
            .filter(|m| filter == MessageCenterFilter::All || m.is_error)
            .cloned()
            .collect();

        popover_backdrop(
            "status-message-center-backdrop",
            cx.listener(|this, _, _, cx| {
                this.message_center_open = false;
                cx.notify();
            }),
                div()
                    .id("status-message-center-popover")
                    .w(px(460.0))
                    .max_w(relative(0.92))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border_strong())
                    .shadow_2xl()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(12.0))
                            .py(px(9.0))
                            .border_b_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(Palette::text())
                                            .child("Message Center"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child(total_count.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("msg-filter-all")
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .bg(if filter == MessageCenterFilter::All {
                                                Palette::accent_soft()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if filter == MessageCenterFilter::All {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.message_center_filter = MessageCenterFilter::All;
                                                cx.notify();
                                            }))
                                            .child("All"),
                                    )
                                    .child(
                                        div()
                                            .id("msg-filter-errors")
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .bg(if filter == MessageCenterFilter::Errors {
                                                Palette::danger_soft()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if filter == MessageCenterFilter::Errors {
                                                Palette::danger()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.message_center_filter = MessageCenterFilter::Errors;
                                                cx.notify();
                                            }))
                                            .child("Errors"),
                                    )
                                    .when(total_count > 0, |el| {
                                        el.child(
                                            div()
                                                .id("msg-center-clear")
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.message_history.clear();
                                                    cx.notify();
                                                }))
                                                .child("Clear"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("msg-center-close")
                                            .p(px(3.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.message_center_open = false;
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(IconName::X, 12.0, Palette::muted())),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("msg-center-scroll")
                            .max_h(px(340.0))
                            .overflow_y_scroll()
                            .p(px(8.0))
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .when(items.is_empty(), |el| {
                                el.child(
                                    div()
                                        .py(px(20.0))
                                        .px(px(12.0))
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(if filter == MessageCenterFilter::Errors {
                                            "No errors recorded."
                                        } else {
                                            "No messages yet. Errors and status updates appear here."
                                        }),
                                )
                            })
                            .children(items.into_iter().map(|entry| {
                                let msg_copy = entry.message.clone();
                                let id_remove = entry.id;
                                div()
                                    .id(SharedString::from(format!("msg-entry-{}", entry.id)))
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(if entry.is_error {
                                        Palette::danger().opacity(0.35)
                                    } else {
                                        Palette::border()
                                    })
                                    .bg(if entry.is_error {
                                        Palette::danger_soft()
                                    } else {
                                        Palette::surface_elevated()
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(status_dot(
                                                        6.0,
                                                        if entry.is_error {
                                                            Palette::danger()
                                                        } else {
                                                            Palette::accent()
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(Palette::muted())
                                                            .child(entry.timestamp_label),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!("msg-copy-{}", entry.id)))
                                                            .px(px(6.0))
                                                            .py(px(1.5))
                                                            .rounded(px(4.0))
                                                            .cursor_pointer()
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .hover(|s| s.bg(Palette::hover_bg()))
                                                            .text_size(px(10.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .on_click(cx.listener(move |_this, _, _, cx| {
                                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                                    msg_copy.clone(),
                                                                ));
                                                            }))
                                                            .child("Copy"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!("msg-del-{}", entry.id)))
                                                            .p(px(2.0))
                                                            .rounded(px(4.0))
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(Palette::hover_bg()))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.message_history.retain(|m| m.id != id_remove);
                                                                cx.notify();
                                                            }))
                                                            .child(lucide_icon(IconName::X, 11.0, Palette::muted())),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .child(entry.message),
                                    )
                            })),
                    ),
        )
        .items_end()
        .pr(px(14.0))
        .pb(px(34.0))
    }
}
