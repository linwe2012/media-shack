use super::helpers::*;
use super::{QueuePageColWidths, QueuePageVisibleCols, QueueRowDrag};
use crate::models::{CleanupOutcome, JobRecord, JobStatus};
use crate::ui::app_shell::{format_bytes_pub, MediaShackApp, SidebarTab};
use crate::ui::components::{dropdown_menu_surface, lucide_icon};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::Arc;

impl MediaShackApp {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui) fn render_grouped_source_block(
        &self,
        group_idx: usize,
        qid: &str,
        source_key: String,
        jobs: Vec<JobRecord>,
        tab_is_paused: bool,
        cols: QueuePageColWidths,
        vis: QueuePageVisibleCols,
        scheduler_rank_by_id: &HashMap<String, usize>,
        replaced_by_source: &HashMap<String, (String, usize)>,
        sel_vis_arc: &Arc<Vec<String>>,
        waiting_ids_arc: &Arc<Vec<String>>,
        waiting_pos_map: &HashMap<String, (usize, usize)>,
        next_up_blocking_tab: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const VARIANT_ROW_H: f32 = 54.0;
        let first = &jobs[0];
        let file_name = job_file_name(first).to_string();
        let media_str = media_summary(first);
        let source_size_str = format_bytes_pub(first.input_bytes);
        let first_rank = scheduler_rank_by_id
            .get(first.id.as_str())
            .copied()
            .unwrap_or(1);
        let group_count = jobs.len();
        let summary = summarize_source_group(&jobs, &self.transcode.queue_checked_ids);
        let is_collapsed = self
            .queue_ui
            .collapsed_source_groups_by_tab
            .get(qid)
            .is_some_and(|set| set.contains(&source_key));

        let qid_toggle = qid.to_string();
        let key_toggle = source_key.clone();
        let qid_compare = qid.to_string();
        let src_compare = first.source_path.trim().to_string();
        let selectable_for_chk = summary.selectable_ids.clone();
        let all_chk = summary.all_checked;
        let some_chk = summary.some_checked;

        if is_collapsed {
            let qid_row_exp = qid_toggle.clone();
            let key_row_exp = key_toggle.clone();
            let qid_btn_exp = qid_toggle.clone();
            let key_btn_exp = key_toggle.clone();
            let first_recipe = recipe_summary(first);
            let recipe_sub = summary
                .best_recipe_label
                .as_ref()
                .map(|r| format!("Best: {r}"))
                .unwrap_or(first_recipe);

            let mut status_lines: Vec<(String, Rgba)> = Vec::new();
            if summary.done_count > 0 {
                status_lines.push((format!("{} done", summary.done_count), Palette::ok()));
            }
            if summary.active_count > 0 {
                status_lines.push((
                    format!("{} active", summary.active_count),
                    Palette::accent_text(),
                ));
            }
            if summary.queued_count > 0 {
                status_lines.push((format!("{} queued", summary.queued_count), Palette::muted()));
            }
            if summary.stopped_count > 0 {
                status_lines.push((format!("{} stopped", summary.stopped_count), Palette::warn()));
            }
            if summary.failed_count > 0 {
                status_lines.push((format!("{} failed", summary.failed_count), Palette::danger()));
            }

            return div()
                .id(SharedString::from(format!("qp-grp-fold-{group_idx}")))
                .flex()
                .items_center()
                .w_full()
                .min_h(px(52.0))
                .px(px(10.0))
                .py(px(7.0))
                .gap(px(6.0))
                .bg(Palette::surface())
                .hover(|s| s.bg(Palette::surface_elevated()))
                .border_b_1()
                .border_color(Palette::border())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let set = this
                        .queue_ui
                        .collapsed_source_groups_by_tab
                        .entry(qid_row_exp.clone())
                        .or_default();
                    set.remove(&key_row_exp);
                    cx.notify();
                }))
                // Group Checkbox
                .child(
                    div()
                        .w(px(26.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("qp-grp-chk-{group_idx}")))
                                .w(px(16.0))
                                .h(px(16.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.5))
                                .border_1()
                                .border_color(if selectable_for_chk.is_empty() {
                                    Palette::border()
                                } else if all_chk || some_chk {
                                    Palette::accent()
                                } else {
                                    Palette::border_strong()
                                })
                                .bg(if (all_chk || some_chk) && !selectable_for_chk.is_empty() {
                                    Palette::accent()
                                } else {
                                    Palette::surface()
                                })
                                .when(!selectable_for_chk.is_empty(), |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if all_chk {
                                                for id in &selectable_for_chk {
                                                    this.transcode.queue_checked_ids.remove(id);
                                                }
                                            } else {
                                                for id in &selectable_for_chk {
                                                    this.transcode.queue_checked_ids.insert(id.clone());
                                                }
                                            }
                                            cx.notify();
                                        },
                                    ))
                                })
                                .when(all_chk, |d| {
                                    d.child(lucide_icon(
                                        IconName::Check,
                                        11.0,
                                        Palette::accent_fg(),
                                    ))
                                })
                                .when(some_chk, |d| {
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
                // Rank
                .when(vis.rank, |el| {
                    el.child(
                        div()
                            .w(px(cols.rank))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child(format!("{first_rank}")),
                    )
                })
                // Video (chevron + filename + count pill + media summary)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .flex_1()
                        .min_w(px(cols.video))
                        .child(
                            div()
                                .w(px(20.0))
                                .h(px(20.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .child(lucide_icon(IconName::ChevronRight, 13.0, Palette::muted())),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(file_name),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.5))
                                                .h(px(19.0))
                                                .px(px(6.0))
                                                .rounded(px(5.5))
                                                .flex_shrink_0()
                                                .bg(Palette::ok_soft())
                                                .border_1()
                                                .border_color(Palette::ok().opacity(0.45))
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(Palette::ok())
                                                .child(lucide_icon(
                                                    IconName::Layers,
                                                    10.5,
                                                    Palette::ok(),
                                                ))
                                                .child(format!("{group_count}")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(media_str),
                                ),
                        ),
                )
                // Target Recipe summary
                .when(vis.recipe, |el| {
                    el.child(
                        div()
                            .w(px(cols.recipe))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(format!("{group_count} variants")),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(recipe_sub),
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
                            .child(source_size_str),
                    )
                })
                // Compression & Output (Best summary)
                .when(vis.compression, |el| {
                    el.child(
                        div()
                            .w(px(cols.compression))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(if let Some(ref ratio_lbl) = summary.best_ratio_label {
                                let out_lbl = summary
                                    .best_output_size
                                    .as_deref()
                                    .map(|s| format!("({s})"))
                                    .unwrap_or_default();
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if summary.best_is_larger {
                                                Palette::warn()
                                            } else {
                                                Palette::ok()
                                            })
                                            .truncate()
                                            .child(format!("Best: {ratio_lbl}")),
                                    )
                                    .when(!out_lbl.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .truncate()
                                                .child(out_lbl),
                                        )
                                    })
                                    .into_any_element()
                            } else if summary.active_count > 0 {
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child("Encoding…")
                                    .into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("—")
                                    .into_any_element()
                            }),
                    )
                })
                // Bitrate Δ (Best summary)
                .when(vis.bitrate, |el| {
                    el.child(
                        div()
                            .w(px(cols.bitrate))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(if let Some((ref br_lbl, ref br_det, br_larger)) = summary.best_bitrate_diff {
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if br_larger {
                                                Palette::warn()
                                            } else {
                                                Palette::ok()
                                            })
                                            .truncate()
                                            .child(br_lbl.clone()),
                                    )
                                    .when(!br_det.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .truncate()
                                                .child(br_det.clone()),
                                        )
                                    })
                                    .into_any_element()
                            } else if summary.active_count > 0 {
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child("Encoding…")
                                    .into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("—")
                                    .into_any_element()
                            }),
                    )
                })
                // Status (stacked per-state counts)
                .when(vis.status, |el| {
                    el.child(
                        div()
                            .w(px(cols.status))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(1.5))
                            .children(status_lines.into_iter().map(|(txt, col)| {
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(col)
                                    .truncate()
                                    .child(txt)
                            })),
                    )
                })
                // Actions
                .child(
                    div()
                        .w(px(cols.actions))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
                        .when(summary.completed_count >= 2, |d| {
                            let cmp_cnt = summary.completed_count;
                            let qid_c = qid_compare.clone();
                            let src_c = src_compare.clone();
                            d.child(
                                div()
                                    .id(SharedString::from(format!("qp-grp-fcmp-{group_idx}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(8.0))
                                    .py(px(3.5))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border_strong())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !qid_c.is_empty() && !src_c.is_empty() {
                                            this.queue_ui
                                                .same_video_filter_by_tab
                                                .insert(qid_c.clone(), src_c.clone());
                                            this.queue_ui.multi_codec_include_decided = true;
                                            this.set_active_queue_page_filter("actionable");
                                            this.set_active_actionable_subfilter("multi_codec");
                                            cx.notify();
                                        }
                                    }))
                                    .child(lucide_icon(IconName::Columns2, 11.5, Palette::ok()))
                                    .child(format!("Compare ({cmp_cnt})")),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("qp-grp-expbtn-{group_idx}")))
                                .px(px(8.0))
                                .py(px(3.5))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .text_size(px(11.0))
                                .text_color(Palette::muted())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let set = this
                                        .queue_ui
                                        .collapsed_source_groups_by_tab
                                        .entry(qid_btn_exp.clone())
                                        .or_default();
                                    set.remove(&key_btn_exp);
                                    cx.notify();
                                }))
                                .child("Expand"),
                        ),
                )
                .into_any_element();
        }

        // Expanded multi-variant group with merged Video and Source cells
        let mut left_slots: Vec<AnyElement> = Vec::with_capacity(group_count);
        let mut recipe_slots: Vec<AnyElement> = Vec::with_capacity(group_count);
        let mut right_slots: Vec<AnyElement> = Vec::with_capacity(group_count);
        let mut open_log_panels: Vec<AnyElement> = Vec::new();

        for (v_idx, job) in jobs.iter().enumerate() {
            let is_last = v_idx + 1 == group_count;
            let row_i = scheduler_rank_by_id
                .get(job.id.as_str())
                .copied()
                .unwrap_or(1)
                .saturating_sub(1);
            let is_busy = matches!(
                job.status,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            );
            let is_waiting = matches!(job.status, JobStatus::Ready | JobStatus::Queued);
            let is_stoppable = is_busy || is_waiting;
            let is_sel = self.selected_job_id.as_deref() == Some(job.id.as_str());
            let is_highlighted = self.queue_ui.highlighted_job_id.as_deref() == Some(job.id.as_str());
            let is_checked = self.transcode.queue_checked_ids.contains(&job.id);
            let is_best = summary.best_job_id.as_deref() == Some(job.id.as_str());
            let recoverable = is_publish_recoverable(job);
            let menu_open = self.queue_ui.open_menu_job_id.as_deref() == Some(job.id.as_str());
            let slot_bg = if is_highlighted || is_sel || is_checked {
                Palette::accent_soft()
            } else {
                Palette::surface()
            };

            let wait_pos = waiting_pos_map.get(&job.id).copied();
            let can_move_up = wait_pos.is_some_and(|(pos, _)| pos > 0);
            let can_move_down = wait_pos.is_some_and(|(pos, total)| pos + 1 < total);

            let jid_chk = job.id.clone();
            let jid_lctx = job.id.clone();
            let jid_up = job.id.clone();
            let jid_dn = job.id.clone();
            let sel_vis_chk = Arc::clone(sel_vis_arc);
            let wait_ids_up = Arc::clone(waiting_ids_arc);
            let wait_ids_dn = Arc::clone(waiting_ids_arc);
            let wait_ids_drop_l = Arc::clone(waiting_ids_arc);
            let wait_ids_drop_rec = Arc::clone(waiting_ids_arc);
            let wait_ids_drop_r = Arc::clone(waiting_ids_arc);
            let can_drag = is_waiting && waiting_ids_arc.len() > 1;
            let drag_tab = qid.to_string();
            let drag_source_jid = job.id.clone();
            let drag_label = format!("#{} {}", row_i + 1, job_file_name(job));
            let drop_indicator = self
                .queue_ui
                .drag_drop_target
                .as_ref()
                .filter(|(id, _, _)| id == &job.id)
                .map(|(_, before, _)| *before);
            let drag_move_tab_l = drag_tab.clone();
            let drag_move_jid_l = job.id.clone();
            let drag_drop_tab_l = drag_tab.clone();
            let drag_drop_jid_l = job.id.clone();
            let drag_move_tab_rec = drag_tab.clone();
            let drag_move_jid_rec = job.id.clone();
            let drag_drop_tab_rec = drag_tab.clone();
            let drag_drop_jid_rec = job.id.clone();
            let drag_move_tab_r = drag_tab.clone();
            let drag_move_jid_r = job.id.clone();
            let drag_drop_tab_r = drag_tab.clone();
            let drag_drop_jid_r = job.id.clone();

            // Col 1 slot: checkbox + optional rank
            left_slots.push(
                div()
                    .id(SharedString::from(format!("qp-gleft-{group_idx}-{v_idx}")))
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(VARIANT_ROW_H))
                    .gap(px(6.0))
                    .bg(slot_bg)
                    .when(!is_last, |d| d.border_b_1().border_color(Palette::border()))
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
                                    &drag_move_tab_l,
                                    &drag_move_jid_l,
                                    "gleft",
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
                                &drag_drop_tab_l,
                                &drag_drop_jid_l,
                                &wait_ids_drop_l,
                                cx,
                            );
                        }))
                    })
                    .when(drop_indicator == Some(true), |el| {
                        el.child(div().absolute().top_0().left_0().right_0().h(px(2.0)).bg(Palette::accent()))
                    })
                    .when(drop_indicator == Some(false), |el| {
                        el.child(div().absolute().bottom_0().left_0().right_0().h(px(2.0)).bg(Palette::accent()))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_queue_job_context_menu(ev.position, jid_lctx.clone(), window, cx);
                        }),
                    )
                    .child(
                        div()
                            .w(px(26.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("qp-gchk-{group_idx}-{v_idx}")))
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
                    .when(vis.rank, |el| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("qp-grank-{group_idx}-{v_idx}")))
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
                                            .id(SharedString::from(format!(
                                                "qp-gup-{group_idx}-{v_idx}"
                                            )))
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
                                            .id(SharedString::from(format!(
                                                "qp-gdn-{group_idx}-{v_idx}"
                                            )))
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
                    .into_any_element(),
            );

            // Col 3 slot: Target Recipe with tree connector
            let jid_sel_recipe = job.id.clone();
            if vis.recipe {
                recipe_slots.push(
                    div()
                        .id(SharedString::from(format!("qp-grec-{group_idx}-{v_idx}")))
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(VARIANT_ROW_H))
                        .w(px(cols.recipe))
                        .overflow_hidden()
                        .bg(slot_bg)
                        .hover(|s| s.bg(Palette::hover_bg()))
                        .cursor_pointer()
                        .when(!is_last, |d| d.border_b_1().border_color(Palette::border()))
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
                                        &drag_move_tab_rec,
                                        &drag_move_jid_rec,
                                        "grec",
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
                                    &drag_drop_tab_rec,
                                    &drag_drop_jid_rec,
                                    &wait_ids_drop_rec,
                                    cx,
                                );
                            }))
                        })
                        .when(drop_indicator == Some(true), |el| {
                            el.child(div().absolute().top_0().left_0().right_0().h(px(2.0)).bg(Palette::accent()))
                        })
                        .when(drop_indicator == Some(false), |el| {
                            el.child(div().absolute().bottom_0().left_0().right_0().h(px(2.0)).bg(Palette::accent()))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_job_recipe_modal(&jid_sel_recipe, None, window, cx);
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(13.0))
                                .text_color(Palette::muted())
                                .opacity(0.65)
                                .child(if is_last { "└" } else { "├" }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(recipe_summary(job)),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(format!("→ {}", dest_file_name(job))),
                                ),
                        )
                        .into_any_element(),
                );
            }

            // Col 5 slot: Compression & Output + Status + Actions
            let row_prog = self.transcode.active_progresses.get(&job.id).cloned().or_else(|| {
                self.transcode.active_progress
                    .as_ref()
                    .filter(|p| p.job_id == job.id)
                    .cloned()
            });
            let (br_main, br_sub, br_col, _) = compute_bitrate_diff_parts(job, row_prog.as_ref());
            let known_out = known_output_bytes(job);
            let show_inline_err = (matches!(
                job.status,
                JobStatus::Failed
                    | JobStatus::NeedsAttention
                    | JobStatus::Interrupted
                    | JobStatus::BelowSavingsTarget
            ) || (job.status == JobStatus::Canceled
                && job.status_reason.as_deref() != Some("Not selected")))
                && known_out == 0
                && row_prog.is_none()
                && (job.error_message.is_some()
                    || job.status_reason.is_some()
                    || job.diagnostics.is_some());
            let err_is_failure = matches!(job.status, JobStatus::Failed | JobStatus::NeedsAttention);
            let err_msg_short = if show_inline_err {
                job.error_message
                    .as_deref()
                    .or(job.status_reason.as_deref())
                    .unwrap_or(status_label_str(job.status))
                    .to_string()
            } else {
                String::new()
            };
            let has_log_content = job
                .diagnostics
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
                || job
                    .plan
                    .as_ref()
                    .is_some_and(|p| !p.printable_command.is_empty());
            let log_open = self.queue_ui.open_log_job_ids.contains(&job.id);
            if log_open && has_log_content {
                let diag_tail = job
                    .diagnostics
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        let lines: Vec<&str> = s.lines().collect();
                        let start = lines.len().saturating_sub(80);
                        lines[start..].join("\n")
                    });
                let cmd_opt = job
                    .plan
                    .as_ref()
                    .map(|p| p.printable_command.clone())
                    .filter(|c| !c.is_empty());
                let jid_close_log = job.id.clone();
                open_log_panels.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .px(px(14.0))
                        .py(px(8.0))
                        .bg(Palette::canvas())
                        .border_b_1()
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
                                        .child(format!(
                                            "FFmpeg Log · #{} {}",
                                            row_i + 1,
                                            recipe_summary(job)
                                        )),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "qp-glog-close-{group_idx}-{v_idx}"
                                        )))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.queue_ui.open_log_job_ids.remove(&jid_close_log);
                                            cx.notify();
                                        }))
                                        .child("Hide Log"),
                                ),
                        )
                        .when_some(cmd_opt, |d, cmd| {
                            d.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(Palette::muted())
                                    .child(cmd),
                            )
                        })
                        .when_some(diag_tail, |d, tail| {
                            d.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(Palette::text())
                                    .child(tail),
                            )
                        })
                        .into_any_element(),
                );
            }

            let (comp_main, comp_sub, comp_col) = if job.status == JobStatus::Completed
                && known_out > 0
            {
                let ratio_warn = job.input_bytes > 0 && known_out > job.input_bytes;
                let time_s = fmt_encode_time(job.encode_elapsed_secs);
                let detail = if !time_s.is_empty() {
                    format!("Out {} · {time_s}", format_bytes_pub(known_out))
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
                let detail = format!(
                    "Now {} · ETA {}",
                    if p.bytes_written > 0 {
                        format_bytes_pub(p.bytes_written)
                    } else {
                        "0 B".to_string()
                    },
                    p.eta_secs.map(fmt_dur).unwrap_or_else(|| "—".to_string())
                );
                let col = if saved.is_some_and(|s| s < 0) {
                    Palette::warn()
                } else {
                    Palette::accent_text()
                };
                (lbl, detail, col)
            } else if known_out > 0 {
                let time_s = fmt_encode_time(job.encode_elapsed_secs);
                let detail = if !time_s.is_empty() {
                    format!("Out {} · {time_s}", format_bytes_pub(known_out))
                } else {
                    format!("Out {}", format_bytes_pub(known_out))
                };
                (fmt_ratio(job.input_bytes, known_out), detail, Palette::warn())
            } else if matches!(
                job.status,
                JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
            ) {
                ("Starting…".to_string(), String::new(), Palette::muted())
            } else {
                ("—".to_string(), String::new(), Palette::muted())
            };

            let is_suspended = job.status == JobStatus::Encoding
                && self
                    .meta
                    .as_ref()
                    .is_some_and(|m| m.suspended_job_ids.iter().any(|id| id == &job.id));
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
                    JobStatus::NeedsAttention
                        | JobStatus::Interrupted
                        | JobStatus::BelowSavingsTarget
                        | JobStatus::Canceled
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
            let can_replace_orig = self.can_replace_original_now(job);
            let replacing_original = self.is_replace_in_flight_for_source(&job.source_path);
            let src_trimmed = job.source_path.trim();
            let replaced_sibling = replaced_by_source
                .get(src_trimmed)
                .filter(|(rid, _)| rid != &job.id)
                .cloned();
            let is_larger_than_original =
                known_out > 0 && job.input_bytes > 0 && known_out > job.input_bytes;

            let overflow_items = self.build_queue_row_menu_entries(job, replaced_sibling.as_ref());

            let jid_sel_right = job.id.clone();
            let jid_rctx = job.id.clone();
            let jid_log_toggle = job.id.clone();
            let jid_delta = job.id.clone();
            let jid_stop = job.id.clone();
            let jid_retry = job.id.clone();
            let jid_retry_r = job.id.clone();
            let jid_replace = job.id.clone();
            let jid_replace_name = job_file_name(job).to_string();
            let jid_replace_dest = dest_file_name(job).to_string();
            let jid_replace_in = job.input_bytes;
            let jid_replace_out = known_out;
            let jid_resolve = job.id.clone();
            let jid_menu_toggle = job.id.clone();
            let jid_menu_job = job.clone();

            right_slots.push(
                div()
                    .id(SharedString::from(format!("qp-gright-{group_idx}-{v_idx}")))
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(VARIANT_ROW_H))
                    .gap(px(6.0))
                    .bg(slot_bg)
                    .hover(|s| s.bg(Palette::surface_elevated()))
                    .cursor_pointer()
                    .when(!is_last, |d| d.border_b_1().border_color(Palette::border()))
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
                                    &drag_move_tab_r,
                                    &drag_move_jid_r,
                                    "gright",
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
                                &drag_drop_tab_r,
                                &drag_drop_jid_r,
                                &wait_ids_drop_r,
                                cx,
                            );
                        }))
                    })
                    .when(drop_indicator == Some(true), |el| {
                        el.child(div().absolute().top_0().left_0().right_0().h(px(2.0)).bg(Palette::accent()))
                    })
                    .when(drop_indicator == Some(false), |el| {
                        el.child(div().absolute().bottom_0().left_0().right_0().h(px(2.0)).bg(Palette::accent()))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_queue_job_context_menu(ev.position, jid_rctx.clone(), window, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.queue_ui.open_menu_job_id = None;
                        this.selected_job_id = Some(jid_sel_right.clone());
                        if let Some(rows) = this.active_rows() {
                            this.selected_job_index =
                                rows.iter().position(|r| r.id == jid_sel_right);
                        }
                        this.sidebar_tab = SidebarTab::JobDetails;
                        this.sidebar_open = true;
                        this.ensure_detail_job_loaded(&jid_sel_right, cx);
                        this.sync_inline_preview_for_selected(cx);
                        cx.notify();
                    }))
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
                                .child(if show_inline_err {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if err_is_failure {
                                                    Palette::danger()
                                                } else {
                                                    Palette::warn()
                                                })
                                                .truncate()
                                                .child(err_msg_short),
                                        )
                                        .when(has_log_content, |d| {
                                            d.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-glog-{group_idx}-{v_idx}"
                                                    )))
                                                    .flex_shrink_0()
                                                    .px(px(5.0))
                                                    .py(px(1.5))
                                                    .rounded(px(4.5))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .text_size(px(10.0))
                                                    .text_color(Palette::muted())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        if this
                                                            .queue_ui
                                                            .open_log_job_ids
                                                            .contains(&jid_log_toggle)
                                                        {
                                                            this.queue_ui
                                                                .open_log_job_ids
                                                                .remove(&jid_log_toggle);
                                                        } else {
                                                            this.queue_ui
                                                                .open_log_job_ids
                                                                .insert(jid_log_toggle.clone());
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(if log_open { ">_ Hide" } else { ">_ Log" }),
                                            )
                                        })
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .flex_col()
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
                                                        .text_color(comp_col)
                                                        .truncate()
                                                        .child(comp_main),
                                                )
                                                .when(is_best, |d| {
                                                    d.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px(px(5.0))
                                                            .py(px(0.5))
                                                            .rounded(px(4.5))
                                                            .bg(Palette::ok_soft())
                                                            .border_1()
                                                            .border_color(Palette::ok().opacity(0.5))
                                                            .text_size(px(9.5))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(Palette::ok())
                                                            .child("BEST"),
                                                    )
                                                }),
                                        )
                                        .when(!comp_sub.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::muted())
                                                    .truncate()
                                                    .child(comp_sub),
                                            )
                                        })
                                        .into_any_element()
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
                    // Status
                    .when(vis.status, |el| {
                        el.child(
                            div()
                                .w(px(cols.status))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(if let Some((frac, summary_txt)) = live_bar {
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
                                                .child(summary_txt),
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
                                        .id(SharedString::from(format!(
                                            "qp-gst-{group_idx}-{v_idx}"
                                        )))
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
                    // Actions
                    .child(
                        div()
                            .w(px(cols.actions))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(5.0))
                            .when(can_delta_inline, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "qp-gdelta-{group_idx}-{v_idx}"
                                        )))
                                        .px(px(7.0))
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
                            .when(job.status != JobStatus::Completed && recoverable, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "qp-gres-{group_idx}-{v_idx}"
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
                                            cx.stop_propagation();
                                            this.open_batch_resolve_modal(
                                                vec![jid_resolve.clone()],
                                                cx,
                                            );
                                        }))
                                        .child("Resolve…"),
                                )
                            })
                            .when(is_stoppable, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "qp-gstop-{group_idx}-{v_idx}"
                                        )))
                                        .px(px(7.0))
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
                                            if let Err(e) = this.backend.cancel_job_file(&jid_stop)
                                            {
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
                                !recoverable
                                    && matches!(
                                        job.status,
                                        JobStatus::Failed
                                            | JobStatus::Interrupted
                                            | JobStatus::Canceled
                                            | JobStatus::NeedsAttention
                                    ),
                                |d| {
                                    let retry_id = if can_delta_inline {
                                        jid_retry_r
                                    } else {
                                        jid_retry
                                    };
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "qp-gret-{group_idx}-{v_idx}"
                                            )))
                                            .px(px(7.0))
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
                                                match this
                                                    .backend
                                                    .retry_jobs(std::slice::from_ref(&retry_id))
                                                {
                                                    Ok(_) => this.reload_active_queue_data(cx),
                                                    Err(e) => this.set_error(e),
                                                }
                                                cx.notify();
                                            }))
                                            .child("Retry"),
                                    )
                                },
                            )
                            .when(job.status == JobStatus::Completed && (can_replace_orig || replacing_original), |d| {
                                if let Some((target_id, target_rank)) = replaced_sibling {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "qp-gjmp-{group_idx}-{v_idx}"
                                            )))
                                            .px(px(7.0))
                                            .py(px(2.5))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .bg(Palette::warn_soft())
                                            .border_1()
                                            .border_color(Palette::warn())
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::warn())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.selected_job_id = Some(target_id.clone());
                                                this.sidebar_tab = SidebarTab::JobDetails;
                                                this.sidebar_open = true;
                                                this.ensure_detail_job_loaded(&target_id, cx);
                                                cx.notify();
                                            }))
                                            .child(format!("Replaced #{target_rank} ↗")),
                                    )
                                } else {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "qp-grep-{group_idx}-{v_idx}"
                                            )))
                                            .px(px(7.0))
                                            .py(px(2.5))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .bg(if is_larger_than_original {
                                                Palette::warn().opacity(0.14)
                                            } else {
                                                Palette::surface_elevated()
                                            })
                                            .when(is_larger_than_original, |el| {
                                                el.border_1().border_color(Palette::warn().opacity(0.5))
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
                                                    jid_replace_in,
                                                    jid_replace_out,
                                                    false,
                                                    cx,
                                                );
                                            }))
                                            .child("Replace"),
                                    )
                                }
                            })
                            .when(!overflow_items.is_empty(), |d| {
                                d.child(
                                    div()
                                        .relative()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "qp-gmenu-{group_idx}-{v_idx}"
                                                )))
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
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
                                            m.child(
                                                deferred(
                                                    dropdown_menu_surface(252.0)
                                                        .absolute()
                                                        .top(px(26.0))
                                                        .right_0()
                                                        .children(self.render_queue_row_menu_items(
                                                            &format!("qp-gm-{group_idx}-{v_idx}"),
                                                            &jid_menu_job,
                                                            overflow_items,
                                                            cx,
                                                        )),
                                                )
                                                .with_priority(3),
                                            )
                                        }),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }

        let selectable_for_link = summary.selectable_ids.clone();
        let all_sel_link = summary.all_checked;

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(
                div()
                    .id(SharedString::from(format!("qp-source-group-{group_idx}")))
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .w_full()
                    .px(px(10.0))
                    .gap(px(6.0))
                    .bg(Palette::surface())
                    .border_b_1()
                    .border_color(Palette::border_strong())
                    // Col 1: Stacked checkbox + rank
                    .child(div().flex().flex_col().flex_shrink_0().children(left_slots))
                    // Col 2: Merged Video cell
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w(px(cols.video))
                            .items_start()
                            .gap(px(7.0))
                            .py(px(10.0))
                            .pr(px(8.0))
                            .border_r_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .id(SharedString::from(format!("qp-grp-chev-{group_idx}")))
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let set = this
                                            .queue_ui
                                            .collapsed_source_groups_by_tab
                                            .entry(qid_toggle.clone())
                                            .or_default();
                                        set.insert(key_toggle.clone());
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::ChevronDown,
                                        13.0,
                                        Palette::muted(),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(file_name),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(3.5))
                                                    .h(px(19.0))
                                                    .px(px(6.0))
                                                    .rounded(px(5.5))
                                                    .flex_shrink_0()
                                                    .bg(Palette::ok_soft())
                                                    .border_1()
                                                    .border_color(Palette::ok().opacity(0.45))
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(Palette::ok())
                                                    .child(lucide_icon(
                                                        IconName::Layers,
                                                        10.5,
                                                        Palette::ok(),
                                                    ))
                                                    .child(format!("{group_count}")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(media_str),
                                    )
                                    .when(!selectable_for_link.is_empty(), |d| {
                                        let lbl = if all_sel_link {
                                            format!("Deselect all {group_count}")
                                        } else {
                                            format!("Select all {group_count}")
                                        };
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "qp-grp-selall-{group_idx}"
                                                )))
                                                .mt(px(2.0))
                                                .cursor_pointer()
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .underline()
                                                .hover(|s| s.text_color(Palette::text()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if all_sel_link {
                                                        for id in &selectable_for_link {
                                                            this.transcode.queue_checked_ids.remove(id);
                                                        }
                                                    } else {
                                                        for id in &selectable_for_link {
                                                            this.transcode.queue_checked_ids
                                                                .insert(id.clone());
                                                        }
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(lbl),
                                        )
                                    })
                                    .when(summary.completed_count >= 2, |d| {
                                        let cmp_cnt = summary.completed_count;
                                        d.child(
                                            div()
                                                .flex()
                                                .mt(px(4.0))
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "qp-grp-cmp-{group_idx}"
                                                        )))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(5.0))
                                                        .px(px(9.0))
                                                        .py(px(4.0))
                                                        .rounded(px(6.5))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border_strong())
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                if !qid_compare.is_empty()
                                                                    && !src_compare.is_empty()
                                                                {
                                                                    this.queue_ui
                                                                        .same_video_filter_by_tab
                                                                        .insert(
                                                                            qid_compare.clone(),
                                                                            src_compare.clone(),
                                                                        );
                                                                    this.queue_ui
                                                                        .multi_codec_include_decided =
                                                                        true;
                                                                    this.set_active_queue_page_filter(
                                                                        "actionable",
                                                                    );
                                                                    this.set_active_actionable_subfilter(
                                                                        "multi_codec",
                                                                    );
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child(lucide_icon(
                                                            IconName::Columns2,
                                                            12.0,
                                                            Palette::ok(),
                                                        ))
                                                        .child(format!("Compare ({cmp_cnt})")),
                                                ),
                                        )
                                    }),
                            ),
                    )
                    // Col 3: Stacked Target Recipe
                    .when(vis.recipe, |el| {
                        el.child(
                            div()
                                .w(px(cols.recipe))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .children(recipe_slots),
                        )
                    })
                    // Col 4: Merged Source size (vertically centered)
                    .when(vis.source, |el| {
                        el.child(
                            div()
                                .w(px(cols.source))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_end()
                                .px(px(4.0))
                                .border_l_1()
                                .border_r_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(source_size_str),
                        )
                    })
                    // Col 5: Stacked Compression + Status + Actions
                    .child(div().flex().flex_col().flex_shrink_0().children(right_slots)),
            )
            .children(open_log_panels)
            .into_any_element()
    }

    pub(in crate::ui) fn render_multi_codec_groups(
        &self,
        groups: &[(String, Vec<JobRecord>, bool)],
        all_group_count: usize,
        include_decided: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let queue_id = self.active_queue_id();
        let mut ordered_jobs: Vec<&JobRecord> = self
            .queue_ui
            .queued_jobs_cache
            .get(&queue_id)
            .into_iter()
            .flat_map(|jobs| jobs.iter())
            .filter(|job| is_queued_job_record(job))
            .collect();
        ordered_jobs.sort_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.id.cmp(&b.id))
        });
        let run_order: HashMap<&str, usize> = ordered_jobs
            .iter()
            .enumerate()
            .map(|(index, job)| (job.id.as_str(), index + 1))
            .collect();
        if groups.is_empty() {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .p(px(24.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(if all_group_count == 0 {
                            "No files with multiple codecs yet"
                        } else {
                            "All multiple-codec files are decided"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(if all_group_count == 0 {
                            "Re-queue a video with a different encoding setup to compare its outputs here."
                        } else {
                            "Turn on \"Include decided\" above to view files you have already replaced."
                        }),
                )
                .when(all_group_count > 0 && !include_decided, |d| {
                    d.child(
                        div()
                            .id("qp-mc-empty-show-decided")
                            .mt(px(4.0))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::text())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.queue_ui.multi_codec_include_decided = true;
                                cx.notify();
                            }))
                            .child(format!("Include decided ({all_group_count})")),
                    )
                })
                .into_any_element();
        }

        let selected_id = self.selected_job_id.clone();
        let mut group_els: Vec<AnyElement> = Vec::with_capacity(groups.len());
        for (g_idx, (_, jobs, decided)) in groups.iter().enumerate() {
            let Some(first) = jobs.first() else {
                continue;
            };
            let file_name = job_file_name(first).to_string();
            let src_meta = format_bytes_pub(first.input_bytes);
            let decided = *decided;

            let mut format_rows: Vec<AnyElement> = Vec::with_capacity(jobs.len());
            for (f_idx, job) in jobs.iter().enumerate() {
                let has_pending_sibling = jobs.iter().any(|candidate| {
                    candidate.id != job.id
                        && matches!(
                            candidate.status,
                            JobStatus::Queued
                                | JobStatus::Ready
                                | JobStatus::Probing
                                | JobStatus::Encoding
                                | JobStatus::Verifying
                                | JobStatus::Publishing
                        )
                });
                let recipe_lbl = recipe_summary(job);
                let run_rank = run_order.get(job.id.as_str()).copied().unwrap_or(0);
                let dest_name = std::path::Path::new(&job.destination_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&job.destination_path)
                    .to_string();
                let out_bytes = job.output_bytes.or(job.staged_bytes).unwrap_or(0);
                let is_larger = out_bytes > 0 && job.input_bytes > 0 && out_bytes > job.input_bytes;
                let is_this_replaced = job.status == JobStatus::Completed
                    && (job.cleanup_outcome == CleanupOutcome::Trashed
                        || job.output_mode == crate::models::OutputMode::ReplaceOriginal
                        || job.destination_path == job.source_path);
                let replace_shape_valid = job.status == JobStatus::Completed
                    && !is_this_replaced
                    && !job.destination_path.is_empty()
                    && job.destination_path != job.source_path;
                let can_replace = replace_shape_valid && self.can_replace_original_now(job);
                let replacing_original = self.is_replace_in_flight_for_source(&job.source_path);
                let is_selected = selected_id.as_deref() == Some(job.id.as_str());
                let jid_sel = job.id.clone();
                let jid_show = job.destination_path.clone();
                let jid_rep = job.id.clone();
                let rep_src_name = job_file_name(job).to_string();
                let rep_dest_name = dest_name.clone();
                let rep_in_bytes = job.input_bytes;
                let rep_out_bytes = out_bytes;
                let elapsed_str = {
                    let t = fmt_encode_time(job.encode_elapsed_secs);
                    (!t.is_empty()).then_some(t)
                };

                format_rows.push(
                    div()
                        .id(SharedString::from(format!("mc-row-{g_idx}-{f_idx}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(12.0))
                        .py(px(9.0))
                        .when(f_idx > 0, |d| {
                            d.border_t_1().border_color(Palette::border())
                        })
                        .when(is_selected, |d| d.bg(Palette::accent_soft()))
                        .hover(|s| s.bg(Palette::hover_bg()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_job_id = Some(jid_sel.clone());
                            this.sidebar_tab = SidebarTab::JobDetails;
                            this.sidebar_open = true;
                            this.ensure_detail_job_loaded(&jid_sel, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(format!("#{run_rank} · {recipe_lbl}")),
                                )
                                .when(!dest_name.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(format!("→ {dest_name}")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(if job.status == JobStatus::Completed && out_bytes > 0 {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if is_larger {
                                                    Palette::warn()
                                                } else {
                                                    Palette::ok()
                                                })
                                                .child(fmt_ratio(job.input_bytes, out_bytes)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .child(match elapsed_str {
                                                    Some(t) => format!(
                                                        "Done · Out {} · {t}",
                                                        format_bytes_pub(out_bytes)
                                                    ),
                                                    None => format!(
                                                        "Done · Out {}",
                                                        format_bytes_pub(out_bytes)
                                                    ),
                                                }),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(Palette::muted())
                                        .child(status_label_str(job.status))
                                        .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .when(
                                    job.status == JobStatus::Completed
                                        && !job.destination_path.is_empty(),
                                    |d| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "mc-show-{g_idx}-{f_idx}"
                                                )))
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_size(px(11.0))
                                                .text_color(Palette::text())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if let Err(e) =
                                                        this.backend.reveal_output(&jid_show)
                                                    {
                                                        this.set_error(e);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child("Show Output"),
                                        )
                                    },
                                )
                                .when(job.status == JobStatus::Completed && (is_this_replaced || replace_shape_valid || replacing_original), |d| {
                                    if is_this_replaced {
                                        d.child(
                                            div()
                                                .w(px(92.0))
                                                .flex()
                                                .justify_center()
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(6.0))
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .opacity(0.58)
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .child("Replaced"),
                                        )
                                    } else if has_pending_sibling || replacing_original {
                                        d.child(
                                            div()
                                                .w(px(150.0))
                                                .flex()
                                                .justify_center()
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(6.0))
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .opacity(0.58)
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .child(if replacing_original { "Replacing…" } else { "Finish variants first" }),
                                        )
                                    } else if can_replace {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "mc-rep-{g_idx}-{f_idx}"
                                                )))
                                                .w(px(92.0))
                                                .flex()
                                                .justify_center()
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(if is_larger {
                                                    Palette::warn().opacity(0.14)
                                                } else {
                                                    Palette::surface_elevated()
                                                })
                                                .when(is_larger, |el| {
                                                    el.border_1().border_color(Palette::warn().opacity(0.50))
                                                })
                                                .hover(move |s| {
                                                    s.bg(if is_larger {
                                                        Palette::warn().opacity(0.24)
                                                    } else {
                                                        Palette::hover_bg()
                                                    })
                                                })
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if is_larger {
                                                    Palette::warn()
                                                } else {
                                                    Palette::text()
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.request_replace_original_for_job(
                                                        jid_rep.clone(),
                                                        rep_src_name.clone(),
                                                        rep_dest_name.clone(),
                                                        rep_in_bytes,
                                                        rep_out_bytes,
                                                        false,
                                                        cx,
                                                    );
                                                }))
                                                .child(if decided {
                                                    "Use This"
                                                } else {
                                                    "Replace"
                                                }),
                                        )
                                    } else {
                                        d
                                    }
                                }),
                        )
                        .into_any_element(),
                );
            }

            group_els.push(
                div()
                    .id(SharedString::from(format!("mc-group-{g_idx}")))
                    .flex()
                    .flex_col()
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .px(px(12.0))
                            .py(px(8.0))
                            .bg(Palette::surface_elevated())
                            .border_b_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .truncate()
                                            .child(file_name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .flex_shrink_0()
                                            .child(src_meta),
                                    ),
                            )
                            .when(decided, |d| {
                                let unused_ids: Vec<String> = jobs
                                    .iter()
                                    .filter(|j| {
                                        j.status == JobStatus::Completed
                                            && j.cleanup_outcome != CleanupOutcome::Trashed
                                            && !j.destination_path.is_empty()
                                            && j.destination_path != j.source_path
                                    })
                                    .map(|j| j.id.clone())
                                    .collect();
                                let unused_count = unused_ids.len();
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .when(unused_count > 0, |row| {
                                            let clean_ids = unused_ids.clone();
                                            row.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "mc-clean-unused-{g_idx}"
                                                    )))
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .border_1()
                                                    .border_color(Palette::danger().opacity(0.45))
                                                    .bg(Palette::danger().opacity(0.08))
                                                    .hover(|s| s.bg(Palette::danger().opacity(0.16)))
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::danger())
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.open_delete_output_modal(
                                                                clean_ids.clone(),
                                                                "Clean Up Unused Outputs?"
                                                                    .to_string(),
                                                                false,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(format!(
                                                        "Clean Up {unused_count} Unused…"
                                                    )),
                                            )
                                        })
                                        .child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(999.0))
                                                .bg(Palette::ok().opacity(0.16))
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::ok())
                                                .child("Decided"),
                                        ),
                                )
                            }),
                    )
                    .children(format_rows)
                    .into_any_element(),
            );
        }

        div()
            .id("qp-mc-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(10.0))
            .pb(px(12.0))
            .children(group_els)
            .into_any_element()
    }
}
