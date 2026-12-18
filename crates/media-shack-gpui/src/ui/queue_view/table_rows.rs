use super::helpers::*;
use super::{QueuePageColWidths, QueuePageVisibleCols, QueueRowDrag};
use crate::models::{CleanupOutcome, JobRecord, JobStatus};
use crate::ui::app_shell::{format_bytes_pub, MediaShackApp, SidebarTab};
use crate::ui::components::{dropdown_menu_surface, lucide_icon};
use crate::ui::job_details::compat_quick_fixes_for_job;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::Arc;

impl MediaShackApp {
    pub(in crate::ui) fn render_col_resize_handle(
        &self,
        col_key: &'static str,
        cur_w: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("qp-col-res-{col_key}")))
            .w(px(6.0))
            .h(px(18.0))
            .flex_shrink_0()
            .cursor_col_resize()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        this.queue_ui.col_widths = QueuePageColWidths::default();
                        this.queue_ui.resizing_col = None;
                        this.persist_queue_page_prefs();
                    } else {
                        this.queue_ui.resizing_col =
                            Some((col_key, f32::from(ev.position.x), cur_w));
                    }
                    cx.notify();
                }),
            )
            .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border_strong()))
    }

    pub(in crate::ui) fn render_queue_table_header(
        &self,
        cols: QueuePageColWidths,
        vis: QueuePageVisibleCols,
        selectable_visible_ids: Arc<Vec<String>>,
        all_vis_checked: bool,
        some_vis_checked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .w_full()
            .h(px(32.0))
            .px(px(10.0))
            .gap(px(6.0))
            .bg(Palette::surface_elevated())
            .border_b_1()
            .border_color(Palette::border())
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(Palette::muted())
            .child(
                div()
                    .w(px(26.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("qp-chk-all")
                            .w(px(16.0))
                            .h(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.5))
                            .cursor_pointer()
                            .border_1()
                            .border_color(if all_vis_checked || some_vis_checked {
                                Palette::accent()
                            } else {
                                Palette::border_strong()
                            })
                            .bg(if all_vis_checked || some_vis_checked {
                                Palette::accent()
                            } else {
                                Palette::surface()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if all_vis_checked || some_vis_checked {
                                    for id in selectable_visible_ids.iter() {
                                        this.transcode.queue_checked_ids.remove(id);
                                    }
                                } else {
                                    for id in selectable_visible_ids.iter() {
                                        this.transcode.queue_checked_ids.insert(id.clone());
                                    }
                                }
                                cx.notify();
                            }))
                            .when(all_vis_checked, |d| {
                                d.child(lucide_icon(IconName::Check, 11.0, Palette::accent_fg()))
                            })
                            .when(some_vis_checked, |d| {
                                d.child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(2.0))
                                        .rounded_full()
                                        .bg(Palette::accent_fg()),
                                )
                            }),
                    ),
            )
            .when(vis.rank, |el| {
                el.child(
                    div()
                        .w(px(cols.rank))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("#")
                        .child(self.render_col_resize_handle("rank", cols.rank, cx)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(cols.video))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("Video")
                    .child(self.render_col_resize_handle("video", cols.video, cx)),
            )
            .when(vis.recipe, |el| {
                el.child(
                    div()
                        .w(px(cols.recipe))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Target Recipe")
                        .child(self.render_col_resize_handle("recipe", cols.recipe, cx)),
                )
            })
            .when(vis.source, |el| {
                el.child(
                    div()
                        .w(px(cols.source))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(4.0))
                        .child("Source")
                        .child(self.render_col_resize_handle("source", cols.source, cx)),
                )
            })
            .when(vis.compression, |el| {
                el.child(
                    div()
                        .w(px(cols.compression))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Compression & Output")
                        .child(self.render_col_resize_handle("compression", cols.compression, cx)),
                )
            })
            .when(vis.bitrate, |el| {
                el.child(
                    div()
                        .w(px(cols.bitrate))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Bitrate Δ")
                        .child(self.render_col_resize_handle("bitrate", cols.bitrate, cx)),
                )
            })
            .when(vis.status, |el| {
                el.child(
                    div()
                        .w(px(cols.status))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Status")
                        .child(self.render_col_resize_handle("status", cols.status, cx)),
                )
            })
            .child(
                div()
                    .w(px(cols.actions))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(4.0))
                    .child("Actions")
                    .child(self.render_col_resize_handle("actions", cols.actions, cx)),
            )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui) fn render_queue_row(
        &self,
        row_i: usize,
        job: JobRecord,
        tab_is_paused: bool,
        cols: QueuePageColWidths,
        vis: QueuePageVisibleCols,
        same_source_count: usize,
        same_source_filter_active: bool,
        duplicate_content_count: usize,
        replaced_sibling: Option<(String, usize)>,
        sel_vis_arc: &Arc<Vec<String>>,
        all_queued_arc: &Arc<Vec<JobRecord>>,
        waiting_ids_arc: &Arc<Vec<String>>,
        waiting_pos_map: &HashMap<String, (usize, usize)>,
        error_group_counts: &HashMap<String, usize>,
        next_up_blocking_tab: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_busy = matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        let is_waiting = matches!(job.status, JobStatus::Ready | JobStatus::Queued);
        let is_stoppable = is_busy || is_waiting;
        let is_sel = self.selected_job_id.as_deref() == Some(job.id.as_str());
        let is_highlighted = self.queue_ui.highlighted_job_id.as_deref() == Some(job.id.as_str());
        let is_checked = self.transcode.queue_checked_ids.contains(&job.id);
        let recoverable = is_publish_recoverable(&job);
        let menu_open = self.queue_ui.open_menu_job_id.as_deref() == Some(job.id.as_str());

        let row_prog = self.transcode.active_progresses.get(&job.id).cloned().or_else(|| {
            self.transcode.active_progress
                .as_ref()
                .filter(|p| p.job_id == job.id)
                .cloned()
        });

        let wait_pos = waiting_pos_map.get(&job.id).copied();
        let can_move_up = wait_pos.is_some_and(|(pos, _)| pos > 0);
        let can_move_down = wait_pos.is_some_and(|(pos, total)| pos + 1 < total);

        // Status Icon
        let (st_icon, st_icon_col) = match job.status {
            JobStatus::Completed => (IconName::Check, Palette::ok()),
            JobStatus::Failed | JobStatus::NeedsAttention => (IconName::X, Palette::danger()),
            JobStatus::Probing
            | JobStatus::Encoding
            | JobStatus::Verifying
            | JobStatus::Publishing => (IconName::Activity, Palette::accent_text()),
            JobStatus::Interrupted | JobStatus::Canceled => (IconName::Pause, Palette::warn()),
            _ => (IconName::Clock, Palette::muted()),
        };

        // Bitrate Δ cell
        let (br_main, br_sub, br_col, _) = compute_bitrate_diff_parts(&job, row_prog.as_ref());

        // Compression & Output cell
        let known_out = known_output_bytes(&job);
        let (comp_main, comp_sub, comp_col) = if job.status == JobStatus::Completed && known_out > 0
        {
            let ratio_warn = job.input_bytes > 0 && known_out > job.input_bytes;
            let time_s = fmt_encode_time(job.encode_elapsed_secs);
            let dur = job.probe.as_ref().and_then(|p| p.format.duration_secs);
            let spd_s = match (dur, job.encode_elapsed_secs) {
                (Some(d), Some(e)) if d > 0.0 && e > 0.0 => format!(" ({:.2}x)", d / e),
                _ => String::new(),
            };
            let detail = if !time_s.is_empty() {
                format!("Out {} · {time_s}{spd_s}", format_bytes_pub(known_out))
            } else {
                format!("Out {}", format_bytes_pub(known_out))
            };
            (
                fmt_ratio(job.input_bytes, known_out),
                detail,
                if ratio_warn {
                    Palette::warn()
                } else {
                    Palette::ok()
                },
            )
        } else if let Some(ref p) = row_prog {
            let ratio = p.est_final_ratio.filter(|r| *r > 0.0);
            let saved = ratio.map(|r| ((1.0 - 1.0 / r) * 100.0).round() as i64);
            let est = ratio
                .filter(|_| job.input_bytes > 0)
                .map(|r| (job.input_bytes as f64 / r).round() as u64);
            let lbl = match (ratio, saved) {
                (Some(r), Some(s)) => {
                    let delta = if s >= 0 {
                        format!("{s}% smaller")
                    } else {
                        format!("+{}% larger", -s)
                    };
                    format!("{r:.2}:1 · {delta}")
                }
                _ => "Estimating…".to_string(),
            };
            let est_suffix = est
                .map(|b| format!(" → ~{}", format_bytes_pub(b)))
                .unwrap_or_default();
            let detail = format!(
                "Now {}{est_suffix}",
                if p.bytes_written > 0 {
                    format_bytes_pub(p.bytes_written)
                } else {
                    "0 B".to_string()
                }
            );
            let col = if saved.is_some_and(|s| s < 0) {
                Palette::warn()
            } else {
                Palette::accent_text()
            };
            (lbl, detail, col)
        } else if known_out > 0 {
            let time_s = fmt_encode_time(job.encode_elapsed_secs);
            let dur = job.probe.as_ref().and_then(|p| p.format.duration_secs);
            let spd_s = match (dur, job.encode_elapsed_secs) {
                (Some(d), Some(e)) if d > 0.0 && e > 0.0 => format!(" ({:.2}x)", d / e),
                _ => String::new(),
            };
            let prefix = if job.staged_path.is_some() {
                "Staged"
            } else if matches!(
                job.status,
                JobStatus::Canceled | JobStatus::BelowSavingsTarget
            ) {
                "Est."
            } else {
                "Out"
            };
            let detail = if !time_s.is_empty() {
                format!("{prefix} {} · {time_s}{spd_s}", format_bytes_pub(known_out))
            } else {
                format!("{prefix} {}", format_bytes_pub(known_out))
            };
            (
                fmt_ratio(job.input_bytes, known_out),
                detail,
                Palette::warn(),
            )
        } else if matches!(
            job.status,
            JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        ) {
            ("Starting…".to_string(), String::new(), Palette::muted())
        } else if matches!(
            job.status,
            JobStatus::Canceled
                | JobStatus::Interrupted
                | JobStatus::Failed
                | JobStatus::BelowSavingsTarget
        ) && job.encode_elapsed_secs.is_some_and(|s| s > 0.0)
        {
            let time_s = fmt_encode_time(job.encode_elapsed_secs);
            (
                status_label_str(job.status).to_string(),
                format!("Ran {time_s}"),
                Palette::warn(),
            )
        } else {
            ("—".to_string(), String::new(), Palette::muted())
        };

        let is_suspended = job.status == JobStatus::Encoding
            && self
                .meta
                .as_ref()
                .is_some_and(|m| m.suspended_job_ids.iter().any(|id| id == &job.id));

        // Status cell
        let live_bar: Option<(f32, String)> = if is_suspended {
            None
        } else {
            row_prog.as_ref().map(|p| {
                let dur = p
                    .duration_secs
                    .or_else(|| job.probe.as_ref().and_then(|pr| pr.format.duration_secs))
                    .unwrap_or(1.0)
                    .max(0.1);
                let pct = crate::ui::app_shell::encoding_progress_pct(p.out_time_secs, dur);
                let mut parts = vec![format!("{pct:.1}%")];
                if let Some(sp) = p.speed {
                    parts.push(format!("{sp:.2}x"));
                }
                if let Some(eta) = p.eta_secs {
                    parts.push(format!("ETA {}", fmt_dur(eta)));
                }
                ((pct / 100.0) as f32, parts.join(" · "))
            })
        };

        let waiting_blocker = (is_waiting
            && !tab_is_paused
            && wait_pos.is_some_and(|(pos, _)| pos == 0))
            .then_some(next_up_blocking_tab)
            .flatten();

        let (st_lbl, st_bg, st_fg, st_tooltip): (SharedString, Rgba, Rgba, Option<String>) =
            if job.status == JobStatus::Completed {
                ("Done".into(), Palette::ok_soft(), Palette::ok(), None)
            } else if is_suspended {
                ("Paused".into(), Palette::warn_soft(), Palette::warn(), None)
            } else if is_busy {
                (
                    status_label_str(job.status).into(),
                    Palette::accent_soft(),
                    Palette::accent_text(),
                    None,
                )
            } else if is_waiting {
                if tab_is_paused {
                    ("Paused".into(), Palette::warn_soft(), Palette::warn(), None)
                } else if let Some(blocker) = waiting_blocker {
                    (
                        format!("Waiting · {blocker}").into(),
                        Palette::warn_soft(),
                        Palette::warn(),
                        Some(format!(
                            "Next up — waiting for {blocker} to finish its current file"
                        )),
                    )
                } else {
                    (
                        "In Queue".into(),
                        Palette::neutral_pill_bg(),
                        Palette::neutral_pill_fg(),
                        None,
                    )
                }
            } else if job.status == JobStatus::Failed {
                ("Failed".into(), Palette::danger_soft(), Palette::danger(), None)
            } else if matches!(
                job.status,
                JobStatus::NeedsAttention | JobStatus::Interrupted | JobStatus::BelowSavingsTarget
            ) {
                (
                    status_label_str(job.status).into(),
                    Palette::warn_soft(),
                    Palette::warn(),
                    None,
                )
            } else {
                (
                    status_label_str(job.status).into(),
                    Palette::surface_elevated(),
                    Palette::muted(),
                    None,
                )
            };

        // Row actions & overflow items
        let can_delta_inline = !job.source_path.starts_with("mock://")
            && (job.status == JobStatus::Encoding
                || (job.status == JobStatus::Completed
                    && job.cleanup_outcome != CleanupOutcome::Trashed
                    && !job.destination_path.is_empty()
                    && job.destination_path != job.source_path)
                || (matches!(
                    job.status,
                    JobStatus::Canceled | JobStatus::Interrupted | JobStatus::Failed
                ) && job
                    .staged_path
                    .as_deref()
                    .is_some_and(|p| !p.is_empty())));
        let jid_suspend = job.id.clone();
        let jid_retry_right = job.id.clone();
        let can_replace_orig = self.can_replace_original_now(&job);
        let replacing_original = self.is_replace_in_flight_for_source(&job.source_path);
        let overflow_items = self.build_queue_row_menu_entries(&job, replaced_sibling.as_ref());

        // Error / Status reason subrow data
        let is_missing_source = self
            .queue_ui
            .missing_source_job_ids_by_queue
            .get(&job.queue_id)
            .is_some_and(|ids| ids.contains(&job.id));
        let show_error_subrow = (is_missing_source || matches!(
            job.status,
            JobStatus::Failed
                | JobStatus::NeedsAttention
                | JobStatus::Interrupted
                | JobStatus::BelowSavingsTarget
        ) || (job.status == JobStatus::Canceled
            && job.status_reason.as_deref() != Some("Not selected")))
            && (job.error_message.is_some()
                || job.status_reason.is_some()
                || job.diagnostics.is_some()
                || is_missing_source);
        let error_message_full = if show_error_subrow {
            let is_failure = matches!(job.status, JobStatus::Failed | JobStatus::NeedsAttention);
            let base = if is_missing_source {
                "Source missing from attached folder"
            } else if is_failure {
                job.error_message
                    .as_deref()
                    .or(job.status_reason.as_deref())
                    .unwrap_or("FFmpeg encode failed")
            } else {
                job.status_reason
                    .as_deref()
                    .or(job.error_message.as_deref())
                    .unwrap_or(match job.status {
                        JobStatus::Canceled => "Canceled",
                        JobStatus::BelowSavingsTarget => "Skipped below savings target",
                        JobStatus::Interrupted => "Interrupted before completion",
                        _ => "Stopped",
                    })
            };
            let issue_det = if is_failure {
                job.plan
                    .as_ref()
                    .and_then(|pl| pl.issues.first())
                    .map(|iss| iss.details.as_str())
                    .filter(|d| !d.is_empty() && !base.contains(d))
            } else {
                None
            };
            match issue_det {
                Some(det) => format!("{base} — {det}"),
                None => base.to_string(),
            }
        } else {
            String::new()
        };
        let error_diagnostics_tail: Option<String> = job
            .diagnostics
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                let lines: Vec<&str> = s.lines().collect();
                let start = lines.len().saturating_sub(80);
                lines[start..].join("\n")
            });
        let error_command: Option<String> = job
            .plan
            .as_ref()
            .map(|p| p.printable_command.clone())
            .filter(|c| !c.is_empty());
        let has_log_content = error_diagnostics_tail.is_some() || error_command.is_some();
        let log_open = self.queue_ui.open_log_job_ids.contains(&job.id);
        let same_err_count = if recoverable {
            error_group_counts
                .get(&error_group_key(&job))
                .copied()
                .unwrap_or(0)
        } else {
            0
        };

        let jid_select = job.id.clone();
        let jid_chk = job.id.clone();
        let jid_up = job.id.clone();
        let jid_dn = job.id.clone();
        let jid_delta = job.id.clone();
        let jid_stop = job.id.clone();
        let jid_replace = job.id.clone();
        let jid_replace_name = job_file_name(&job).to_string();
        let jid_replace_dest = std::path::Path::new(&job.destination_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&job.destination_path)
            .to_string();
        let jid_replace_in_bytes = job.input_bytes;
        let jid_replace_out_bytes = job.output_bytes.or(job.staged_bytes).unwrap_or(0);
        let is_larger_than_original = jid_replace_out_bytes > 0
            && jid_replace_in_bytes > 0
            && jid_replace_out_bytes > jid_replace_in_bytes;
        let jid_retry = job.id.clone();
        let jid_retry_tolerant = job.id.clone();
        let can_retry_tolerant =
            job.status == JobStatus::Failed && !recoverable && !job.recipe.tolerant_decode;
        let jid_requeue_btn = job.id.clone();
        let jid_resolve_btn = job.id.clone();
        let jid_menu_toggle = job.id.clone();
        let jid_menu_job = job.clone();
        let jid_log_toggle = job.id.clone();
        let jid_open_staged = job.id.clone();
        let mut compat_fix_btns: Vec<AnyElement> = Vec::new();
        if show_error_subrow
            && job.status == JobStatus::NeedsAttention
            && job.status.is_pending_editable()
        {
            for fix in compat_quick_fixes_for_job(&job) {
                let j_click = job.clone();
                compat_fix_btns.push(
                    div()
                        .id(SharedString::from(format!(
                            "qp-fix-{row_i}-{}",
                            fix.id_suffix()
                        )))
                        .px(px(7.0))
                        .py(px(2.5))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .hover(|s| s.bg(Palette::hover_bg()))
                        .text_size(px(10.5))
                        .text_color(Palette::accent_text())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let effective_recipe = j_click.recipe.clone();
                            this.apply_compat_quick_fix(&j_click, &effective_recipe, fix, cx);
                        }))
                        .child(fix.label())
                        .into_any_element(),
                );
            }
        }
        let err_key_for_same = error_group_key(&job);
        let all_queued_for_same = Arc::clone(all_queued_arc);
        let sel_vis_row = Arc::clone(sel_vis_arc);
        let sel_vis_chk = Arc::clone(sel_vis_arc);
        let wait_ids_up = Arc::clone(waiting_ids_arc);
        let wait_ids_dn = Arc::clone(waiting_ids_arc);
        let wait_ids_drop = Arc::clone(waiting_ids_arc);
        let can_drag = is_waiting && waiting_ids_arc.len() > 1;
        let drag_tab = self.active_queue_id();
        let drag_source_jid = job.id.clone();
        let drag_move_tab = drag_tab.clone();
        let drag_move_jid = job.id.clone();
        let drag_drop_tab = drag_tab.clone();
        let drag_drop_jid = job.id.clone();
        let drag_label = format!("#{} {}", row_i + 1, job_file_name(&job));
        let drop_indicator = self
            .queue_ui
            .drag_drop_target
            .as_ref()
            .filter(|(id, _, _)| id == &job.id)
            .map(|(_, before, _)| *before);
        let jid_rctx = job.id.clone();

        div()
            .id(SharedString::from(format!("qp-row-wrap-{row_i}")))
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .border_b_1()
            .border_color(if is_highlighted {
                Palette::accent()
            } else {
                Palette::border()
            })
            .when(is_highlighted, |el| el.border_t_1().border_l_2())
            .when(can_drag, |el| {
                el.on_drag_move(cx.listener(
                    move |this, ev: &DragMoveEvent<QueueRowDrag>, _, cx| {
                        let (dt, dj) = {
                            let d = ev.drag(cx);
                            (d.tab.clone(), d.job_id.clone())
                        };
                        let mid_y = ev.bounds.origin.y + ev.bounds.size.height * 0.5;
                        this.update_queue_drag_target(
                            &dt,
                            &dj,
                            &drag_move_tab,
                            &drag_move_jid,
                            "row",
                            ev.bounds.contains(&ev.event.position),
                            ev.event.position.y < mid_y,
                            cx,
                        );
                    },
                ))
                .on_drop(cx.listener(move |this, drag: &QueueRowDrag, _, cx| {
                    this.drop_queue_drag_target(
                        &drag.tab,
                        &drag.job_id,
                        &drag_drop_tab,
                        &drag_drop_jid,
                        &wait_ids_drop,
                        cx,
                    );
                }))
            })
            .when(drop_indicator == Some(true), |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .bg(Palette::accent()),
                )
            })
            .when(drop_indicator == Some(false), |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .bg(Palette::accent()),
                )
            })
            // Main Row
            .child(
                div()
                    .id(SharedString::from(format!("qp-row-{row_i}")))
                    .debug_selector(|| format!("queue-context-row-{}", job.id))
                    .flex()
                    .items_center()
                    .w_full()
                    .min_h(px(46.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .gap(px(6.0))
                    .bg(if is_highlighted || is_sel || is_checked {
                        Palette::accent_soft()
                    } else {
                        Palette::surface()
                    })
                    .hover(|s| s.bg(Palette::surface_elevated()))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_queue_job_context_menu(ev.position, jid_rctx.clone(), window, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.queue_ui.open_menu_job_id = None;
                        this.queue_ui.priority_menu_open = false;
                        this.queue_ui.cols_menu_open = false;
                        this.queue_ui.more_menu_open = false;
                        if !is_busy && ev.modifiers().shift {
                            this.toggle_queue_selection_with_shift(
                                &jid_select,
                                true,
                                &sel_vis_row,
                            );
                        }
                        this.selected_job_id = Some(jid_select.clone());
                        if let Some(rows) = this.active_rows() {
                            this.selected_job_index =
                                rows.iter().position(|r| r.id == jid_select);
                        }
                        this.sidebar_tab = SidebarTab::JobDetails;
                        this.sidebar_open = true;
                        this.ensure_detail_job_loaded(&jid_select, cx);
                        this.sync_inline_preview_for_selected(cx);
                        cx.notify();
                    }))
                    // Checkbox
                    .child(
                        div()
                            .w(px(26.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("qp-chk-{row_i}")))
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.5))
                                    .border_1()
                                    .border_color(if is_busy {
                                        Palette::border()
                                    } else if is_checked {
                                        Palette::accent()
                                    } else {
                                        Palette::border_strong()
                                    })
                                    .bg(if is_checked && !is_busy {
                                        Palette::accent()
                                    } else {
                                        Palette::surface()
                                    })
                                    .when(!is_busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, ev: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_queue_selection_with_shift(
                                                    &jid_chk,
                                                    ev.modifiers().shift,
                                                    &sel_vis_chk,
                                                );
                                                cx.notify();
                                            },
                                        ))
                                    })
                                    .when(is_checked && !is_busy, |d| {
                                        d.child(lucide_icon(
                                            IconName::Check,
                                            11.0,
                                            Palette::accent_fg(),
                                        ))
                                    }),
                            ),
                    )
                    // # Rank + Move Up/Down arrows (drag directly on this cell when waiting)
                    .when(vis.rank, |el| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("qp-rank-{row_i}")))
                                .w(px(cols.rank))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .when(can_drag, |d| {
                                    d.cursor(CursorStyle::OpenHand).on_drag(
                                        QueueRowDrag {
                                            tab: drag_tab,
                                            job_id: drag_source_jid,
                                            label: drag_label,
                                        },
                                        QueueRowDrag::preview,
                                    )
                                })
                                .child(
                                    div()
                                        .w(px(22.0))
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(format!("{}", row_i + 1)),
                                )
                                .when(can_move_up, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("qp-up-{row_i}")))
                                            .p(px(2.5))
                                            .rounded(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.reorder_waiting_queue_job(
                                                    &jid_up,
                                                    &wait_ids_up,
                                                    true,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::ArrowUp,
                                                11.0,
                                                Palette::muted(),
                                            )),
                                    )
                                })
                                .when(can_move_down, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("qp-dn-{row_i}")))
                                            .p(px(2.5))
                                            .rounded(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.reorder_waiting_queue_job(
                                                    &jid_dn,
                                                    &wait_ids_dn,
                                                    false,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::ArrowDown,
                                                11.0,
                                                Palette::muted(),
                                            )),
                                    )
                                }),
                        )
                    })
                    // Video (status icon or clickable multi-encode marker + filename + media summary)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .flex_1()
                            .min_w(px(cols.video))
                            .child(if same_source_count > 1 {
                                let src_toggle = job.source_path.trim().to_string();
                                let fg = if same_source_filter_active {
                                    Palette::accent_fg()
                                } else {
                                    st_icon_col
                                };
                                let bg = if same_source_filter_active {
                                    Palette::accent()
                                } else if job.status == JobStatus::Completed {
                                    Palette::ok_soft()
                                } else if matches!(
                                    job.status,
                                    JobStatus::Failed | JobStatus::NeedsAttention
                                ) {
                                    Palette::danger_soft()
                                } else if is_busy {
                                    Palette::accent_soft()
                                } else if matches!(
                                    job.status,
                                    JobStatus::Interrupted | JobStatus::Canceled
                                ) {
                                    Palette::warn_soft()
                                } else {
                                    Palette::surface_elevated()
                                };
                                let bd = if same_source_filter_active {
                                    Palette::accent()
                                } else {
                                    st_icon_col
                                };
                                div()
                                    .id(SharedString::from(format!("qp-same-vid-{row_i}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .h(px(20.0))
                                    .px(px(5.0))
                                    .rounded(px(6.0))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .bg(bg)
                                    .border_1()
                                    .border_color(bd)
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(fg)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let qid = this.active_queue_id();
                                        if !qid.is_empty() && !src_toggle.is_empty() {
                                            if this
                                                .queue_ui
                                                .same_video_filter_by_tab
                                                .get(&qid)
                                                .map(|s| s.as_str())
                                                == Some(src_toggle.as_str())
                                            {
                                                this.queue_ui.same_video_filter_by_tab.remove(&qid);
                                                this.prune_queue_selection_to_visible();
                                            } else {
                                                this.queue_ui
                                                    .same_video_filter_by_tab
                                                    .insert(qid, src_toggle.clone());
                                                this.set_active_queue_page_filter("all");
                                            }
                                            cx.notify();
                                        }
                                    }))
                                    .child(lucide_icon(IconName::Layers, 11.0, fg))
                                    .child(format!("{same_source_count}"))
                                    .into_any_element()
                            } else {
                                lucide_icon(st_icon, 13.0, st_icon_col).into_any_element()
                            })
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
                                            .gap(px(5.0))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(job_file_name(&job).to_string()),
                                            )
                                            .when(duplicate_content_count >= 2, |el| {
                                                el.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(Palette::warn_soft())
                                                        .border_1()
                                                        .border_color(Palette::warn().opacity(0.45))
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(Palette::warn())
                                                        .child(format!("Dup {duplicate_content_count}×")),
                                                )
                                            })
                                            .when(reused_encode_source(&job).is_some(), |el| {
                                                el.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(Palette::accent_soft())
                                                        .border_1()
                                                        .border_color(Palette::accent_border())
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(Palette::accent_text())
                                                        .child("Reused"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(media_summary(&job)),
                                    ),
                            ),
                    )
                    // Target Recipe + Destination
                    .when(vis.recipe, |el| {
                        let jid_recipe = job.id.clone();
                        el.child(
                            div()
                                .id(SharedString::from(format!("qp-rec-{row_i}")))
                                .debug_selector(|| format!("recipe-for-{}", job.id))
                                .w(px(cols.recipe))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .rounded(px(6.0))
                                .px(px(4.0))
                                .py(px(2.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_job_recipe_modal(&jid_recipe, None, window, cx);
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(recipe_summary(&job)),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(format!("→ {}", dest_file_name(&job))),
                                ),
                        )
                    })
                    // Source size
                    .when(vis.source, |el| {
                        el.child(
                            div()
                                .w(px(cols.source))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .justify_end()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(format_bytes_pub(job.input_bytes)),
                        )
                    })
                    // Compression & Output
                    .when(vis.compression, |el| {
                        el.child(
                            div()
                                .w(px(cols.compression))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(comp_col)
                                        .truncate()
                                        .child(comp_main),
                                )
                                .when(!comp_sub.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(comp_sub),
                                    )
                                }),
                        )
                    })
                    // Bitrate Δ
                    .when(vis.bitrate, |el| {
                        el.child(
                            div()
                                .w(px(cols.bitrate))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(br_col)
                                        .truncate()
                                        .child(br_main),
                                )
                                .when(!br_sub.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(br_sub),
                                    )
                                }),
                        )
                    })
                    // Status (inline progress bar while encoding, or badge)
                    .when(vis.status, |el| {
                        el.child(
                            div()
                                .w(px(cols.status))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(if let Some((frac, summary)) = live_bar {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .w_full()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_text())
                                                .truncate()
                                                .child(summary),
                                        )
                                        .child(
                                            div()
                                                .h(px(5.0))
                                                .w_full()
                                                .rounded_full()
                                                .bg(Palette::canvas())
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(relative(frac))
                                                        .rounded_full()
                                                        .bg(Palette::accent()),
                                                ),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .id(SharedString::from(format!("qp-st-{row_i}")))
                                        .max_w_full()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(st_bg)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(st_fg)
                                        .when_some(st_tooltip, |d, tip| {
                                            d.tooltip(crate::ui::app_shell::shell_tooltip(tip))
                                        })
                                        .child(div().truncate().child(st_lbl))
                                        .into_any_element()
                                }),
                        )
                    })
                    // Actions + Overflow menu (aligned 3-track layout)
                    .child(
                        div()
                            .w(px(cols.actions))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(5.0))
                                    // Left action track (fixed 72px)
                                    .child(
                                        div()
                                            .w(px(72.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .when(can_delta_inline, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-delta-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(70.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(rgba(0x00000000))
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(Palette::muted())
                                                        .hover(|s| {
                                                            s.bg(Palette::text().opacity(0.12))
                                                                .text_color(Palette::text())
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.open_preview_compare_for_job(&jid_delta, cx);
                                                        }))
                                                        .child("Delta"),
                                                )
                                            })

                                            .when(job.status == JobStatus::BelowSavingsTarget, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-req-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(64.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_size(px(10.5))
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let qid = this.active_queue_id();
                                                            if !qid.is_empty() {
                                                                this.run_enqueue_with_consent(
                                                                    &qid,
                                                                    std::slice::from_ref(&jid_requeue_btn),
                                                                    None,
                                                                    cx,
                                                                );
                                                            }
                                                        }))
                                                        .child("Re-queue"),
                                                )
                                            })
                                            .when(job.status != JobStatus::Completed && recoverable, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-res-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(64.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::accent())
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::accent_fg())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.open_batch_resolve_modal(
                                                                vec![jid_resolve_btn.clone()],
                                                                cx,
                                                            );
                                                        }))
                                                        .child("Resolve…"),
                                                )
                                            })
                                            .when(
                                                !can_delta_inline
                                                    && job.status != JobStatus::Completed
                                                    && !recoverable
                                                    && matches!(
                                                        job.status,
                                                        JobStatus::Failed
                                                            | JobStatus::Interrupted
                                                            | JobStatus::Canceled
                                                            | JobStatus::NeedsAttention
                                                    ),
                                                |d| {
                                                    d.child(
                                                        div()
                                                            .id(SharedString::from(format!("qp-ret-{row_i}")))
                                                            .flex_shrink_0()
                                                            .w(px(64.0))
                                                            .flex()
                                                            .justify_center()
                                                            .whitespace_nowrap()
                                                            .px(px(6.0))
                                                            .py(px(2.5))
                                                            .rounded(px(5.0))
                                                            .cursor_pointer()
                                                            .bg(Palette::surface_elevated())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .hover(|s| s.bg(Palette::hover_bg()))
                                                            .text_size(px(10.5))
                                                            .text_color(Palette::text())
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                match this.backend.retry_jobs(std::slice::from_ref(&jid_retry)) {
                                                                    Ok(_) => this.reload_active_queue_data(cx),
                                                                    Err(e) => this.set_error(e),
                                                                }
                                                                cx.notify();
                                                            }))
                                                            .child("Retry"),
                                                    )
                                                },
                                            ),
                                    )
                                    // Right action track (fixed 104px so Replace / Replaced #N / Pause+Stop never shift left buttons)
                                    .child(
                                        div()
                                            .w(px(104.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(4.0))
                                            .when(job.status == JobStatus::Encoding, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-susp-{row_i}")))
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(if is_suspended {
                                                            Palette::warn_soft()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .when(is_suspended, |el| {
                                                            el.border_1().border_color(Palette::warn())
                                                        })
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if is_suspended {
                                                            Palette::warn()
                                                        } else {
                                                            Palette::text()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let res = if is_suspended {
                                                                this.backend.resume_job_encode(&jid_suspend)
                                                            } else {
                                                                this.backend.suspend_job_encode(&jid_suspend)
                                                            };
                                                            match res {
                                                                Ok(_) => this.reload_meta_only(cx),
                                                                Err(e) => this.set_error(e),
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(if is_suspended { "Resume" } else { "Pause" }),
                                                )
                                            })
                                            .when(is_stoppable, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-stop-{row_i}")))
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(rgba(0x00000000))
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(Palette::muted())
                                                        .hover(|s| {
                                                            s.bg(Palette::danger_soft())
                                                                .text_color(Palette::danger())
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            if let Err(e) = this.backend.cancel_job_file(&jid_stop) {
                                                                this.set_error(e);
                                                            } else {
                                                                this.reload_active_queue_data(cx);
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child("Stop"),
                                                )
                                            })
                                            .when(
                                                can_delta_inline
                                                    && job.status != JobStatus::Completed
                                                    && !recoverable
                                                    && matches!(
                                                        job.status,
                                                        JobStatus::Failed
                                                            | JobStatus::Interrupted
                                                            | JobStatus::Canceled
                                                            | JobStatus::NeedsAttention
                                                    ),
                                                |d| {
                                                    d.child(
                                                        div()
                                                            .id(SharedString::from(format!("qp-ret-r-{row_i}")))
                                                            .flex_shrink_0()
                                                            .w(px(64.0))
                                                            .flex()
                                                            .justify_center()
                                                            .whitespace_nowrap()
                                                            .px(px(6.0))
                                                            .py(px(2.5))
                                                            .rounded(px(5.0))
                                                            .cursor_pointer()
                                                            .bg(Palette::surface_elevated())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .hover(|s| s.bg(Palette::hover_bg()))
                                                            .text_size(px(10.5))
                                                            .text_color(Palette::text())
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                match this.backend.retry_jobs(std::slice::from_ref(&jid_retry_right)) {
                                                                    Ok(_) => this.reload_active_queue_data(cx),
                                                                    Err(e) => this.set_error(e),
                                                                }
                                                                cx.notify();
                                                            }))
                                                            .child("Retry"),
                                                    )
                                                },
                                            )
                                            .when(job.status == JobStatus::Completed, |d| {
                                                d.child(if let Some((target_id, target_rank)) = replaced_sibling.filter(|_| can_replace_orig) {
                                                    let target_id_click = target_id.clone();
                                                    div()
                                                        .id(SharedString::from(format!("qp-jump-replaced-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(104.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::warn_soft())
                                                        .border_1()
                                                        .border_color(Palette::warn())
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(Palette::warn())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let qid = this.active_queue_id();
                                                            if !qid.is_empty() {
                                                                this.queue_ui.filter_by_tab.insert(qid, "all");
                                                            }
                                                            this.selected_job_id = Some(target_id_click.clone());
                                                            if let Some(rows) = this.active_rows() {
                                                                this.selected_job_index =
                                                                    rows.iter().position(|r| r.id == target_id_click);
                                                            }
                                                            this.sidebar_tab = SidebarTab::JobDetails;
                                                            this.sidebar_open = true;
                                                            this.ensure_detail_job_loaded(&target_id_click, cx);
                                                            this.queue_ui.highlighted_job_id = Some(target_id_click.clone());
                                                            this.queue_ui.highlight_gen = this.queue_ui.highlight_gen.wrapping_add(1);
                                                            let hl_gen = this.queue_ui.highlight_gen;
                                                            if this.reveal_queue_job(&target_id_click).is_none() {
                                                                let fallback_ix = target_rank.saturating_sub(1);
                                                                let item_count = this.queue_ui.virtual_list_state.item_count();
                                                                if fallback_ix < item_count {
                                                                    this.queue_ui.virtual_list_state.scroll_to(ListOffset {
                                                                        item_ix: fallback_ix,
                                                                        offset_in_item: px(0.0),
                                                                    });
                                                                }
                                                            }
                                                            cx.spawn(async move |weak, cx| {
                                                                cx.background_executor()
                                                                    .timer(std::time::Duration::from_millis(2400))
                                                                    .await;
                                                                let _ = weak.update(cx, |app, cx| {
                                                                    if app.queue_ui.highlight_gen == hl_gen {
                                                                        app.queue_ui.highlighted_job_id = None;
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            })
                                                            .detach();
                                                            cx.notify();
                                                        }))
                                                        .child(format!("Replaced #{target_rank} ↗"))
                                                        .into_any_element()
                                                } else if can_replace_orig {
                                                    div()
                                                        .id(SharedString::from(format!("qp-replace-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(104.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(if is_larger_than_original {
                                                            Palette::warn().opacity(0.14)
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .when(is_larger_than_original, |el| {
                                                            el.border_1().border_color(Palette::warn().opacity(0.50))
                                                        })
                                                        .hover(move |s| {
                                                            s.bg(if is_larger_than_original {
                                                                Palette::warn().opacity(0.24)
                                                            } else {
                                                                Palette::hover_bg()
                                                            })
                                                        })
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if is_larger_than_original {
                                                            Palette::warn()
                                                        } else {
                                                            Palette::text()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.request_replace_original_for_job(
                                                                jid_replace.clone(),
                                                                jid_replace_name.clone(),
                                                                jid_replace_dest.clone(),
                                                                jid_replace_in_bytes,
                                                                jid_replace_out_bytes,
                                                                false,
                                                                cx,
                                                            );
                                                        }))
                                                        .child("Replace")
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .id(SharedString::from(format!("qp-replaced-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(104.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .opacity(0.58)
                                                        .text_size(px(10.5))
                                                        .text_color(Palette::muted())
                                                        .child(if replacing_original { "Replacing…" } else { "Replaced" })
                                                        .into_any_element()
                                                })
                                            })
                                            ,
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(26.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .justify_center()
                                    .when(!overflow_items.is_empty(), |d| {
                                d.child(
                                    div()
                                        .relative()
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "qp-menu-btn-{row_i}"
                                                )))
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(if menu_open {
                                                    Palette::accent_soft()
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.queue_ui.priority_menu_open = false;
                                                    this.queue_ui.cols_menu_open = false;
                                                    this.queue_ui.more_menu_open = false;
                                                    if this.queue_ui.open_menu_job_id.as_deref()
                                                        == Some(jid_menu_toggle.as_str())
                                                    {
                                                        this.queue_ui.open_menu_job_id = None;
                                                    } else {
                                                        this.queue_ui.open_menu_job_id =
                                                            Some(jid_menu_toggle.clone());
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("⋯"),
                                        )
                                        .when(menu_open, |m| {
                                            let menu_els = self.render_queue_row_menu_items(
                                                &format!("qp-m-{row_i}"),
                                                &jid_menu_job,
                                                overflow_items,
                                                cx,
                                            );
                                            m.child(
                                                deferred(
                                                    dropdown_menu_surface(260.0)
                                                        .absolute()
                                                        .top(px(24.0))
                                                        .right_0()
                                                        .children(menu_els),
                                                )
                                                .with_priority(3),
                                            )
                                        }),
                                )
                            }),
                            ),
                    ),
            )
            // Inline Error Subrow + Expandable FFmpeg Log Viewer
            .when(show_error_subrow, |el| {
                let err_color = if job.status == JobStatus::Failed {
                    Palette::danger()
                } else if is_missing_source {
                    Palette::muted()
                } else {
                    Palette::warn()
                };
                let copy_err_only = error_message_full.clone();
                let copy_msg = error_message_full.clone();
                let copy_cmd = error_command.clone();
                let copy_diag = error_diagnostics_tail.clone();
                let tolerant_advice = if can_retry_tolerant {
                    media_shack_core::analysis::assess_tolerant_decode_from_logs(
                        job.error_message.as_deref(),
                        job.diagnostics.as_deref(),
                        error_command.as_deref(),
                        job.probe.as_ref().and_then(|p| p.format.duration_secs),
                    )
                } else {
                    None
                };
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(14.0))
                        .py(px(7.0))
                        .bg(Palette::surface_elevated())
                        .border_t_1()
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
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(err_color)
                                        .child(error_message_full),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .children(compat_fix_btns)
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "qp-copy-err-{row_i}"
                                                )))
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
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
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            copy_err_only.clone(),
                                                        ),
                                                    );
                                                    this.set_status(
                                                        "Copied error message to clipboard.",
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(lucide_icon(
                                                    IconName::Copy,
                                                    11.0,
                                                    Palette::muted(),
                                                ))
                                                .child("Copy Error"),
                                        )
                                        .when(has_log_content, |b| {
                                            b.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-log-btn-{row_i}"
                                                    )))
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
                                                        if !this
                                                            .queue_ui
                                                            .open_log_job_ids
                                                            .remove(&jid_log_toggle)
                                                        {
                                                            this.queue_ui
                                                                .open_log_job_ids
                                                                .insert(jid_log_toggle.clone());
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(if log_open {
                                                        "Hide FFmpeg Log"
                                                    } else {
                                                        "FFmpeg Log"
                                                    }),
                                            )
                                        })
                                        .when(can_retry_tolerant, |b| {
                                            let jid_tol = jid_retry_tolerant.clone();
                                            b.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-retry-tol-{row_i}"
                                                    )))
                                                    .px(px(7.0))
                                                    .py(px(2.5))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::accent())
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::accent_fg())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match this.backend.retry_jobs_tolerant(
                                                            std::slice::from_ref(&jid_tol),
                                                        ) {
                                                            Ok(_) => {
                                                                this.transcode.queue_checked_ids.remove(&jid_tol);
                                                                this.set_status("Retrying with tolerant decode (skipping corrupt input frames).");
                                                                this.reload_active_queue_data(cx);
                                                            }
                                                            Err(e) => this.set_error(e),
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("Retry Tolerant"),
                                            )
                                        })
                                        .when(recoverable, |b| {
                                            b.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-open-staged-{row_i}"
                                                    )))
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
                                                        if let Err(e) = this
                                                            .backend
                                                            .reveal_staged_file(&jid_open_staged)
                                                        {
                                                            this.set_error(e);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("Open Staged Folder"),
                                            )
                                            .when(same_err_count > 1, |b2| {
                                                let key = err_key_for_same.clone();
                                                let all_q = Arc::clone(&all_queued_for_same);
                                                b2.child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "qp-res-same-{row_i}"
                                                        )))
                                                        .px(px(7.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::accent())
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::accent_fg())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let ids: Vec<String> = all_q
                                                                    .iter()
                                                                    .filter(|c| {
                                                                        is_publish_recoverable(c)
                                                                            && error_group_key(c)
                                                                                == key
                                                                    })
                                                                    .map(|c| c.id.clone())
                                                                    .collect();
                                                                this.open_batch_resolve_modal(
                                                                    ids, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(format!(
                                                            "Resolve All {same_err_count} Same…"
                                                        )),
                                                )
                                            })
                                        }),
                                ),
                        )
                        .when_some(tolerant_advice, |d, adv| {
                            let (bg_col, border_col, badge_col) = match adv.safety {
                                media_shack_core::analysis::TolerantDecodeSafety::LikelySafe => (
                                    Palette::ok_soft(),
                                    Palette::ok().opacity(0.35),
                                    Palette::ok(),
                                ),
                                media_shack_core::analysis::TolerantDecodeSafety::Caution => (
                                    Palette::warn_soft(),
                                    Palette::warn().opacity(0.35),
                                    Palette::warn(),
                                ),
                                media_shack_core::analysis::TolerantDecodeSafety::UnlikelyToHelp => (
                                    Palette::surface(),
                                    Palette::border(),
                                    Palette::muted(),
                                ),
                            };
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .bg(bg_col)
                                    .border_1()
                                    .border_color(border_col)
                                    .text_size(px(11.0))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(badge_col)
                                            .child(format!("{}:", adv.headline)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(Palette::muted())
                                            .child(adv.reason),
                                    ),
                            )
                        })
                        .when(log_open && has_log_content, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::muted())
                                                    .child("FFmpeg Output (last 80 lines)"),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-copy-log-{row_i}"
                                                    )))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(px(4.0))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::accent_text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut parts = vec![copy_msg.clone()];
                                                        if let Some(ref cmd) = copy_cmd {
                                                            parts.push(format!("Command:\n{cmd}"));
                                                        }
                                                        if let Some(ref diag) = copy_diag {
                                                            parts.push(format!(
                                                                "FFmpeg Log:\n{diag}"
                                                            ));
                                                        }
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                parts.join("\n\n"),
                                                            ),
                                                        );
                                                        this.set_status(
                                                            "Copied FFmpeg log to clipboard.",
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::Copy,
                                                        10.5,
                                                        Palette::accent_text(),
                                                    ))
                                                    .child("Copy Log"),
                                            ),
                                    )
                                    .when_some(error_command, |d2, cmd| {
                                        d2.child(
                                            div()
                                                .p(px(6.0))
                                                .rounded(px(5.0))
                                                .bg(Palette::surface())
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .child(cmd),
                                        )
                                    })
                                    .when_some(error_diagnostics_tail, |d2, diag| {
                                        d2.child(
                                            div()
                                                .id(SharedString::from(format!("qp-diag-scroll-{row_i}")))
                                                .p(px(6.0))
                                                .rounded(px(5.0))
                                                .bg(Palette::surface())
                                                .max_h(px(180.0))
                                                .overflow_y_scroll()
                                                .text_size(px(10.5))
                                                .text_color(Palette::text())
                                                .child(diag),
                                        )
                                    }),
                            )
                        }),
                )
            })
    }
}
