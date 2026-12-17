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

fn format_bg_last_run(ts_secs: Option<i64>, running_now: bool) -> String {
    if running_now {
        return String::new();
    }
    let Some(ts) = ts_secs.filter(|&v| v > 0) else {
        return String::new();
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

// One projection feeds both the footer and its open task manager. Routine
// table reads, poster prefetches and selected previews live with their rows.
pub(in crate::ui) struct BackgroundActivity {
    pub(in crate::ui) local: Vec<(String, String)>,
    pub(in crate::ui) running: usize,
    pub(in crate::ui) queued: usize,
    pub(in crate::ui) paused: usize,
    pub(in crate::ui) summary: String,
}

impl MediaShackApp {
    pub(in crate::ui) fn background_activity(&self) -> BackgroundActivity {
        use crate::backend_ext::OrganizeOpKind;
        let tasks = &self.tasks_ui;
        let mut local = Vec::<(String, String)>::new();
        if let Some(progress) = &self.import_progress {
            let text = match progress.phase {
                ImportPhase::ScanningFiles => format!("Scanning · {} files found", format_thousands(progress.files_found)),
                ImportPhase::QuickHashing => format!(
                    "Quick hashing {}/{} files · {}",
                    format_thousands(progress.hashed_done),
                    format_thousands(progress.hashed_total),
                    progress.current_item
                ),
                ImportPhase::ProbingMetadata => format!("Probing {}/{} · {}", progress.probed_done, progress.probed_total, progress.current_item),
                ImportPhase::SavingCatalog => "Saving imported files".to_string(),
            };
            local.push(("import".into(), text));
        }
        // CatalogDuplicates has its own registered duplicate_scan worker.
        for (kind, key) in [
            (OrganizeOpKind::TabDuplicates, "tab-duplicates"),
            (OrganizeOpKind::Watermarks, "watermarks"),
            (OrganizeOpKind::TagSuggestions, "suggestions"),
            (OrganizeOpKind::Faces, "faces"),
        ] {
            if let Some(op) = self.organize_ui.active_ops.get(&kind) {
                let mut name = op.label.clone();
                if !op.phase.is_empty() { name.push_str(&format!(" · {}", op.phase)); }
                if op.total > 0 { name.push_str(&format!(" {}/{}", op.done, op.total)); }
                local.push((key.to_owned(), name));
            }
        }
        if self.is_rescanning {
            local.push((
                "rescan".into(),
                self.rescan_progress_text
                    .clone()
                    .unwrap_or_else(|| "Rescanning folder".into()),
            ));
        }
        if self.reloading_ffprobe_tab { local.push(("reload".into(), "Updating video metadata".into())); }
        if self.is_generating_stress { local.push(("stress".into(), "Generating test videos".into())); }
        for (active, key, label) in [
            (self.settings.ocr_downloading, "ocr", "OCR models"),
            (self.organize_ui.vision_downloading, "vision", "vision model"),
            (self.organize_ui.face_downloading, "face", "face models"),
        ] {
            if active {
                let pct = crate::intelligence::get_model_download_progress(key).and_then(|p| p.percent);
                let suffix = pct.map(|p| format!(" · {p:.0}%")).unwrap_or_default();
                local.push((format!("download-{key}"), format!("Downloading {label}{suffix}")));
            }
        }
        if let Some(resource) = self.settings.resource_downloading.as_deref() {
            let label = match resource {
                "ffmpeg" => "FFmpeg",
                "exiftool" => "ExifTool",
                "par2" => "PAR2",
                "all_missing" => "missing tools",
                _ => "tools",
            };
            local.push(("download-resource".into(), format!("Downloading {label}")));
        }
        if tasks.updating {
            let pct = tasks.update_progress.as_ref().and_then(|p| p.percent);
            let suffix = pct.map(|p| format!(" · {p:.0}%")).unwrap_or_default();
            local.push(("download-update".into(), format!("Downloading app update{suffix}")));
        }
        let mut replacing: Vec<_> = self.transcode.replace_in_flight_sources.iter().collect();
        replacing.sort_unstable();
        for source in replacing {
            let name = std::path::Path::new(source).file_name().unwrap_or_default().to_string_lossy();
            local.push((format!("replace-{source}"), format!("Replacing original · {name}")));
        }
        let count = |state: &str| tasks.tasks.iter().filter(|task| task.state == state).count();
        let running = count("running") + local.len();
        let queued = count("queued");
        let paused = count("paused");
        let summary = match (running, queued) {
            (0, 0) if tasks.refresh_failed => "Status unavailable".into(),
            (0, 0) if !tasks.loaded => "Checking…".into(),
            (0, 0) if paused > 0 => format!("{paused} paused"),
            (0, 0) => "Idle".into(),
            (0, _) => format!("{queued} queued"),
            (_, 0) => format!("{running} running"),
            _ => format!("{running} running · {queued} queued"),
        };
        BackgroundActivity { local, running, queued, paused, summary }
    }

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

        let running_encodes = self.ordered_running_encodes();
        let waiting_queues = self.ordered_waiting_queues();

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
                        let waiting_cnt = waiting_queues.len();
                        let file_name = oldest.file_name;
                        let pct_opt = oldest.pct;
                        let extra = total_running.saturating_sub(1);
                        let verb = match oldest.status {
                            JobStatus::Verifying => "Verifying",
                            JobStatus::Publishing => "Publishing",
                            _ => "Encoding",
                        };
                        let wait_suffix = if waiting_cnt > 0 {
                            let plural = if waiting_cnt == 1 { "" } else { "s" };
                            format!(" · {waiting_cnt} tab{plural} next up")
                        } else {
                            String::new()
                        };
                        let tip = if extra > 0 {
                            format!("{verb} {file_name} (+{extra} more){wait_suffix} — click to view encode order")
                        } else if waiting_cnt > 0 {
                            format!("{verb} {file_name}{wait_suffix} — click to view encode order")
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
                            .when(waiting_cnt > 0, |d| {
                                d.child(
                                    pill_badge(
                                        format!("+{waiting_cnt} next"),
                                        Palette::warn_soft(),
                                        Palette::warn(),
                                    )
                                    .px(px(5.0))
                                    .py(px(0.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD),
                                )
                            })
                            .into_any_element()
                    } else if let Some(first_wait) = waiting_queues.first().cloned() {
                        let extra_wait = waiting_queues.len().saturating_sub(1);
                        let tip = if extra_wait > 0 {
                            format!(
                                "Next up: {} (+{extra_wait} more) — click to view encode order",
                                first_wait.queue_name
                            )
                        } else {
                            format!(
                                "Next up: {} — click to view encode order",
                                first_wait.queue_name
                            )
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
                                Palette::warn_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .border_1()
                            .border_color(if self.transcode.running_encodes_popover_open {
                                Palette::warn().opacity(0.45)
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| {
                                s.bg(Palette::warn_soft())
                                    .border_color(Palette::warn().opacity(0.45))
                            })
                            .text_size(px(11.5))
                            .tooltip(shell_tooltip(tip))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lineage_popover_open = false;
                                this.transcode.running_encodes_popover_open = !this.transcode.running_encodes_popover_open;
                                cx.notify();
                            }))
                            .child(status_dot(6.0, Palette::warn()))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::warn())
                                    .flex_shrink_0()
                                    .child("Next up"),
                            )
                            .child(
                                div()
                                    .max_w(px(160.0))
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::text())
                                    .child(first_wait.queue_name),
                            )
                            .when(extra_wait > 0, |d| {
                                d.child(
                                    pill_badge(
                                        format!("+{extra_wait}"),
                                        Palette::warn_soft(),
                                        Palette::warn(),
                                    )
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

                    .child({
                        let bg_open = self.settings.bg_tasks_popover_open;
                        let activity = self.background_activity();
                        let active_cnt = activity.running + activity.queued;
                        let summary = activity.summary;
                        div()
                            .debug_selector(|| "btn-status-bg-tasks".into())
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
                                "View background work and manage available controls",
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lineage_popover_open = false;
                                this.transcode.running_encodes_popover_open = false;
                                this.settings.bg_tasks_popover_open = !this.settings.bg_tasks_popover_open;
                                if this.settings.bg_tasks_popover_open {
                                    this.refresh_background_tasks(cx);
                                }
                                cx.notify();
                            }))
                            .child(if active_cnt > 0 {
                                lucide_icon(IconName::RefreshCw, 11.0, Palette::accent_text())
                                    .into_any_element()
                            } else {
                                status_dot(
                                    6.0,
                                    if activity.paused > 0 || self.tasks_ui.refresh_failed {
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
                            .debug_selector(|| "btn-status-messages".into())
                            .role(Role::Button)
                            .aria_label("Open Message Center")
                            .aria_expanded(msg_open)
                            .tab_index(0)
                            .focus_visible(|s| s.shadow(Palette::focus_ring()))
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
                                if this.message_center_open {
                                    this.message_center_open = false;
                                    cx.notify();
                                } else {
                                    this.open_message_center(cx);
                                }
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
                                this.open_settings_and_refresh_review(cx);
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
        let managed: Vec<_> = self.tasks_ui.tasks.iter().filter(|t| t.is_active()).collect();
        let activity = self.background_activity();
        let other_active = activity.local;
        let active_cnt = activity.running + activity.queued;
        let controllable = managed.iter().filter(|t| t.is_controllable()).count();
        let has_cancellable_work = controllable > 0
            || self.import_cancel.is_some()
            || !self.organize_ui.active_op_controls.is_empty()
            || self.is_rescanning;
        let all_paused = controllable > 0 && managed.iter().all(|t| !t.is_controllable() || t.state == "paused");
        let summary = activity.summary;

        let policy_rows: [(&'static str, &'static str, &'static str, bool, bool); 5] = [
            ("previews", "Preview Thumbnails", "Background poster & preview caching", policy.previews_enabled, policy.previews_paused),
            ("probing", "Media Probing", "Background ffprobe metadata inspection", policy.probing_enabled, policy.probing_paused),
            ("analysis", "Media Analysis", "Hashes, duplicates, faces & semantic search", policy.analysis_enabled, policy.analysis_paused),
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
                                    .when(controllable > 1, |el| el.child(
                                        modal_btn(
                                            "bg-pop-pause-all",
                                            if all_paused { "Resume tasks" } else { "Pause tasks" },
                                            false,
                                            cx.listener(move |this, _, _, cx| {
                                                let result = if all_paused {
                                                    this.backend.tasks_resume_all()
                                                } else {
                                                    this.backend.tasks_pause_all()
                                                };
                                                if let Err(error) = result { this.set_error(error); }
                                                this.refresh_background_tasks(cx);
                                            }),
                                        ),
                                    ))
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
                                                    this.refresh_background_tasks(cx);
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
                                    .when(self.tasks_ui.refresh_failed, |el| el.child(
                                        div().text_xs().text_color(Palette::warn()).child("Could not refresh progress. Retrying…"),
                                    ))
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
                                            .child(if self.tasks_ui.refresh_failed { "" } else if self.tasks_ui.loaded { "No active tasks." } else { "Checking tasks…" })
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
                                            .children(other_active.into_iter().enumerate().map(|(idx, (key, label))| {
                                                div()
                                                    .id(SharedString::from(format!("bg-local-{key}")))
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
                                                let ratio = ((t.progress_pct / 100.0).clamp(0.0, 1.0)) as f32;
                                                let show_sep = idx > 0 || activity.running > 0;
                                                div()
                                                    .id(SharedString::from(format!("bg-task-{}", t.id)))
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
                                                                    .child(t.display_name()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.0))
                                                                    .flex_shrink_0()
                                                                    .child(div().text_color(Palette::muted()).child(match t.state.as_str() { "paused" => "Paused".to_string(), "queued" => "Queued".to_string(), _ if t.has_measured_progress() => format!("{:.0}%", t.progress_pct), _ => "Running".to_string() }))
                                                                    .when(!t.is_controllable(), |row| row.child(
                                                                        div().text_color(Palette::muted()).child("Cannot stop after launch")
                                                                    ))
                                                                    .when(t.is_controllable(), |row| row.child(
                                                                        div()
                                                                            .id(SharedString::from(format!("bg-t-pr-{}", t.id)))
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
                                                                                this.refresh_background_tasks(cx);
                                                                                cx.notify();
                                                                            }))
                                                                            .child(if is_paused { "Resume" } else { "Pause" }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(format!("bg-t-st-{}", t.id)))
                                                                            .when(t.is_preview_conversion(), |el| el.tooltip(shell_tooltip("Stop after the current preview. Retry in Settings to continue.")))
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
                                                                                this.refresh_background_tasks(cx);
                                                                                cx.notify();
                                                                            }))
                                                                            .child("Stop"),
                                                                    )),
                                                            ),
                                                    )
                                                    .when_some(t.throughput_label.as_ref().filter(|_| t.state == "running"), |el, detail| {
                                                        el.child(div().text_xs().text_color(Palette::muted()).child(detail.clone()))
                                                    })
                                                    .when(t.has_measured_progress(), |el| el.child(
                                                        progress_bar(ratio, 4.0, Palette::accent()).bg(Palette::canvas()),
                                                    ))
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
                                            .child("BACKGROUND PREFERENCES"),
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
                                                let running_now = (key == "scan" && self.is_rescanning)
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
                                                            !t.is_active() && media_shack_core::tasks::policy_group_for_task(&t.task_type, &t.category) == key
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
                                                    ("Enabled", Palette::surface(), Palette::muted())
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
                                                            .when(!last_run_lbl.is_empty(), |el| el.child(
                                                                div()
                                                                    .text_size(px(10.0))
                                                                    .text_color(Palette::muted())
                                                                    .truncate()
                                                                    .child(last_run_lbl),
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.0))
                                                            .flex_shrink_0()
                                                            .when(key == "previews" && self.preview.poster_bg_loading_active, |el| {
                                                                el.child(modal_btn("bg-stop-previews-live", "Stop", false, cx.listener(|this, _, _, cx| {
                                                                    this.cancel_background_poster_warming();
                                                                    cx.notify();
                                                                })))
                                                            })
                                                            .when(enabled && (paused || running_now || (key == "previews" && self.preview.poster_bg_loading_active)), |d| {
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

    pub(in crate::ui) fn open_message_center(&mut self, cx: &mut Context<Self>) {
        self.lineage_popover_open = false;
        self.transcode.running_encodes_popover_open = false;
        self.settings.bg_tasks_popover_open = false;
        self.message_center_open = true;
        self.clear_transient_notice();
        for message in &mut self.message_history { message.read = true; }
        cx.notify();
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
                    .debug_selector(|| "status-message-center-popover".into())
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
