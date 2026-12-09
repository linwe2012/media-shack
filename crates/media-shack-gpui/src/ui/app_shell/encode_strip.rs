use gpui_kit::component::Sizable;
use super::helpers::*;
use super::state::*;
use super::MediaShackApp;
use crate::db::JobRowSummary;
use crate::models::{JobProgressEvent, JobStatus};
use crate::queue_ops::PendingJobPatch;
use crate::ui::components::*;
use crate::ui::job_details::issue_mentions_pix_fmt;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::Size as ComponentSize;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;
use std::sync::Arc;

impl MediaShackApp {
    pub(in crate::ui) fn has_paused_waiting_jobs(&self) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        if !tab.is_paused {
            return false;
        }
        self.active_rows()
            .map(|rows| {
                rows.iter().any(|j| {
                    matches!(
                        j.status,
                        JobStatus::Ready | JobStatus::Queued | JobStatus::Interrupted
                    )
                })
            })
            .unwrap_or(false)
    }

    pub(in crate::ui) fn render_metric_bar_dropdown(
        &self,
        prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current_icon = match self.transcode.metric_bar_kind {
            MetricBarKind::Size => IconName::Database,
            MetricBarKind::Bitrate => IconName::Activity,
            MetricBarKind::Duration => IconName::Clock,
            MetricBarKind::Off => IconName::X,
        };
        let opts = [
            (MetricBarKind::Size, "Size", IconName::Database),
            (MetricBarKind::Bitrate, "Bitrate", IconName::Activity),
            (MetricBarKind::Duration, "Duration", IconName::Clock),
            (MetricBarKind::Off, "Off", IconName::X),
        ];
        div()
            .relative()
            .child(
                toolbar_control_btn(
                    SharedString::from(format!("{prefix}-metric-bar-btn")),
                    self.transcode.metric_bar_menu_open,
                )
                .gap(px(3.0))
                .px(px(8.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.transcode.metric_bar_menu_open = !this.transcode.metric_bar_menu_open;
                    if this.transcode.metric_bar_menu_open {
                        this.transcode.columns_menu_open = false;
                        this.transcode.enc_actions_menu_open = false;
                    }
                    cx.notify();
                }))
                .child(lucide_icon(
                    current_icon,
                    13.0,
                    if self.transcode.metric_bar_menu_open {
                        Palette::accent_text()
                    } else {
                        Palette::text()
                    },
                ))
                .child(lucide_icon(
                    if self.transcode.metric_bar_menu_open {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    },
                    10.5,
                    Palette::muted(),
                )),
            )
            .when(self.transcode.metric_bar_menu_open, |el| {
                el.child(
                    deferred(
                        dropdown_menu_surface(138.0)
                            .absolute()
                            .top(px(CTRL_BAR_HEIGHT + 4.0))
                            .right_0()
                            .children(opts.into_iter().map(|(kind, label, icon)| {
                                let active = self.transcode.metric_bar_kind == kind;
                                div()
                                    .id(SharedString::from(format!("{prefix}-bar-opt-{label}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if active {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if active {
                                        Palette::accent_text()
                                    } else {
                                        Palette::text()
                                    })
                                    .when(!active, |b| b.hover(|s| s.bg(Palette::hover_bg())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.transcode.metric_bar_kind = kind;
                                        this.transcode.metric_bar_menu_open = false;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(7.0))
                                            .child(lucide_icon(
                                                icon,
                                                12.5,
                                                if active {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            ))
                                            .child(label),
                                    )
                                    .when(active, |b| {
                                        b.child(lucide_icon(
                                            IconName::Check,
                                            11.5,
                                            Palette::accent_text(),
                                        ))
                                    })
                            })),
                    )
                    .with_priority(1),
                )
            })
    }

    pub(in crate::ui) fn render_columns_picker(
        &self,
        prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cols: [(&'static str, &'static str, bool); 8] = [
            ("row_num", "Row #", self.transcode.show_row_num_col),
            ("preview", "Preview", self.transcode.show_preview_col),
            ("codec", "Codec", self.transcode.show_codec_col),
            ("res", "Resolution", self.transcode.show_res_col),
            ("dur", "Duration", self.transcode.show_dur_col),
            ("size", "Size", self.transcode.show_size_col),
            ("bitrate", "Bitrate", self.transcode.show_bitrate_col),
            ("status", "Status", self.transcode.show_status_col),
        ];
        div()
            .relative()
            .child(
                toolbar_control_btn(
                    SharedString::from(format!("{prefix}-columns-btn")),
                    self.transcode.columns_menu_open,
                )
                .gap(px(4.0))
                .px(px(7.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.transcode.columns_menu_open = !this.transcode.columns_menu_open;
                    if this.transcode.columns_menu_open {
                        this.transcode.metric_bar_menu_open = false;
                        this.transcode.enc_actions_menu_open = false;
                    }
                    cx.notify();
                }))
                .child(lucide_icon(
                    IconName::Columns2,
                    13.0,
                    if self.transcode.columns_menu_open {
                        Palette::accent_text()
                    } else {
                        Palette::text()
                    },
                ))
                .child(lucide_icon(
                    if self.transcode.columns_menu_open {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    },
                    10.5,
                    Palette::muted(),
                )),
            )
            .when(self.transcode.columns_menu_open, |el| {
                el.child(
                    deferred(
                        dropdown_menu_surface(164.0)
                            .absolute()
                            .top(px(CTRL_BAR_HEIGHT + 4.0))
                            .right_0()
                            .children(cols.into_iter().map(|(key, label, active)| {
                                div()
                                    .id(SharedString::from(format!("{prefix}-col-opt-{key}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(7.0))
                                    .px(px(9.0))
                                    .py(px(6.0))
                                    .rounded(px(7.0))
                                    .border_1()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if active {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .border_color(if active {
                                        Palette::accent_border()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if active {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(!active, |b| b.hover(|s| s.bg(Palette::hover_bg())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        match key {
                                            "row_num" => {
                                                this.transcode.show_row_num_col = !this.transcode.show_row_num_col
                                            }
                                            "preview" => {
                                                this.transcode.show_preview_col = !this.transcode.show_preview_col;
                                                if this.transcode.show_preview_col {
                                                    this.ensure_posters_warmed_for_active_tab(cx);
                                                }
                                            }
                                            "codec" => this.transcode.show_codec_col = !this.transcode.show_codec_col,
                                            "res" => this.transcode.show_res_col = !this.transcode.show_res_col,
                                            "dur" => this.transcode.show_dur_col = !this.transcode.show_dur_col,
                                            "size" => this.transcode.show_size_col = !this.transcode.show_size_col,
                                            "bitrate" => {
                                                this.transcode.show_bitrate_col = !this.transcode.show_bitrate_col
                                            }
                                            "status" => {
                                                this.transcode.show_status_col = !this.transcode.show_status_col
                                            }
                                            _ => {}
                                        }
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        if active {
                                            IconName::Check
                                        } else {
                                            IconName::Plus
                                        },
                                        11.5,
                                        if active {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        },
                                    ))
                                    .child(label)
                            })),
                    )
                    .with_priority(1),
                )
            })
    }

    pub(in crate::ui) fn render_encode_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let qid = active_tab
            .as_ref()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        let rows = self.active_rows().cloned();
        let videos_count = rows
            .as_ref()
            .map(|r| r.len())
            .unwrap_or(self.filter.cached_active_count);

        let mut queued_count = 0usize;
        let mut done_count = 0usize;
        let mut completed_count = 0usize;
        let mut active_count = 0usize;
        let mut failed_count = 0usize;
        let mut warn_count = 0usize;
        let mut waiting_count = 0usize;
        let mut total_bytes: u64 = 0;
        let mut done_bytes: u64 = 0;
        let mut err_bytes: u64 = 0;
        let mut warn_bytes: u64 = 0;
        let mut sum_comp_in: u64 = 0;
        let mut sum_comp_out: u64 = 0;
        let mut active_row: Option<JobRowSummary> = None;

        if let Some(ref r) = rows {
            for j in r.iter() {
                if !j.is_queued {
                    continue;
                }
                queued_count += 1;
                total_bytes = total_bytes.saturating_add(j.input_bytes);
                match j.status {
                    JobStatus::Completed => {
                        done_count += 1;
                        completed_count += 1;
                        done_bytes = done_bytes.saturating_add(j.input_bytes);
                        if let Some(ob) = j.output_bytes.filter(|&b| b > 0) {
                            sum_comp_in = sum_comp_in.saturating_add(j.input_bytes);
                            sum_comp_out = sum_comp_out.saturating_add(ob);
                        }
                    }
                    JobStatus::BelowSavingsTarget => {
                        done_count += 1;
                        done_bytes = done_bytes.saturating_add(j.input_bytes);
                    }
                    JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing => {
                        active_count += 1;
                        let replace = match active_row.as_ref() {
                            None => true,
                            Some(cur) => {
                                let oa = self
                                    .transcode.encode_run_order
                                    .get(&j.id)
                                    .copied()
                                    .unwrap_or(u64::MAX);
                                let ob = self
                                    .transcode.encode_run_order
                                    .get(&cur.id)
                                    .copied()
                                    .unwrap_or(u64::MAX);
                                (oa, j.position) < (ob, cur.position)
                            }
                        };
                        if replace {
                            active_row = Some(j.clone());
                        }
                    }
                    JobStatus::Ready | JobStatus::Queued | JobStatus::Probing => {
                        active_count += 1;
                        waiting_count += 1;
                    }
                    JobStatus::Failed => {
                        failed_count += 1;
                        err_bytes = err_bytes.saturating_add(j.input_bytes);
                    }
                    JobStatus::Interrupted | JobStatus::NeedsAttention | JobStatus::Canceled => {
                        warn_count += 1;
                        warn_bytes = warn_bytes.saturating_add(j.input_bytes);
                    }
                    JobStatus::Listed => {}
                }
            }
        }

        let live_prog = self.transcode.active_progress.as_ref().filter(|p| p.queue_id == qid);
        let is_running = active_row.is_some();
        let pause_scheduled = active_tab
            .as_ref()
            .map(|t| t.pause_after_current)
            .unwrap_or(false);
        let has_paused_waiting = active_tab.as_ref().map(|t| t.is_paused).unwrap_or(false)
            && !is_running
            && (waiting_count > 0 || warn_count > 0);

        let (cur_pct, cur_stat, cur_color) = if let Some(ref aj) = active_row {
            if matches!(aj.status, JobStatus::Verifying | JobStatus::Publishing) {
                (99.0f64, "99%".to_string(), Palette::accent())
            } else {
                let lp = self
                    .transcode.active_progresses
                    .get(&aj.id)
                    .or_else(|| live_prog.filter(|p| p.job_id == aj.id));
                let dur = lp
                    .and_then(|p| p.duration_secs)
                    .or(aj.duration_secs)
                    .unwrap_or(0.0);
                let out_t = lp.map(|p| p.out_time_secs).unwrap_or(0.0);
                let pct = if dur > 0.0 {
                    ((out_t / dur) * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                (pct, format!("{pct:.1}%"), Palette::accent())
            }
        } else if waiting_count > 0 {
            (0.0, "Waiting".to_string(), Palette::muted())
        } else if queued_count > 0 {
            if failed_count > 0 {
                (100.0, "Failed".to_string(), Palette::danger())
            } else if warn_count > 0 {
                (100.0, "Review".to_string(), Palette::warn())
            } else {
                (100.0, "100%".to_string(), Palette::ok())
            }
        } else {
            (0.0, "0%".to_string(), Palette::muted())
        };

        let active_frac_bytes = active_row
            .as_ref()
            .map(|aj| (aj.input_bytes as f64) * (cur_pct / 100.0))
            .unwrap_or(0.0);
        let tot_ok_pct = if total_bytes > 0 {
            ((done_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0)
        } else if queued_count > 0 {
            (done_count as f64 / queued_count as f64) * 100.0
        } else {
            0.0
        };
        let tot_active_pct = if total_bytes > 0 {
            ((active_frac_bytes / total_bytes as f64) * 100.0)
                .clamp(0.0, (100.0 - tot_ok_pct).max(0.0))
        } else {
            0.0
        };
        let tot_err_pct = if total_bytes > 0 {
            ((err_bytes as f64 / total_bytes as f64) * 100.0)
                .clamp(0.0, (100.0 - tot_ok_pct - tot_active_pct).max(0.0))
        } else {
            0.0
        };
        let tot_warn_pct = if total_bytes > 0 {
            ((warn_bytes as f64 / total_bytes as f64) * 100.0).clamp(
                0.0,
                (100.0 - tot_ok_pct - tot_active_pct - tot_err_pct).max(0.0),
            )
        } else {
            0.0
        };
        let tot_pct = (tot_ok_pct + tot_active_pct).clamp(0.0, 100.0);

        let saved_label: Option<(String, bool)> = if sum_comp_in > 0 && sum_comp_out > 0 {
            if sum_comp_in >= sum_comp_out {
                Some((
                    format!("{} saved", format_bytes(sum_comp_in - sum_comp_out)),
                    false,
                ))
            } else {
                Some((
                    format!("+{} larger", format_bytes(sum_comp_out - sum_comp_in)),
                    true,
                ))
            }
        } else {
            None
        };

        let review_count = self
            .queue_ui
            .queued_jobs_cache
            .get(&qid)
            .map(|jobs| {
                jobs.iter()
                    .filter(|j| {
                        j.status == JobStatus::Completed
                            && j.cleanup_outcome != crate::models::CleanupOutcome::Trashed
                    })
                    .count()
            })
            .unwrap_or(completed_count);

        let qid_pause = qid.clone();
        let qid_stop = qid.clone();
        let qid_resume = qid.clone();

        div()
            .id("encode-strip-bar")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .min_h(px(30.0))
            // Left: Segmented Videos | Queue toggle (matches mockup + mode-switcher)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .h(px(30.0))
                    .p(px(2.0))
                    .rounded(px(8.0))
                    .bg(Palette::seg_track())
                    .border_1()
                    .border_color(Palette::border())
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("btn-strip-videos")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .h(px(24.0))
                            .px(px(10.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(if !self.transcode.queue_view_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .bg(if !self.transcode.queue_view_active {
                                Palette::seg_active()
                            } else {
                                rgba(0x00000000)
                            })
                            .text_color(if !self.transcode.queue_view_active {
                                Palette::text()
                            } else {
                                Palette::muted()
                            })
                            .when(self.transcode.queue_view_active, |el| {
                                el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.transcode.queue_view_active {
                                    this.transcode.queue_view_active = false;
                                    this.queue_ui.open_menu_job_id = None;
                                    this.queue_ui.priority_menu_open = false;
                                    this.queue_ui.more_menu_open = false;
                                    cx.notify();
                                }
                            }))
                            .child("Videos")
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child(format_thousands(videos_count)),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-strip-queue")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .h(px(24.0))
                            .px(px(10.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(if self.transcode.queue_view_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .bg(if self.transcode.queue_view_active {
                                Palette::seg_active()
                            } else {
                                rgba(0x00000000)
                            })
                            .text_color(if self.transcode.queue_view_active {
                                Palette::text()
                            } else {
                                Palette::muted()
                            })
                            .when(!self.transcode.queue_view_active, |el| {
                                el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.transcode.queue_view_active {
                                    this.transcode.queue_view_active = true;
                                    this.transcode.stats_view_active = false;
                                    let qid = this.active_queue_id();
                                    this.ensure_queue_jobs_loaded(&qid, true, cx);
                                    cx.notify();
                                }
                            }))
                            .when(is_running || active_count > 0, |el| {
                                el.child(
                                    div().w(px(6.0)).h(px(6.0)).rounded_full().bg(Palette::ok()),
                                )
                            })
                            .child("Queue")
                            .child(
                                div()
                                    .px(px(if queued_count > 0 { 6.0 } else { 0.0 }))
                                    .py(px(if queued_count > 0 { 0.5 } else { 0.0 }))
                                    .rounded_full()
                                    .bg(if queued_count > 0 {
                                        Palette::ok_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if queued_count > 0 {
                                        Palette::ok()
                                    } else {
                                        Palette::muted()
                                    })
                                    .child(format_thousands(queued_count)),
                            ),
                    ),
            )
            // Center: Dual compact progress bars (Current + Total)
            .when(queued_count > 0, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .flex_1()
                        .min_w_0()
                        .px(px(6.0))
                        .overflow_hidden()
                        .text_size(px(11.5))
                        // Current video progress bar
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_auto()
                                .min_w_0()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_color(Palette::muted())
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex_shrink_0()
                                        .child("Current"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(36.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(Palette::surface_elevated())
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(
                                                    (cur_pct / 100.0).clamp(0.0, 1.0) as f32
                                                ))
                                                .rounded_full()
                                                .bg(cur_color),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .flex_shrink_0()
                                        .child(cur_stat),
                                ),
                        )
                        .child(
                            div()
                                .text_color(Palette::muted())
                                .opacity(0.55)
                                .flex_shrink_0()
                                .child("·"),
                        )
                        // Total queue progress bar
                        .child({
                            let tot_segs: Vec<(f64, Rgba)> = [
                                (tot_ok_pct, Palette::ok()),
                                (tot_active_pct, Palette::accent()),
                                (tot_err_pct, Palette::danger()),
                                (tot_warn_pct, Palette::warn()),
                            ]
                            .into_iter()
                            .filter(|(pct, _)| *pct > 0.0)
                            .collect();
                            let seg_len = tot_segs.len();
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_auto()
                                .min_w_0()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_color(Palette::muted())
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex_shrink_0()
                                        .child(format!("{done_count}/{queued_count} done")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_1()
                                        .min_w(px(36.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(Palette::surface_elevated())
                                        .overflow_hidden()
                                        .children(tot_segs.into_iter().enumerate().map(
                                            |(idx, (pct, col))| {
                                                div()
                                                    .h_full()
                                                    .w(relative((pct / 100.0) as f32))
                                                    .bg(col)
                                                    .when(idx == 0, |d| d.rounded_l_full())
                                                    .when(idx + 1 == seg_len, |d| {
                                                        d.rounded_r_full()
                                                    })
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::ok())
                                        .flex_shrink_0()
                                        .child(format!("{tot_pct:.1}%")),
                                )
                                .when_some(saved_label, |d, (saved, is_larger)| {
                                    d.child(
                                        div()
                                            .text_color(if is_larger {
                                                Palette::warn()
                                            } else {
                                                Palette::muted()
                                            })
                                            .truncate()
                                            .child(format!("· {saved}")),
                                    )
                                })
                        }),
                )
            })
            // Right: Always-accessible queue controls (Pause After / Resume / Stop / Review)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .when(is_running, |el| {
                        el.child(
                            div()
                                .id("btn-strip-pause")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .h(px(30.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(if pause_scheduled {
                                    Palette::surface_elevated()
                                } else {
                                    Palette::surface()
                                })
                                .hover(|s| s.bg(Palette::surface_elevated()))
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::text())
                                .tooltip(shell_tooltip(if pause_scheduled {
                                    "Cancel pausing after the current file"
                                } else {
                                    "Pause queue after the current file finishes"
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !qid_pause.is_empty() {
                                        if let Err(err) = this.backend.pause_after_current(&qid_pause) {
                                            this.set_error(err);
                                            cx.notify();
                                        } else {
                                            this.reload_meta_only(cx);
                                        }
                                    }
                                }))
                                .child(lucide_icon(IconName::Pause, 12.0, Palette::muted()))
                                .child(if pause_scheduled {
                                    "Cancel Pause"
                                } else {
                                    "Pause After"
                                }),
                        )
                    })
                    .when(!is_running && has_paused_waiting, |el| {
                        el.child(
                            div()
                                .id("btn-strip-resume")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .h(px(30.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(Palette::accent())
                                .border_1()
                                .border_color(Palette::accent())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::accent_fg())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !qid_resume.is_empty() {
                                        this.run_start_queue_with_consent(&qid_resume, None, cx);
                                    }
                                }))
                                .child(lucide_icon(IconName::Play, 12.0, Palette::accent_fg()))
                                .child("Resume"),
                        )
                    })
                    .when(active_count > 0, |el| {
                        el.child(
                            div()
                                .id("btn-strip-stop")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .h(px(30.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .border_1()
                                .border_color(Palette::danger())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::danger())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !qid_stop.is_empty() {
                                        match this.backend.stop_all_queue_jobs(&qid_stop) {
                                            Ok(n) => {
                                                this.set_status(format!("Stopped {n} job(s)."));
                                                this.reload_active_queue_data(cx);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }
                                }))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded(px(1.5))
                                        .bg(Palette::danger()),
                                )
                                .child("Stop"),
                        )
                    })
                    .when(review_count > 0, |el| {
                        el.child(
                            div()
                                .id("btn-strip-review")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .h(px(30.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(Palette::surface())
                                .hover(|s| s.bg(Palette::surface_elevated()))
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::text())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_batch_resolve_modal(Vec::new(), cx);
                                }))
                                .child(lucide_icon(IconName::Eye, 13.0, Palette::muted()))
                                .child(format!("Review ({review_count})")),
                        )
                    }),
            )
    }

    pub(in crate::ui) fn sync_encode_run_order(&mut self) {
        let active_ids: HashSet<String> = self
            .transcode.active_progresses
            .iter()
            .filter(|(_, p)| {
                matches!(
                    p.status,
                    JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                )
            })
            .map(|(id, _)| id.clone())
            .collect();
        self.transcode.encode_run_order
            .retain(|id, _| active_ids.contains(id));
        let mut unseen: Vec<(String, f64)> = self
            .transcode.active_progresses
            .iter()
            .filter(|(id, _)| active_ids.contains(*id) && !self.transcode.encode_run_order.contains_key(*id))
            .map(|(id, p)| (id.clone(), p.elapsed_secs))
            .collect();
        unseen.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        for (id, _) in unseen {
            self.transcode.encode_run_order.insert(id, self.transcode.next_encode_run_seq);
            self.transcode.next_encode_run_seq = self.transcode.next_encode_run_seq.saturating_add(1);
        }
        if self.transcode.encode_run_order.is_empty() {
            self.transcode.running_encodes_popover_open = false;
        }
    }

    pub(in crate::ui) fn ordered_running_encodes(&self) -> Vec<RunningEncodeDisplay> {
        let mut active: Vec<&JobProgressEvent> = self
            .transcode.active_progresses
            .values()
            .filter(|p| {
                matches!(
                    p.status,
                    JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                )
            })
            .collect();
        active.sort_by(|a, b| {
            let oa = self
                .transcode.encode_run_order
                .get(&a.job_id)
                .copied()
                .unwrap_or(u64::MAX);
            let ob = self
                .transcode.encode_run_order
                .get(&b.job_id)
                .copied()
                .unwrap_or(u64::MAX);
            oa.cmp(&ob)
                .then_with(|| {
                    b.elapsed_secs
                        .partial_cmp(&a.elapsed_secs)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.job_id.cmp(&b.job_id))
        });
        active
            .into_iter()
            .map(|p| {
                let queue_name = self
                    .meta
                    .as_ref()
                    .and_then(|m| m.queues.iter().find(|q| q.id == p.queue_id))
                    .map(|q| q.name.clone())
                    .unwrap_or_else(|| "Queue".to_string());
                let file_name = self
                    .queue_ui
                    .queued_jobs_cache
                    .get(&p.queue_id)
                    .and_then(|jobs| jobs.iter().find(|j| j.id == p.job_id))
                    .map(|j| {
                        std::path::Path::new(&j.source_path)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| j.source_path.clone())
                    })
                    .or_else(|| {
                        self.tab_rows_cache
                            .get(&p.queue_id)
                            .and_then(|rows| rows.iter().find(|r| r.id == p.job_id))
                            .map(|r| {
                                std::path::Path::new(&r.source_path)
                                    .file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_else(|| r.source_path.clone())
                            })
                    })
                    .unwrap_or_else(|| "Encoding job".to_string());
                let pct = match p.status {
                    JobStatus::Verifying | JobStatus::Publishing => Some(99.0),
                    _ => p.duration_secs.and_then(|d| {
                        if d > 0.0 {
                            Some(((p.out_time_secs / d) * 100.0).clamp(0.0, 100.0))
                        } else {
                            None
                        }
                    }),
                };
                let speed_label = p
                    .speed
                    .filter(|&s| s > 0.0)
                    .map(|s| format!("{s:.2}×"))
                    .unwrap_or_default();
                let eta_label = p
                    .eta_secs
                    .filter(|&e| e > 0.0)
                    .map(|e| format!("ETA {}", format_duration(Some(e))))
                    .unwrap_or_default();
                RunningEncodeDisplay {
                    job_id: p.job_id.clone(),
                    queue_id: p.queue_id.clone(),
                    queue_name,
                    file_name,
                    pct,
                    speed_label,
                    eta_label,
                    status: p.status,
                }
            })
            .collect()
    }

    pub(in crate::ui) fn render_running_encodes_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.ordered_running_encodes();
        let multi_tab = self
            .meta
            .as_ref()
            .map(|m| m.queues.len() > 1)
            .unwrap_or(false);
        let count = items.len();

        div()
            .id("status-encode-popover-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .items_start()
            .justify_end()
            .pl(px(12.0))
            .pb(px(32.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.transcode.running_encodes_popover_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("status-encode-popover")
                    .w(px(430.0))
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
                            .px(px(10.0))
                            .py(px(8.0))
                            .bg(Palette::surface_elevated())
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
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Running Encodes"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child(format!("{count} active")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("status-encode-list")
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .p(px(4.0))
                            .max_h(px(280.0))
                            .overflow_y_scroll()
                            .children(items.into_iter().map(|item| {
                                let jid = item.job_id;
                                let qid = item.queue_id;
                                let queue_name = item.queue_name;
                                let file_name = item.file_name;
                                let pct_opt = item.pct;
                                let speed_lbl = item.speed_label;
                                let eta_lbl = item.eta_label;
                                let status = item.status;
                                let pct_text = match pct_opt {
                                    Some(p) => format!("{:.0}%", p),
                                    None => status.as_str().to_string(),
                                };
                                let ratio = pct_opt
                                    .map(|p| (p.clamp(0.0, 100.0) / 100.0).clamp(0.03, 1.0) as f32)
                                    .unwrap_or(0.05);
                                let jid_click = jid.clone();
                                let qid_click = qid.clone();
                                div()
                                    .id(SharedString::from(format!("running-enc-item-{jid}")))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .px(px(9.0))
                                    .py(px(7.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.transcode.running_encodes_popover_open = false;
                                        let cur_qid = this
                                            .meta
                                            .as_ref()
                                            .map(|m| m.active_queue_id.clone())
                                            .unwrap_or_default();
                                        if cur_qid != qid_click {
                                            let backend_bg = this.backend.clone();
                                            let qid_bg = qid_click.clone();
                                            cx.spawn(async move |this, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move {
                                                        backend_bg.select_queue_tab(&qid_bg)
                                                    })
                                                    .await;
                                                if let Err(err) = res {
                                                    let _ = this.update(cx, |app, cx| {
                                                        app.set_error(err);
                                                        cx.notify();
                                                    });
                                                }
                                            })
                                            .detach();
                                            if let Some(ref mut meta) = this.meta {
                                                meta.active_queue_id = qid_click.clone();
                                            }
                                        }
                                        this.settings.settings_open = false;
                                        this.library_view_active = false;
                                        this.transcode.queue_view_active = true;
                                        this.selected_job_id = Some(jid_click.clone());
                                        this.sidebar_tab = SidebarTab::JobDetails;
                                        this.ensure_queue_jobs_loaded(&qid_click, true, cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(file_name),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .flex_shrink_0()
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::muted())
                                                    .when(multi_tab, |d| {
                                                        d.child(
                                                            div()
                                                                .px(px(5.0))
                                                                .py(px(1.0))
                                                                .rounded(px(4.0))
                                                                .bg(Palette::surface_elevated())
                                                                .border_1()
                                                                .border_color(Palette::border())
                                                                .text_size(px(10.0))
                                                                .child(queue_name),
                                                        )
                                                    })
                                                    .when(!speed_lbl.is_empty(), |d| {
                                                        d.child(speed_lbl)
                                                    })
                                                    .when(!eta_lbl.is_empty(), |d| d.child(eta_lbl))
                                                    .child(
                                                        div()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child(pct_text),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(4.0))
                                            .rounded_full()
                                            .bg(Palette::canvas())
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(ratio))
                                                    .rounded_full()
                                                    .bg(Palette::accent()),
                                            ),
                                    )
                            })),
                    ),
            )
    }

    pub(in crate::ui) fn render_transcode_controls_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_filters = self.active_filter_count();
        let sel_count = self.selected_ids.len();
        let search_modes = [
            (SearchMode::Name, "Name"),
            (SearchMode::Path, "Path"),
            (SearchMode::Regex, ".*"),
        ];

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(2.0))
                    .py(px(0.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .h(px(CTRL_BAR_HEIGHT))
                                    .pl(px(9.0))
                                    .pr(px(3.0))
                                    .rounded(px(CTRL_BAR_RADIUS))
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(lucide_icon(IconName::Search, 12.5, Palette::muted()))
                                    .child(
                                        div().w(px(176.0)).h_full().flex().items_center().child(
                                            Input::new(&self.filter.search_input)
                                                .with_size(ComponentSize::XSmall)
                                                .appearance(false)
                                                .h_full()
                                                .w_full()
                                                .px_0()
                                                .py_0()
                                                .bg(rgba(0x00000000))
                                                .border_0(),
                                        ),
                                    )
                                    .child(div().flex().items_center().gap(px(2.0)).children(
                                        search_modes.into_iter().map(|(m, lbl)| {
                                            let on = self.filter.search_mode == m;
                                            div()
                                                .id(SharedString::from(format!("sm-{lbl}")))
                                                .flex()
                                                .items_center()
                                                .h(px(CTRL_BAR_INNER_HEIGHT))
                                                .px(px(6.0))
                                                .rounded(px(CTRL_BAR_INNER_RADIUS))
                                                .cursor_pointer()
                                                .text_xs()
                                                .bg(if on {
                                                    Palette::seg_active()
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .text_color(if on {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.filter.search_mode = m;
                                                    this.persist_ui_filters();
                                                    this.rebuild_filtered_cache();
                                                    cx.notify();
                                                }))
                                                .child(lbl)
                                        }),
                                    )),
                            )
                            .child(
                                toolbar_control_btn(
                                    "btn-more-filters",
                                    self.filter.filters_drawer_open || active_filters > 0,
                                )
                                .gap(px(5.0))
                                .px(px(9.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.filter.filters_drawer_open = !this.filter.filters_drawer_open;
                                    cx.notify();
                                }))
                                .child(lucide_icon(
                                    IconName::SlidersHorizontal,
                                    12.5,
                                    if self.filter.filters_drawer_open || active_filters > 0 {
                                        Palette::accent_text()
                                    } else {
                                        Palette::muted()
                                    },
                                ))
                                .child(if active_filters > 0 {
                                    format!("Filters ({active_filters})")
                                } else {
                                    "Filters".to_string()
                                })
                                .child(lucide_icon(
                                    if self.filter.filters_drawer_open {
                                        IconName::ChevronUp
                                    } else {
                                        IconName::ChevronDown
                                    },
                                    12.0,
                                    Palette::muted(),
                                )),
                            )
                            .when(self.filter.codec_filter != CodecFilter::All, |el| {
                                el.child(
                                    div()
                                        .id("chip-clr-codec")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.codec_filter = CodecFilter::All;
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(format!("Codec: {:?}", self.filter.codec_filter))
                                        .child(lucide_icon(
                                            IconName::X,
                                            10.5,
                                            Palette::accent_text(),
                                        )),
                                )
                            })
                            .when(self.filter.size_min_mb > 0.0, |el| {
                                let op = if self.filter.size_lt { "<" } else { "≥" };
                                let lbl = if self.filter.size_min_mb >= 1024.0 {
                                    format!("Size: {op} {:.2} GB", self.filter.size_min_mb / 1024.0)
                                } else {
                                    format!("Size: {op} {:.0} MB", self.filter.size_min_mb)
                                };
                                el.child(
                                    div()
                                        .id("chip-clr-size")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.size_min_mb = 0.0;
                                            this.filter.size_input_text.clear();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                        .child(lucide_icon(
                                            IconName::X,
                                            10.5,
                                            Palette::accent_text(),
                                        )),
                                )
                            })
                            .when(self.filter.bitrate_mbps > 0.0, |el| {
                                let op = if self.filter.bitrate_lt { "<" } else { "≥" };
                                el.child(
                                    div()
                                        .id("chip-clr-br-num")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.bitrate_mbps = 0.0;
                                            this.filter.bitrate_input_text.clear();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(format!(
                                            "Bitrate: {op} {:.1} Mbps",
                                            self.filter.bitrate_mbps
                                        ))
                                        .child(lucide_icon(
                                            IconName::X,
                                            10.5,
                                            Palette::accent_text(),
                                        )),
                                )
                            })
                            .when(self.filter.res_height > 0, |el| {
                                let op = if self.filter.res_lt { "<" } else { "≥" };
                                el.child(
                                    div()
                                        .id("chip-clr-res")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.res_height = 0;
                                            this.filter.res_input_text.clear();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(format!("Res: {op} {}p", self.filter.res_height))
                                        .child(lucide_icon(
                                            IconName::X,
                                            10.5,
                                            Palette::accent_text(),
                                        )),
                                )
                            })
                            .when(self.filter.dur_secs > 0, |el| {
                                let op = if self.filter.dur_lt { "<" } else { "≥" };
                                let lbl =
                                    if self.filter.dur_secs >= 3600 && self.filter.dur_secs.is_multiple_of(60) {
                                        format!("Dur: {op} {:.1}h", self.filter.dur_secs as f64 / 3600.0)
                                    } else if self.filter.dur_secs >= 60 {
                                        format!("Dur: {op} {:.1}m", self.filter.dur_secs as f64 / 60.0)
                                    } else {
                                        format!("Dur: {op} {}s", self.filter.dur_secs)
                                    };
                                el.child(
                                    div()
                                        .id("chip-clr-dur")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.dur_secs = 0;
                                            this.filter.dur_input_text.clear();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                        .child(lucide_icon(
                                            IconName::X,
                                            10.5,
                                            Palette::accent_text(),
                                        )),
                                )
                            })
                            .children(self.filter.text_rules.iter().map(|rule| {
                                let rid = rule.id;
                                let is_exc = rule.action == TextRuleAction::Exclude;
                                let has_err = self.filter.text_rule_errors.contains_key(&rid);
                                let scope_lbl = match rule.target {
                                    TextRuleTarget::Path => "Path",
                                    TextRuleTarget::Name => "Name",
                                    TextRuleTarget::Any => "Text",
                                };
                                let prefix = if is_exc { "Exclude" } else { "Include" };
                                let val_txt = if rule.mode == TextRuleMode::Regex {
                                    format!("/{}/", rule.value)
                                } else {
                                    format!("\"{}\"", rule.value)
                                };
                                let chip_lbl = if has_err {
                                    format!("{prefix} {scope_lbl}: {val_txt} (invalid regex)")
                                } else {
                                    format!("{prefix} {scope_lbl}: {val_txt}")
                                };
                                let fg = if has_err || is_exc {
                                    Palette::danger()
                                } else {
                                    Palette::accent_text()
                                };
                                let bg = if has_err || is_exc {
                                    Palette::danger_soft()
                                } else {
                                    Palette::accent_soft()
                                };
                                div()
                                    .id(SharedString::from(format!("chip-clr-tr-{rid}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .bg(bg)
                                    .text_xs()
                                    .text_color(fg)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.filter.text_rules.retain(|r| r.id != rid);
                                        this.persist_ui_filters();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(chip_lbl)
                                    .child(lucide_icon(IconName::X, 10.5, fg))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                toolbar_seg_group()
                                    .child(
                                        div()
                                            .id("enc-view-list")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(CTRL_BAR_INNER_HEIGHT))
                                            .px(px(7.0))
                                            .rounded(px(CTRL_BAR_INNER_RADIUS))
                                            .cursor_pointer()
                                            .bg(
                                                if self.transcode.view_display_mode == ViewDisplayMode::List {
                                                    Palette::seg_active()
                                                } else {
                                                    rgba(0x00000000)
                                                },
                                            )
                                            .when(
                                                self.transcode.view_display_mode != ViewDisplayMode::List,
                                                |el| el.hover(|s| s.bg(Palette::hover_bg())),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.transcode.view_display_mode = ViewDisplayMode::List;
                                                this.ensure_posters_warmed_for_active_tab(cx);
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(
                                                IconName::List,
                                                13.0,
                                                if self.transcode.view_display_mode == ViewDisplayMode::List {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("enc-view-gallery")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(CTRL_BAR_INNER_HEIGHT))
                                            .px(px(7.0))
                                            .rounded(px(CTRL_BAR_INNER_RADIUS))
                                            .cursor_pointer()
                                            .bg(
                                                if self.transcode.view_display_mode
                                                    == ViewDisplayMode::Gallery
                                                {
                                                    Palette::seg_active()
                                                } else {
                                                    rgba(0x00000000)
                                                },
                                            )
                                            .when(
                                                self.transcode.view_display_mode != ViewDisplayMode::Gallery,
                                                |el| el.hover(|s| s.bg(Palette::hover_bg())),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.transcode.view_display_mode = ViewDisplayMode::Gallery;
                                                this.ensure_posters_warmed_for_active_tab(cx);
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(
                                                IconName::LayoutGrid,
                                                13.0,
                                                if self.transcode.view_display_mode
                                                    == ViewDisplayMode::Gallery
                                                {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )),
                                    ),
                            )
                            .when(self.transcode.view_display_mode == ViewDisplayMode::List, |el| {
                                el.child(self.render_columns_picker("enc", cx))
                            })
                            .when(self.transcode.view_display_mode == ViewDisplayMode::Gallery, |el| {
                                el.child(self.render_metric_bar_dropdown("enc", cx))
                            })
                            .when(sel_count > 0, |el| {
                                el.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .child(format!("{sel_count} selected")),
                                )
                            })
                            .child(
                                toolbar_control_btn(
                                    "btn-enc-actions-menu",
                                    self.transcode.enc_actions_menu_open,
                                )
                                .gap(px(4.0))
                                .px(px(9.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.transcode.enc_actions_menu_open = !this.transcode.enc_actions_menu_open;
                                    if this.transcode.enc_actions_menu_open {
                                        this.transcode.columns_menu_open = false;
                                        this.transcode.metric_bar_menu_open = false;
                                    }
                                    cx.notify();
                                }))
                                .child("Actions")
                                .child(lucide_icon(
                                    if self.transcode.enc_actions_menu_open {
                                        IconName::ChevronUp
                                    } else {
                                        IconName::ChevronDown
                                    },
                                    12.0,
                                    Palette::muted(),
                                )),
                            ),
                    ),
            )
            .when(self.transcode.enc_actions_menu_open, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(9.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border_strong())
                        .child(
                            div()
                                .id("btn-sel-non-modern")
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::text())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(rows) = this.active_rows().cloned() {
                                        for &ix in &this.filter.cached_filtered_indices {
                                            if let Some(j) = rows.get(ix) {
                                                let c = j.video_codec.as_str();
                                                if c != "HEVC" && c != "H265" && c != "AV1" {
                                                    this.selected_ids.insert(j.id.clone());
                                                }
                                            }
                                        }
                                    }
                                    this.persist_selected_ids();
                                    this.transcode.enc_actions_menu_open = false;
                                    cx.notify();
                                }))
                                .child("Select Non-HEVC/AV1"),
                        )
                        .when(sel_count > 0, |el| {
                            el.child(
                                div()
                                    .id("btn-desel-all")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected_ids.clear();
                                        this.last_checked_anchor = None;
                                        this.persist_selected_ids();
                                        this.forward_menu_open = false;
                                        this.transcode.enc_actions_menu_open = false;
                                        cx.notify();
                                    }))
                                    .child("Clear Selection"),
                            )
                        })
                        .when(self.filter.cached_status_counts.4 > 0, |el| {
                            el.child(
                                div()
                                    .id("btn-fix-pix-fmt-tab")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::warn_soft())
                                    .border_1()
                                    .border_color(Palette::warn())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::warn())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.transcode.batch_compat_fixing {
                                            return;
                                        }
                                        let qid = this.active_queue_id();
                                        let rows = this.active_rows().cloned();
                                        let Some(rows) = rows else {
                                            return;
                                        };
                                        let selected_attn: Vec<String> = rows
                                            .iter()
                                            .filter(|j| {
                                                j.status == JobStatus::NeedsAttention
                                                    && this.selected_ids.contains(&j.id)
                                            })
                                            .map(|j| j.id.clone())
                                            .collect();
                                        let target_ids: Vec<String> = if selected_attn.is_empty() {
                                            rows.iter()
                                                .filter(|j| j.status == JobStatus::NeedsAttention)
                                                .map(|j| j.id.clone())
                                                .collect()
                                        } else {
                                            selected_attn
                                        };
                                        this.transcode.enc_actions_menu_open = false;
                                        if target_ids.is_empty() {
                                            this.set_status(
                                                "No Needs Attention jobs found in this tab.",
                                            );
                                            cx.notify();
                                            return;
                                        }
                                        this.transcode.batch_compat_fixing = true;
                                        this.set_status(
                                            "Enabling 4:2:0 conversion on gated videos…",
                                        );
                                        cx.notify();
                                        let backend = this.backend.clone();
                                        cx.spawn(async move |this, cx| {
                                            let qid_bg = qid.clone();
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move {
                                                    let mut updated_count = 0usize;
                                                    let mut last_err: Option<String> = None;
                                                    for jid in &target_ids {
                                                        let Ok(Some(job)) = backend.get_job(jid) else {
                                                            continue;
                                                        };
                                                        if !job.status.is_pending_editable()
                                                            || job.compat_overrides.allow_pix_fmt_convert
                                                        {
                                                            continue;
                                                        }
                                                        let needs_pix_fix = job
                                                            .plan
                                                            .as_ref()
                                                            .is_some_and(|p| {
                                                                p.issues.iter().any(issue_mentions_pix_fmt)
                                                            });
                                                        if !needs_pix_fix {
                                                            continue;
                                                        }
                                                        let mut ov = job.compat_overrides.clone();
                                                        ov.allow_pix_fmt_convert = true;
                                                        let patch = PendingJobPatch {
                                                            recipe: None,
                                                            compat_overrides: Some(ov),
                                                            destination_path: None,
                                                        };
                                                        match backend.update_pending_job(jid, patch) {
                                                            Ok(_) => updated_count += 1,
                                                            Err(err) => last_err = Some(err),
                                                        }
                                                    }
                                                    let meta = backend.ui_meta_snapshot()?;
                                                    let rows = if qid_bg.is_empty() {
                                                        Vec::new()
                                                    } else {
                                                        backend.load_tab_rows(&qid_bg)?
                                                    };
                                                    Ok::<_, String>((
                                                        updated_count,
                                                        last_err,
                                                        meta,
                                                        rows,
                                                    ))
                                                })
                                                .await;
                                            let _ = this.update(cx, |app, cx| {
                                                app.transcode.batch_compat_fixing = false;
                                                match res {
                                                    Ok((updated_count, last_err, meta, rows)) => {
                                                        app.transcode.active_progress =
                                                            meta.active_progress.clone();
                                                        app.meta = Some(meta);
                                                        if !qid.is_empty() {
                                                            app.tab_rows_cache
                                                                .insert(qid.clone(), Arc::new(rows));
                                                        }
                                                        app.last_from_cache = false;
                                                        app.rebuild_filtered_cache();
                                                        if let Some(detail_id) =
                                                            app.transcode.detail_job_id.clone()
                                                        {
                                                            app.transcode.detail_job_record = app
                                                                .backend
                                                                .get_job(&detail_id)
                                                                .ok()
                                                                .flatten();
                                                        }
                                                        if let Some(err) = last_err {
                                                            if updated_count > 0 {
                                                                app.set_error(format!(
                                                                    "Updated {updated_count} job(s), but encountered an error: {err}"
                                                                ));
                                                            } else {
                                                                app.set_error(err);
                                                            }
                                                        } else if updated_count > 0 {
                                                            app.set_status(format!(
                                                                "Approved 4:2:0 pixel-format conversion for {updated_count} job(s)."
                                                            ));
                                                        } else {
                                                            app.set_status(
                                                                "No pixel-format gated jobs needed updating.",
                                                            );
                                                        }
                                                    }
                                                    Err(err) => app.set_error(err),
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    }))
                                    .child(if self.transcode.batch_compat_fixing {
                                        "Converting to 4:2:0…"
                                    } else {
                                        "Convert Gated → 4:2:0"
                                    }),
                            )
                        })
                        .when(self.filter.cached_modern_count > 0, |el| {
                            el.child(
                                div()
                                    .id("btn-triage-skip-hevc")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::warn_soft())
                                    .border_1()
                                    .border_color(Palette::warn())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::warn())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filter.codec_filter = CodecFilter::NonModern;
                                        this.transcode.enc_actions_menu_open = false;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(format!(
                                        "Remove {} HEVC/AV1",
                                        format_thousands(self.filter.cached_modern_count)
                                    )),
                            )
                        })
                        .when(self.filter.sort_by != SortBy::Order, |el| {
                            el.child(
                                div()
                                    .id("btn-reset-col-sort")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filter.sort_by = SortBy::Order;
                                        this.transcode.enc_actions_menu_open = false;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(IconName::RotateCcw, 11.5, Palette::muted()))
                                    .child("Reset Sort"),
                            )
                        })
                        .child(
                            div()
                                .id("btn-reload-ffprobe-tab")
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::text())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.reloading_ffprobe_tab {
                                        return;
                                    }
                                    let qid = this.active_queue_id();
                                    if qid.is_empty() {
                                        return;
                                    }
                                    this.transcode.enc_actions_menu_open = false;
                                    this.reloading_ffprobe_tab = true;
                                    this.status_message =
                                        Some("Reloading ffprobe metadata for tab…".to_string());
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    cx.spawn(async move |this, cx| {
                                        let qid_bg = qid.clone();
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                let counts =
                                                    backend.reload_ffprobe_for_tab(&qid_bg)?;
                                                let meta = backend.ui_meta_snapshot()?;
                                                let rows = backend.load_tab_rows(&qid_bg)?;
                                                Ok::<_, String>((counts, meta, rows))
                                            })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            app.reloading_ffprobe_tab = false;
                                            app.record_bg_task_run("probing");
                                            match res {
                                                Ok(((ok, fail), meta, rows)) => {
                                                    app.transcode.active_progress =
                                                        meta.active_progress.clone();
                                                    app.meta = Some(meta);
                                                    app.tab_rows_cache
                                                        .insert(qid.clone(), Arc::new(rows));
                                                    app.last_from_cache = false;
                                                    app.rebuild_filtered_cache();
                                                    app.ensure_posters_warmed_for_active_tab(cx);
                                                    app.status_message = Some(format!(
                                                        "Reloaded ffprobe metadata: {} updated{}.",
                                                        format_thousands(ok),
                                                        if fail > 0 {
                                                            format!(", {fail} failed")
                                                        } else {
                                                            String::new()
                                                        }
                                                    ));
                                                }
                                                Err(err) => app.status_message = Some(err),
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }))
                                .child(lucide_icon(
                                    IconName::RotateCcw,
                                    11.5,
                                    Palette::accent_text(),
                                ))
                                .child(if self.reloading_ffprobe_tab {
                                    "Reloading ffprobe…"
                                } else {
                                    "Reload ffprobe data"
                                }),
                        )
                        .child(
                            div()
                                .id("btn-retry-failed-tab")
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::text())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let ids: Vec<String> = this
                                        .active_rows()
                                        .map(|rows| {
                                            rows.iter()
                                                .filter(|j| {
                                                    matches!(
                                                        j.status,
                                                        JobStatus::Failed
                                                            | JobStatus::Interrupted
                                                            | JobStatus::NeedsAttention
                                                            | JobStatus::Canceled
                                                    )
                                                })
                                                .map(|j| j.id.clone())
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    this.transcode.enc_actions_menu_open = false;
                                    if ids.is_empty() {
                                        this.set_status(
                                            "No failed/attention jobs to retry in this tab.",
                                        );
                                    } else {
                                        match this.backend.retry_jobs(&ids) {
                                            Ok(n) => {
                                                this.set_status(format!("Retried {n} job(s)."));
                                                this.reload_meta_only(cx);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(lucide_icon(
                                    IconName::RefreshCw,
                                    11.5,
                                    Palette::accent_text(),
                                ))
                                .child("Retry Failed"),
                        )
                        .when(sel_count > 0, |el| {
                            el.child(
                                div()
                                    .id("btn-dequeue-sel")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ids: Vec<String> =
                                            this.selected_ids.iter().cloned().collect();
                                        this.transcode.enc_actions_menu_open = false;
                                        match this.backend.dequeue_jobs(&ids) {
                                            Ok(n) => {
                                                this.set_status(format!(
                                                    "Moved {n} job(s) back to Listed."
                                                ));
                                                let qid = this.active_queue_id();
                                                this.reload_meta_only(cx);
                                                this.ensure_tab_rows_loaded(&qid, true, cx);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Dequeue Checked"),
                            )
                            .child(
                                div()
                                    .id("btn-review-outputs")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::accent_soft())
                                    .border_1()
                                    .border_color(Palette::accent_border())
                                    .text_xs()
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transcode.enc_actions_menu_open = false;
                                        let ids: Vec<String> =
                                            this.selected_ids.iter().cloned().collect();
                                        this.open_batch_resolve_modal(ids, cx);
                                        cx.notify();
                                    }))
                                    .child("Review / Publish Outputs…"),
                            )
                            .child(
                                div()
                                    .id("btn-remove-pending-sel")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::danger_soft())
                                    .border_1()
                                    .border_color(Palette::danger())
                                    .text_xs()
                                    .text_color(Palette::danger())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ids: Vec<String> =
                                            this.selected_ids.iter().cloned().collect();
                                        this.transcode.enc_actions_menu_open = false;
                                        match this.backend.remove_pending_jobs(&ids) {
                                            Ok(n) => {
                                                for id in &ids {
                                                    this.selected_ids.remove(id);
                                                }
                                                this.persist_selected_ids();
                                                this.set_status(format!(
                                                    "Removed {n} item(s) from tab."
                                                ));
                                                let qid = this.active_queue_id();
                                                this.reload_meta_only(cx);
                                                this.ensure_tab_rows_loaded(&qid, true, cx);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Remove Checked"),
                            )
                        }),
                )
            })
            .when(self.filter.filters_drawer_open, |el| {
                el.child(self.render_filters_drawer(cx))
            })
    }
}
