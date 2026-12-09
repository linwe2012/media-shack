use super::helpers::*;
use super::TelemetryChartMetric;
use crate::models::{CleanupOutcome, JobProgressEvent, JobRecord, JobStatus, QueueTab};
use crate::ui::app_shell::{format_bytes_pub, MediaShackApp};
use crate::ui::theme::Palette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    #[allow(dead_code)]
    pub(in crate::ui) fn render_dual_progress_card(
        &self,
        tab: Option<&QueueTab>,
        all_queued: &[JobRecord],
        prog: Option<&JobProgressEvent>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let done_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Completed | JobStatus::BelowSavingsTarget
                )
            })
            .collect();
        let completed_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| j.status == JobStatus::Completed)
            .collect();
        let waiting_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Queued | JobStatus::Ready | JobStatus::Probing
                )
            })
            .collect();
        let failed_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| j.status == JobStatus::Failed)
            .collect();
        let warn_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Interrupted | JobStatus::NeedsAttention | JobStatus::Canceled
                )
            })
            .collect();

        let active_job = prog
            .and_then(|p| all_queued.iter().find(|j| j.id == p.job_id))
            .or_else(|| {
                all_queued.iter().find(|j| {
                    matches!(
                        j.status,
                        JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                    )
                })
            });
        let live_prog = active_job.and_then(|aj| prog.filter(|p| p.job_id == aj.id));

        let (cur_pct, cur_title, cur_stat, cur_bar_color) = if let Some(aj) = active_job {
            if matches!(aj.status, JobStatus::Verifying | JobStatus::Publishing) {
                (
                    99.0f64,
                    format!("{} ({})", job_file_name(aj), status_label_str(aj.status)),
                    "99%".to_string(),
                    Palette::accent(),
                )
            } else {
                let dur = live_prog
                    .and_then(|p| p.duration_secs)
                    .or_else(|| aj.probe.as_ref().and_then(|pr| pr.format.duration_secs))
                    .unwrap_or(0.0);
                let out_t = live_prog.map(|p| p.out_time_secs).unwrap_or(0.0);
                let pct = if dur > 0.0 {
                    ((out_t / dur) * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                let mut parts = vec![format!("{pct:.1}%")];
                if let Some(sp) = live_prog.and_then(|p| p.speed) {
                    parts.push(format!("{sp:.2}x"));
                }
                if let Some(eta) = live_prog.and_then(|p| p.eta_secs) {
                    parts.push(format!("ETA {}", fmt_dur(eta)));
                }
                (
                    pct,
                    job_file_name(aj).to_string(),
                    parts.join(" · "),
                    Palette::accent(),
                )
            }
        } else if let Some(first_w) = waiting_jobs.first() {
            let prefix = if tab.is_some_and(|t| t.is_paused) {
                "Paused · Next"
            } else {
                "Next"
            };
            (
                0.0,
                format!("{prefix}: {}", job_file_name(first_w)),
                "Waiting".to_string(),
                Palette::accent(),
            )
        } else if !failed_jobs.is_empty() {
            let title = if !warn_jobs.is_empty() {
                format!(
                    "Finished ({} failed, {} need review)",
                    failed_jobs.len(),
                    warn_jobs.len()
                )
            } else {
                format!("Finished ({} failed)", failed_jobs.len())
            };
            (100.0, title, "Failed".to_string(), Palette::danger())
        } else if !warn_jobs.is_empty() {
            (
                100.0,
                format!("Finished ({} need review)", warn_jobs.len()),
                "Review".to_string(),
                Palette::warn(),
            )
        } else {
            (
                100.0,
                "All queued videos finished".to_string(),
                "100%".to_string(),
                Palette::ok(),
            )
        };

        let total_bytes: u64 = all_queued.iter().map(|j| j.input_bytes).sum();
        let done_bytes: u64 = done_jobs.iter().map(|j| j.input_bytes).sum();
        let err_bytes: u64 = failed_jobs.iter().map(|j| j.input_bytes).sum();
        let warn_bytes: u64 = warn_jobs.iter().map(|j| j.input_bytes).sum();
        let active_frac_bytes: f64 = active_job
            .map(|aj| (aj.input_bytes as f64) * (cur_pct / 100.0))
            .unwrap_or(0.0);

        let total_len = all_queued.len().max(1) as f64;
        let tot_ok_pct = if total_bytes > 0 {
            ((done_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0)
        } else {
            ((done_jobs.len() as f64 / total_len) * 100.0).clamp(0.0, 100.0)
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
            ((failed_jobs.len() as f64 / total_len) * 100.0)
                .clamp(0.0, (100.0 - tot_ok_pct).max(0.0))
        };
        let tot_warn_pct = if total_bytes > 0 {
            ((warn_bytes as f64 / total_bytes as f64) * 100.0).clamp(
                0.0,
                (100.0 - tot_ok_pct - tot_active_pct - tot_err_pct).max(0.0),
            )
        } else {
            ((warn_jobs.len() as f64 / total_len) * 100.0)
                .clamp(0.0, (100.0 - tot_ok_pct - tot_err_pct).max(0.0))
        };
        let tot_pct = (tot_ok_pct + tot_active_pct).min(100.0);
        let tot_title = format!(
            "{} / {} videos · {} / {}",
            done_jobs.len(),
            all_queued.len(),
            format_bytes_pub(done_bytes.saturating_add(active_frac_bytes.round() as u64)),
            format_bytes_pub(total_bytes)
        );

        let mut summary_text = String::new();
        if !completed_jobs.is_empty() {
            let sum_in: u64 = completed_jobs.iter().map(|j| j.input_bytes).sum();
            let sum_out: u64 = completed_jobs
                .iter()
                .map(|j| j.output_bytes.unwrap_or(0))
                .sum();
            if sum_in > 0 && sum_out > 0 {
                let delta = sum_in as i128 - sum_out as i128;
                let pct_saved = ((delta as f64 / sum_in as f64) * 100.0).round() as i64;
                let delta_lbl = if delta >= 0 {
                    format!(
                        "{pct_saved}% smaller · {} saved",
                        format_bytes_pub(delta as u64)
                    )
                } else {
                    format!(
                        "+{}% larger · +{}",
                        -pct_saved,
                        format_bytes_pub((-delta) as u64)
                    )
                };
                let kept_count = completed_jobs
                    .iter()
                    .filter(|j| j.cleanup_outcome != CleanupOutcome::Trashed)
                    .count();
                summary_text = format!(
                    "{} → {} ({delta_lbl}) · {kept_count} kept",
                    format_bytes_pub(sum_in),
                    format_bytes_pub(sum_out)
                );
            }
        }

        let heading = if active_job.is_some() {
            "Encoding Queue Active"
        } else if !completed_jobs.is_empty() {
            "Queue Progress"
        } else {
            "Queue Ready"
        };
        let first_completed_dest = completed_jobs.first().map(|j| j.destination_path.clone());
        let has_completed = !completed_jobs.is_empty();
        let show_current_bar = active_job.is_none();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(12.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(heading),
                            )
                            .when(!summary_text.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(summary_text),
                                )
                            }),
                    )
                    .when(has_completed, |d| {
                        let dest_show = first_completed_dest.clone();
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when_some(dest_show, |b, path| {
                                    b.child(
                                        div()
                                            .id("qp-dual-show-out")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Err(e) = this.backend.reveal_output(&path) {
                                                    this.set_error(e);
                                                    cx.notify();
                                                }
                                            }))
                                            .child("Show Output"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("qp-dual-review-orig")
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_fg())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_batch_resolve_modal(Vec::new(), cx);
                                        }))
                                        .child("Manage Files…"),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(14.0))
                    .w_full()
                    .when(show_current_bar, |el| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .text_xs()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::text())
                                                        .flex_shrink_0()
                                                        .child("Current Video:"),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(Palette::text())
                                                        .truncate()
                                                        .child(cur_title),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::muted())
                                                .child(cur_stat),
                                        ),
                                )
                                .child(
                                    div()
                                        .h(px(6.0))
                                        .w_full()
                                        .rounded_full()
                                        .bg(Palette::canvas())
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative((cur_pct / 100.0) as f32))
                                                .rounded_full()
                                                .bg(cur_bar_color),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .flex_shrink_0()
                                                    .child("Total Progress:"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(tot_title),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child(format!("{tot_pct:.1}%")),
                                    ),
                            )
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
                                    .h(px(6.0))
                                    .w_full()
                                    .rounded_full()
                                    .bg(Palette::canvas())
                                    .overflow_hidden()
                                    .children(tot_segs.into_iter().enumerate().map(
                                        |(idx, (pct, col))| {
                                            div()
                                                .h_full()
                                                .w(relative((pct / 100.0) as f32))
                                                .bg(col)
                                                .when(idx == 0, |d| d.rounded_l_full())
                                                .when(idx + 1 == seg_len, |d| d.rounded_r_full())
                                        },
                                    ))
                            }),
                    ),
            )
    }

    pub(in crate::ui) fn render_live_telemetry_card(
        &self,
        running_jobs: &[JobRecord],
        prog: Option<&JobProgressEvent>,
        all_queued: &[JobRecord],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let job = self
            .queue_ui
            .telemetry_selected_job_id
            .as_deref()
            .and_then(|sel| running_jobs.iter().find(|j| j.id == sel))
            .unwrap_or(&running_jobs[0]);
        let p = self
            .transcode.active_progresses
            .get(&job.id)
            .or_else(|| prog.filter(|ev| ev.job_id == job.id));
        let dur = p
            .and_then(|ev| ev.duration_secs)
            .or_else(|| job.probe.as_ref().and_then(|pr| pr.format.duration_secs))
            .unwrap_or(0.0);
        let out_time = p.map(|ev| ev.out_time_secs).unwrap_or(0.0);
        let pct = if dur > 0.0 {
            ((out_time / dur) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let bytes_out = p.map(|ev| ev.bytes_written).unwrap_or(0);
        let ratio = p.and_then(|ev| ev.est_final_ratio).filter(|r| *r > 0.0);
        let est_size_pct = ratio.map(|r| 100.0 / r);
        let saved_pct = ratio.map(|r| ((1.0 - (1.0 / r)) * 100.0).round() as i64);
        let est_final_bytes = ratio
            .filter(|_| job.input_bytes > 0)
            .map(|r| (job.input_bytes as f64 / r).round() as u64);
        let out_mbps = if out_time > 0.5 && bytes_out > 0 {
            Some(((bytes_out as f64 * 8.0) / out_time) / 1_000_000.0)
        } else {
            None
        };

        let pts = &self.queue_ui.live_speed_history;
        let speeds: Vec<f64> = pts.iter().map(|s| s.speed).filter(|v| *v > 0.0).collect();
        let cur_speed = p
            .and_then(|ev| ev.speed)
            .filter(|s| *s > 0.0)
            .or_else(|| speeds.last().copied());
        let avg_speed = if !speeds.is_empty() {
            Some(speeds.iter().sum::<f64>() / speeds.len() as f64)
        } else {
            cur_speed
        };
        let peak_speed = speeds.iter().copied().reduce(f64::max).or(cur_speed);

        let ratio_is_larger = est_size_pct.is_some_and(|v| v > 100.0);
        let ratio_main = est_size_pct
            .map(|v| format!("{v:.1}%"))
            .unwrap_or_else(|| "Estimating…".to_string());
        let ratio_sub = if let Some(est_b) = est_final_bytes {
            let delta = saved_pct
                .map(|s| {
                    if s >= 0 {
                        format!("{s}% smaller")
                    } else {
                        format!("+{}% larger", -s)
                    }
                })
                .unwrap_or_default();
            let early = if dur > 0.0 && out_time / dur < 0.10 {
                " (early)"
            } else {
                ""
            };
            format!("{delta} · Est. {}{early}", format_bytes_pub(est_b))
        } else if out_time > 0.0 {
            "Waiting for ≥2s output data".to_string()
        } else {
            format!("Original: 100% ({})", format_bytes_pub(job.input_bytes))
        };

        let out_main = if bytes_out > 0 {
            format_bytes_pub(bytes_out)
        } else {
            "0 B".to_string()
        };
        let out_sub = match out_mbps {
            Some(m) => format!(
                "of {} · ~{m:.1} Mbps out",
                format_bytes_pub(job.input_bytes)
            ),
            None => format!("of {}", format_bytes_pub(job.input_bytes)),
        };

        let speed_main = cur_speed
            .map(|s| format!("{s:.2}x"))
            .unwrap_or_else(|| "—".to_string());
        let mut speed_sub_parts = Vec::new();
        if let Some(fps) = p.and_then(|ev| ev.fps).filter(|f| *f > 0.0) {
            speed_sub_parts.push(format!("{fps:.1} fps"));
        }
        if let Some(avg) = avg_speed {
            speed_sub_parts.push(format!("Avg {avg:.2}x"));
        }
        if let Some(pk) = peak_speed {
            speed_sub_parts.push(format!("Peak {pk:.2}x"));
        }
        let speed_sub = if speed_sub_parts.is_empty() {
            "Measuring speed…".to_string()
        } else {
            speed_sub_parts.join(" · ")
        };

        let prog_main = format!("{pct:.1}%");
        let prog_sub = format!(
            "{} / {} · ETA {}",
            fmt_dur(out_time),
            if dur > 0.0 {
                fmt_dur(dur)
            } else {
                "—".to_string()
            },
            p.and_then(|ev| ev.eta_secs)
                .map(fmt_dur)
                .unwrap_or_else(|| "—".to_string())
        );
        let elapsed_text = format!(
            "Elapsed {}",
            p.map(|ev| fmt_dur(ev.elapsed_secs))
                .unwrap_or_else(|| "—".to_string())
        );

        let details_expanded = self.queue_ui.telemetry_details_expanded;
        let expanded = self.queue_ui.telemetry_expanded;
        let metric = self.queue_ui.telemetry_metric;
        let extra_running = running_jobs.len().saturating_sub(1);
        let selected_job_id = job.id.clone();

        let mut one_line_parts: Vec<String> = vec![prog_main.clone()];
        if speed_main != "—" {
            one_line_parts.push(speed_main.clone());
        }
        if let Some(eta) = p.and_then(|ev| ev.eta_secs).filter(|&e| e > 0.0) {
            one_line_parts.push(format!("ETA {}", fmt_dur(eta)));
        }
        if ratio_main != "Estimating…" {
            one_line_parts.push(format!("Est. {ratio_main}"));
        }
        let one_line_stats = one_line_parts.join(" · ");

        let running_rows_data: Vec<(String, String, f64, String)> =
            if details_expanded && running_jobs.len() > 1 {
                running_jobs
                    .iter()
                    .map(|rj| {
                        let rp = self.transcode.active_progresses.get(&rj.id);
                        let r_dur = rp
                            .and_then(|ev| ev.duration_secs)
                            .or_else(|| rj.probe.as_ref().and_then(|pr| pr.format.duration_secs))
                            .unwrap_or(0.0);
                        let r_pct =
                            if matches!(rj.status, JobStatus::Verifying | JobStatus::Publishing) {
                                99.0
                            } else if r_dur > 0.0 {
                                rp.map(|ev| ((ev.out_time_secs / r_dur) * 100.0).clamp(0.0, 100.0))
                                    .unwrap_or(0.0)
                            } else {
                                0.0
                            };
                        let mut mparts = vec![format!("{r_pct:.1}%")];
                        if let Some(sp) = rp.and_then(|ev| ev.speed).filter(|&s| s > 0.0) {
                            mparts.push(format!("{sp:.2}x"));
                        }
                        if let Some(eta) = rp.and_then(|ev| ev.eta_secs).filter(|&e| e > 0.0) {
                            mparts.push(format!("ETA {}", fmt_dur(eta)));
                        }
                        (
                            rj.id.clone(),
                            job_file_name(rj).to_string(),
                            r_pct,
                            mparts.join(" · "),
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };

        div()
            .flex()
            .flex_col()
            .gap(if details_expanded { px(8.0) } else { px(0.0) })
            .px(px(10.0))
            .py(if details_expanded { px(10.0) } else { px(6.0) })
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::accent_border())
            // Compact One-Liner Header (always visible; click to expand/collapse details)
            .child(
                div()
                    .id("qp-tel-oneliner")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_ui.telemetry_details_expanded =
                            !this.queue_ui.telemetry_details_expanded;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(7.0))
                                    .py(px(1.5))
                                    .rounded_full()
                                    .bg(Palette::accent_soft())
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child(status_label_str(job.status)),
                            )
                            .child(
                                div()
                                    .max_w(px(220.0))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(job_file_name(job).to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(one_line_stats),
                            )
                            .when(extra_running > 0, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded_full()
                                        .bg(Palette::accent())
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xffffff))
                                        .child(format!("+{extra_running}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child(elapsed_text),
                            )
                            .child(
                                div()
                                    .id("qp-tel-toggle-details")
                                    .px(px(8.0))
                                    .py(px(2.5))
                                    .rounded(px(6.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .child(if details_expanded {
                                        "Hide ▴"
                                    } else {
                                        "Details ▾"
                                    }),
                            ),
                    ),
            )
            // Expandable Multi-Job Switcher (when 2+ concurrent encodes are running)
            .when(details_expanded && !running_rows_data.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .children(running_rows_data.into_iter().map(
                            |(rj_id, rj_name, rj_pct, rj_meta)| {
                                let is_sel = rj_id == selected_job_id;
                                let pick_id = rj_id.clone();
                                div()
                                    .id(SharedString::from(format!("qp-tel-pick-{rj_id}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .px(px(8.0))
                                    .py(px(4.5))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(if is_sel {
                                        Palette::accent_soft()
                                    } else {
                                        Palette::surface_elevated()
                                    })
                                    .border_1()
                                    .border_color(if is_sel {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    })
                                    .hover(|s| s.border_color(Palette::border_strong()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.queue_ui.telemetry_selected_job_id =
                                            Some(pick_id.clone());
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(rj_name),
                                    )
                                    .child(
                                        div()
                                            .w(px(72.0))
                                            .h(px(4.0))
                                            .rounded_full()
                                            .bg(Palette::canvas())
                                            .overflow_hidden()
                                            .flex_shrink_0()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(
                                                        (rj_pct / 100.0).clamp(0.03, 1.0) as f32
                                                    ))
                                                    .rounded_full()
                                                    .bg(Palette::accent()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .child(rj_meta),
                                    )
                            },
                        )),
                )
            })
            // 4 KPI Cards (shown only when Details expanded)
            .when(details_expanded, |el| {
                el.child(
                    div()
                        .flex()
                        .items_stretch()
                        .gap(px(8.0))
                        .when(running_jobs.len() <= 1, |d| {
                            d.pt(px(8.0)).border_t_1().border_color(Palette::border())
                        })
                        .child(
                            div()
                                .id("qp-tel-kpi-ratio")
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(if expanded && metric == TelemetryChartMetric::Ratio {
                                    Palette::accent_soft()
                                } else {
                                    Palette::surface_elevated()
                                })
                                .border_1()
                                .border_color(
                                    if expanded && metric == TelemetryChartMetric::Ratio {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.queue_ui.telemetry_expanded
                                        && this.queue_ui.telemetry_metric
                                            == TelemetryChartMetric::Ratio
                                    {
                                        this.queue_ui.telemetry_expanded = false;
                                    } else {
                                        this.queue_ui.telemetry_metric =
                                            TelemetryChartMetric::Ratio;
                                        this.queue_ui.telemetry_expanded = true;
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child("Est. Output Size"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if ratio_is_larger {
                                            Palette::warn()
                                        } else {
                                            Palette::text()
                                        })
                                        .child(ratio_main),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(if ratio_is_larger {
                                            Palette::warn()
                                        } else {
                                            Palette::muted()
                                        })
                                        .truncate()
                                        .child(ratio_sub),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child("Current Output Size"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Palette::text())
                                        .child(out_main),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(out_sub),
                                ),
                        )
                        .child(
                            div()
                                .id("qp-tel-kpi-speed")
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(if expanded && metric == TelemetryChartMetric::Speed {
                                    Palette::accent_soft()
                                } else {
                                    Palette::surface_elevated()
                                })
                                .border_1()
                                .border_color(
                                    if expanded && metric == TelemetryChartMetric::Speed {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.queue_ui.telemetry_expanded
                                        && this.queue_ui.telemetry_metric
                                            == TelemetryChartMetric::Speed
                                    {
                                        this.queue_ui.telemetry_expanded = false;
                                    } else {
                                        this.queue_ui.telemetry_metric =
                                            TelemetryChartMetric::Speed;
                                        this.queue_ui.telemetry_expanded = true;
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child("Encode Speed"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Palette::text())
                                        .child(speed_main),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(speed_sub),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child("Progress & ETA"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Palette::text())
                                        .child(prog_main),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(prog_sub),
                                ),
                        ),
                )
            })
            .when(details_expanded, |el| {
                el.child(
                    div().flex().justify_end().child(
                        div()
                            .id("qp-tel-toggle-chart")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .text_xs()
                            .text_color(Palette::text())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.queue_ui.telemetry_expanded =
                                    !this.queue_ui.telemetry_expanded;
                                cx.notify();
                            }))
                            .child(if expanded {
                                "Hide Chart ▴"
                            } else {
                                "Live Chart ▾"
                            }),
                    ),
                )
            })
            // Expandable Chart Panel (when Details + Live Chart expanded)
            .when(details_expanded && expanded, |el| {
                el.child(self.render_telemetry_chart_panel(
                    job,
                    metric,
                    ratio,
                    cur_speed,
                    est_size_pct,
                    all_queued,
                    cx,
                ))
            })
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui) fn render_telemetry_chart_panel(
        &self,
        active_job: &JobRecord,
        metric: TelemetryChartMetric,
        cur_ratio: Option<f64>,
        cur_speed: Option<f64>,
        cur_size_pct: Option<f64>,
        all_queued: &[JobRecord],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pts = self.queue_ui.live_speed_history.clone();
        let (title, legend) = match metric {
            TelemetryChartMetric::Speed => {
                let s_lbl = cur_speed
                    .map(|v| format!("Now {v:.2}x · 1.0x realtime ref"))
                    .unwrap_or_else(|| "1.0x realtime ref".to_string());
                ("Encode Speed Over Time", s_lbl)
            }
            TelemetryChartMetric::Ratio => {
                let vals: Vec<f64> = pts
                    .iter()
                    .filter_map(|p| p.est_final_ratio.filter(|r| *r > 0.0).map(|r| 100.0 / r))
                    .collect();
                let avg = if !vals.is_empty() {
                    Some(vals.iter().sum::<f64>() / vals.len() as f64)
                } else {
                    cur_size_pct
                };
                let min_v = vals.iter().copied().reduce(f64::min).or(cur_size_pct);
                let l = format!(
                    "Now {} · Avg {} · Min {}",
                    cur_size_pct
                        .map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".to_string()),
                    avg.map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".to_string()),
                    min_v
                        .map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".to_string())
                );
                ("Est. Output Size (% of Original) Over Time", l)
            }
            TelemetryChartMetric::Compare => {
                let l = format!(
                    "Speed {}  ·  Est. Size {}",
                    cur_speed
                        .map(|v| format!("{v:.2}x"))
                        .unwrap_or_else(|| "—".to_string()),
                    cur_size_pct
                        .map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".to_string())
                );
                ("Speed vs. Est. Output Size (%)", l)
            }
        };

        let metric_tabs = [
            (TelemetryChartMetric::Speed, "Speed"),
            (TelemetryChartMetric::Ratio, "Est. Size % + Files"),
            (TelemetryChartMetric::Compare, "Speed vs Size %"),
        ];

        // Prepare per-file compression distribution rows for Ratio tab
        let mut dist_rows: Vec<(String, f64, bool)> = Vec::new();
        if metric == TelemetryChartMetric::Ratio {
            for j in all_queued {
                if j.id == active_job.id {
                    if let Some(r) = cur_ratio.filter(|r| *r > 0.0) {
                        dist_rows.push((format!("{} (live)", job_file_name(j)), 100.0 / r, true));
                    }
                } else if j.status == JobStatus::Completed {
                    let out = known_output_bytes(j);
                    if out > 0 && j.input_bytes > 0 {
                        dist_rows.push((
                            job_file_name(j).to_string(),
                            (out as f64 / j.input_bytes as f64) * 100.0,
                            false,
                        ));
                    }
                }
            }
        }

        let series_a: Vec<(f64, f64)> = match metric {
            TelemetryChartMetric::Speed | TelemetryChartMetric::Compare => pts
                .iter()
                .filter(|p| p.speed > 0.0)
                .map(|p| (p.elapsed_secs, p.speed))
                .collect(),
            TelemetryChartMetric::Ratio => pts
                .iter()
                .filter_map(|p| {
                    p.est_final_ratio
                        .filter(|r| *r > 0.0)
                        .map(|r| (p.elapsed_secs, 100.0 / r))
                })
                .collect(),
        };
        let series_b: Vec<(f64, f64)> = if metric == TelemetryChartMetric::Compare {
            pts.iter()
                .filter_map(|p| {
                    p.est_final_ratio
                        .filter(|r| *r > 0.0)
                        .map(|r| (p.elapsed_secs, 100.0 / r))
                })
                .collect()
        } else {
            Vec::new()
        };

        let ref_val: Option<f64> = match metric {
            TelemetryChartMetric::Speed => Some(1.0),
            TelemetryChartMetric::Ratio => Some(100.0),
            TelemetryChartMetric::Compare => None,
        };
        let stroke_a = if metric == TelemetryChartMetric::Ratio {
            Palette::ok()
        } else {
            Palette::accent()
        };
        let stroke_b = Palette::ok();
        let grid_color = Palette::border();
        let ref_color = Palette::muted();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(9.0))
            .bg(Palette::surface_elevated())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .p(px(2.0))
                                    .rounded(px(6.0))
                                    .bg(Palette::seg_track())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .children(metric_tabs.into_iter().map(|(m, lbl)| {
                                        let on = metric == m;
                                        div()
                                            .id(SharedString::from(format!("qp-tel-m-{lbl}")))
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(4.5))
                                            .cursor_pointer()
                                            .text_size(px(10.5))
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
                                                this.queue_ui.telemetry_metric = m;
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(Palette::muted())
                            .child(legend),
                    ),
            )
            // Line chart canvas (or collecting placeholder)
            .child(if series_a.len() < 2 {
                div()
                    .h(px(72.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(Palette::muted())
                    .child("Collecting live telemetry samples… chart renders once 2+ progress ticks arrive.")
                    .into_any_element()
            } else {
                canvas(
                    move |_bounds, _window, _cx| (),
                    move |bounds, _, window, _cx| {
                        let pad_l = 8.0f32;
                        let pad_r = 8.0f32;
                        let pad_t = 8.0f32;
                        let pad_b = 8.0f32;
                        let w = (f32::from(bounds.size.width) - pad_l - pad_r).max(1.0);
                        let h = (f32::from(bounds.size.height) - pad_t - pad_b).max(1.0);
                        let ox = f32::from(bounds.origin.x) + pad_l;
                        let oy = f32::from(bounds.origin.y) + pad_t;

                        let min_t = series_a.first().map(|p| p.0).unwrap_or(0.0);
                        let max_t = series_a
                            .last()
                            .map(|p| p.0)
                            .unwrap_or(min_t + 1.0)
                            .max(min_t + 1.0);

                        let floor_a = if metric == TelemetryChartMetric::Ratio {
                            110.0
                        } else {
                            1.25
                        };
                        let max_a = series_a
                            .iter()
                            .map(|p| p.1)
                            .fold(floor_a, f64::max)
                            * 1.1;

                        // Subtle horizontal gridlines
                        for step in [0.0f32, 0.5, 1.0] {
                            let y = oy + h * step;
                            let mut grid = PathBuilder::stroke(px(1.0));
                            grid.move_to(point(px(ox), px(y)));
                            grid.line_to(point(px(ox + w), px(y)));
                            if let Ok(path) = grid.build() {
                                window.paint_path(path, Hsla::from(grid_color));
                            }
                        }

                        // Reference line (1.0x or 100%)
                        if let Some(rv) = ref_val {
                            if rv <= max_a {
                                let ry = oy + h * (1.0 - (rv / max_a) as f32);
                                let mut rpath = PathBuilder::stroke(px(1.0));
                                rpath.move_to(point(px(ox), px(ry)));
                                rpath.line_to(point(px(ox + w), px(ry)));
                                if let Ok(path) = rpath.build() {
                                    window.paint_path(path, Hsla::from(ref_color).opacity(0.45));
                                }
                            }
                        }

                        // Primary curve
                        let mut pb = PathBuilder::stroke(px(2.0));
                        for (idx, (t, v)) in series_a.iter().enumerate() {
                            let x = ox + w * (((*t - min_t) / (max_t - min_t)) as f32).clamp(0.0, 1.0);
                            let y = oy + h * (1.0 - ((*v / max_a) as f32).clamp(0.0, 1.0));
                            if idx == 0 {
                                pb.move_to(point(px(x), px(y)));
                            } else {
                                pb.line_to(point(px(x), px(y)));
                            }
                        }
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, Hsla::from(stroke_a));
                        }

                        // Secondary curve for Speed vs Size %
                        if series_b.len() >= 2 {
                            let max_b = series_b
                                .iter()
                                .map(|p| p.1)
                                .fold(110.0, f64::max)
                                * 1.1;
                            let mut pb2 = PathBuilder::stroke(px(1.8));
                            for (idx, (t, v)) in series_b.iter().enumerate() {
                                let x = ox
                                    + w * (((*t - min_t) / (max_t - min_t)) as f32).clamp(0.0, 1.0);
                                let y = oy + h * (1.0 - ((*v / max_b) as f32).clamp(0.0, 1.0));
                                if idx == 0 {
                                    pb2.move_to(point(px(x), px(y)));
                                } else {
                                    pb2.line_to(point(px(x), px(y)));
                                }
                            }
                            if let Ok(path) = pb2.build() {
                                window.paint_path(path, Hsla::from(stroke_b));
                            }
                        }
                    },
                )
                .w_full()
                .h(px(110.0))
                .into_any_element()
            })
            // Per-file compression distribution bars (Ratio mode)
            .when(metric == TelemetryChartMetric::Ratio && !dist_rows.is_empty(), |el| {
                el.child(
                    div()
                        .id("qp-tel-dist-scroll")
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .max_h(px(120.0))
                        .overflow_y_scroll()
                        .children(dist_rows.into_iter().map(|(name, pct_of_orig, is_live)| {
                            let frac = (pct_of_orig / 120.0).clamp(0.03, 1.0) as f32;
                            let bar_col = if pct_of_orig > 100.0 {
                                Palette::warn()
                            } else if is_live {
                                Palette::accent()
                            } else {
                                Palette::ok()
                            };
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(10.5))
                                .child(
                                    div()
                                        .w(px(180.0))
                                        .flex_shrink_0()
                                        .text_color(if is_live {
                                            Palette::accent_text()
                                        } else {
                                            Palette::text()
                                        })
                                        .truncate()
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(Palette::canvas())
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(frac))
                                                .rounded_full()
                                                .bg(bar_col),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(46.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .text_color(if pct_of_orig > 100.0 {
                                            Palette::warn()
                                        } else {
                                            Palette::muted()
                                        })
                                        .child(format!("{pct_of_orig:.1}%")),
                                )
                        })),
                )
            })
    }
}
