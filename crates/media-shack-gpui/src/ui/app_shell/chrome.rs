use super::helpers::*;
use super::state::*;
use super::MediaShackApp;
use crate::backend::ImportPhase;
use crate::models::{JobStatus, TabType};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;
use std::sync::Arc;

impl MediaShackApp {
    pub(in crate::ui) fn scroll_tab_strip(&self, direction: f32, cx: &mut Context<Self>) {
        let max_x = f32::from(self.tab_strip_scroll_handle.max_offset().x).abs();
        if max_x <= 1.0 {
            return;
        }
        let cur = self.tab_strip_scroll_handle.offset();
        let viewport_w = f32::from(self.tab_strip_scroll_handle.bounds().size.width);
        let step = (viewport_w * 0.65).clamp(140.0, 320.0);
        let next_x = (f32::from(cur.x) + direction * step).clamp(-max_x, 0.0);
        self.tab_strip_scroll_handle
            .set_offset(point(px(next_x), cur.y));
        cx.notify();
    }

    pub(in crate::ui) fn render_window_controls(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_maximized = window.is_maximized();
        let icon_color = Palette::text();
        let close_icon_color = if self.win_close_hovered {
            rgb(0xFFFFFF)
        } else {
            icon_color
        };

        div()
            .flex()
            .flex_shrink_0()
            .items_stretch()
            .h(px(40.0))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("btn-win-minimize")
                    .window_control_area(WindowControlArea::Min)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.0))
                    .h(px(40.0))
                    .cursor_default()
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .active(|s| s.bg(Palette::tab_hover()))
                    .on_click(cx.listener(|_this, _, window, _cx| {
                        window.minimize_window();
                    }))
                    .child(div().w(px(10.0)).h(px(1.0)).bg(icon_color)),
            )
            .child(
                div()
                    .id("btn-win-maximize")
                    .window_control_area(WindowControlArea::Max)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.0))
                    .h(px(40.0))
                    .cursor_default()
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .active(|s| s.bg(Palette::tab_hover()))
                    .on_click(cx.listener(|_this, _, window, _cx| {
                        window.zoom_window();
                    }))
                    .child(if is_maximized {
                        div()
                            .relative()
                            .w(px(10.0))
                            .h(px(10.0))
                            .child(
                                // Back L-frame peeking behind the top-right edge so hover/translucent
                                // backgrounds remain transparent inside the front square.
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, _, window, _cx| {
                                        let ox = f32::from(bounds.origin.x);
                                        let oy = f32::from(bounds.origin.y);
                                        let mut pb = PathBuilder::stroke(px(1.0));
                                        pb.move_to(point(px(ox + 2.0), px(oy + 2.0)));
                                        pb.line_to(point(px(ox + 2.0), px(oy + 0.5)));
                                        pb.line_to(point(px(ox + 9.0), px(oy + 0.5)));
                                        pb.line_to(point(px(ox + 9.5), px(oy + 1.0)));
                                        pb.line_to(point(px(ox + 9.5), px(oy + 8.0)));
                                        pb.line_to(point(px(ox + 8.0), px(oy + 8.0)));
                                        if let Ok(path) = pb.build() {
                                            window.paint_path(path, Hsla::from(icon_color));
                                        }
                                    },
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .w(px(8.0))
                                    .h(px(8.0))
                                    .border_1()
                                    .border_color(icon_color)
                                    .rounded(px(1.5)),
                            )
                    } else {
                        div()
                            .w(px(10.0))
                            .h(px(10.0))
                            .border_1()
                            .border_color(icon_color)
                            .rounded(px(1.5))
                    }),
            )
            .child(
                div()
                    .id("btn-win-close")
                    .window_control_area(WindowControlArea::Close)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.0))
                    .h(px(40.0))
                    .cursor_default()
                    .hover(|s| s.bg(rgb(0xC42B1C)))
                    .active(|s| s.bg(rgb(0xB12618)))
                    .on_hover(cx.listener(|this, hovered, _, cx| {
                        if this.win_close_hovered != *hovered {
                            this.win_close_hovered = *hovered;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.handle_window_should_close(cx) {
                            window.remove_window();
                        }
                    }))
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _cx| {
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);
                                let mut pb = PathBuilder::stroke(px(1.05));
                                pb.move_to(point(px(ox + 0.75), px(oy + 0.75)));
                                pb.line_to(point(px(ox + 9.25), px(oy + 9.25)));
                                pb.move_to(point(px(ox + 9.25), px(oy + 0.75)));
                                pb.line_to(point(px(ox + 0.75), px(oy + 9.25)));
                                if let Ok(path) = pb.build() {
                                    window.paint_path(path, Hsla::from(close_icon_color));
                                }
                            },
                        )
                        .w(px(10.0))
                        .h(px(10.0)),
                    ),
            )
    }

    pub(in crate::ui) fn render_tab_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let queues = self
            .meta
            .as_ref()
            .map(|s| s.queues.clone())
            .unwrap_or_default();
        let active_qid = self.active_queue_id();
        let summaries = self
            .meta
            .as_ref()
            .map(|s| s.tab_job_summaries.clone())
            .unwrap_or_default();
        let tab_count = queues.len();
        let max_scroll_x = f32::from(self.tab_strip_scroll_handle.max_offset().x).abs();
        let cur_scroll_x = f32::from(self.tab_strip_scroll_handle.offset().x);
        let tabs_overflowing = max_scroll_x > 1.0;
        let can_scroll_left = tabs_overflowing && cur_scroll_x < -1.0;
        let can_scroll_right = tabs_overflowing && (-cur_scroll_x) < (max_scroll_x - 1.0);

        div()
            .id("titlebar-tab-strip")
            .flex()
            .items_end()
            .justify_between()
            .h(px(40.0))
            .pl(px(if cfg!(target_os = "macos") {
                78.0
            } else {
                10.0
            }))
            .pr(px(if cfg!(target_os = "macos") { 12.0 } else { 0.0 }))
            .bg(Palette::tab_strip())
            .when(self.library_view_active && !self.settings.settings_open, |el| {
                el.border_b_1().border_color(Palette::border())
            })
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _cx| {
                if ev.click_count >= 2 {
                    window.zoom_window();
                }
            })
            .child(
                div()
                    .flex()
                    .items_end()
                    .pt(px(4.0))
                    .gap(px(0.0))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .mb(px(6.0))
                            .pl(px(2.0))
                            .pr(px(6.0))
                            .py(px(2.0))
                            .child(
                                img(if Palette::is_light() {
                                    "icons/brand-light.png"
                                } else {
                                    "icons/brand-dark.png"
                                })
                                .w(px(25.0))
                                .h(px(25.0)),
                            ),
                    )
                    .when(tabs_overflowing, |el| {
                        el.child(
                            div()
                                .id("btn-tab-scroll-left")
                                .flex_shrink_0()
                                .mb(px(4.0))
                                .mr(px(2.0))
                                .w(px(24.0))
                                .h(px(26.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .when(can_scroll_left, |btn| {
                                    btn.cursor_pointer()
                                        .hover(|s| s.bg(Palette::surface_elevated()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.scroll_tab_strip(1.0, cx);
                                        }))
                                })
                                .when(!can_scroll_left, |btn| btn.opacity(0.35))
                                .child(lucide_icon(
                                    IconName::ChevronLeft,
                                    14.0,
                                    if can_scroll_left {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    },
                                )),
                        )
                    })
                    .child(
                        div()
                            .id("tabs-scroll-strip")
                            .flex()
                            .items_end()
                            .min_w_0()
                            .overflow_x_scroll()
                            .track_scroll(&self.tab_strip_scroll_handle)
                            .on_scroll(cx.listener(|_this, _, _, cx| {
                                cx.notify();
                            }))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .children((0..queues.len()).map(|idx| {
                                let tab = &queues[idx];
                                let is_active = tab.id == active_qid && !self.settings.settings_open;
                                let next_is_active = queues
                                    .get(idx + 1)
                                    .map(|next| next.id == active_qid && !self.settings.settings_open)
                                    .unwrap_or(false);
                                let count =
                                    summaries.get(&tab.id).map(|s| s.total_count).unwrap_or(0);
                                let qid_select = tab.id.clone();
                                let qid_close = tab.id.clone();
                                let tab_name = tab.name.clone();
                                let mode_icon = mode_icon_name(tab.tab_type);
                                let summary = summaries.get(&tab.id);
                                let enc_busy = tab.tab_type == TabType::Encode
                                    && tab.is_running
                                    && !tab.is_paused
                                    && summary.map(|s| s.active_count > 0).unwrap_or(false);
                                let cur_job_avg_pct = {
                                    let mut sum = 0.0f64;
                                    let mut n = 0usize;
                                    for p in self
                                        .transcode.active_progresses
                                        .values()
                                        .filter(|p| p.queue_id == tab.id)
                                    {
                                        if let Some(d) = p.duration_secs.filter(|d| *d > 0.0) {
                                            sum +=
                                                ((p.out_time_secs / d) * 100.0).clamp(0.0, 100.0);
                                            n += 1;
                                        }
                                    }
                                    if n == 0 {
                                        if let Some(p) = self
                                            .transcode.active_progress
                                            .as_ref()
                                            .filter(|p| p.queue_id == tab.id)
                                        {
                                            if let Some(d) = p.duration_secs.filter(|d| *d > 0.0) {
                                                sum += ((p.out_time_secs / d) * 100.0)
                                                    .clamp(0.0, 100.0);
                                                n = 1;
                                            }
                                        }
                                    }
                                    (n > 0).then(|| sum / n as f64)
                                };
                                let live_pct = if enc_busy {
                                    if let Some(s) = summary.filter(|s| s.queued_count > 0) {
                                        let tot_ok_pct = if s.queued_bytes > 0 {
                                            ((s.done_bytes as f64 / s.queued_bytes as f64) * 100.0)
                                                .clamp(0.0, 100.0)
                                        } else {
                                            ((s.done_count as f64 / s.queued_count as f64) * 100.0)
                                                .clamp(0.0, 100.0)
                                        };
                                        let active_frac_bytes = (s.active_bytes as f64)
                                            * (cur_job_avg_pct.unwrap_or(0.0) / 100.0);
                                        let tot_active_pct = if s.queued_bytes > 0 {
                                            ((active_frac_bytes / s.queued_bytes as f64) * 100.0)
                                                .clamp(0.0, (100.0 - tot_ok_pct).max(0.0))
                                        } else {
                                            0.0
                                        };
                                        Some((tot_ok_pct + tot_active_pct).clamp(0.0, 100.0))
                                    } else {
                                        cur_job_avg_pct
                                    }
                                } else {
                                    None
                                };

                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("tab-{}", tab.id)))
                                            .flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(6.0))
                                            .h(px(36.0))
                                            .px(px(12.0))
                                            .rounded_t(px(10.0))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .bg(if is_active {
                                                Palette::active_tab_bg()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .when(is_active && Palette::is_translucent(), |el| {
                                                el.border_t_1()
                                                    .border_l_1()
                                                    .border_r_1()
                                                    .border_color(Palette::border())
                                            })
                                            .text_color(if is_active {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .when(!is_active, |el| {
                                                el.hover(|s| {
                                                    s.bg(Palette::tab_hover())
                                                        .text_color(Palette::text())
                                                })
                                            })
                                            .text_size(px(12.5))
                                            .font_weight(if is_active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .on_mouse_down(MouseButton::Left, {
                                                let qid_dbl = tab.id.clone();
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, window, cx| {
                                                        cx.stop_propagation();
                                                        if ev.click_count >= 2 {
                                                            if let Some(ref mut meta) = this.meta {
                                                                meta.active_queue_id =
                                                                    qid_dbl.clone();
                                                            }
                                                            let _ = this
                                                                .backend
                                                                .select_queue_tab(&qid_dbl);
                                                            this.open_rename_active_tab(window, cx);
                                                        }
                                                    },
                                                )
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                // Persist outgoing selection & active_queue_id asynchronously so
                                                // tab switches never stall the UI thread on SQLite locks.
                                                let prev_qid = this.active_queue_id();
                                                let prev_selected = if prev_qid.is_empty() {
                                                    None
                                                } else {
                                                    Some((prev_qid, this.selected_ids.clone()))
                                                };
                                                let next_qid_bg = qid_select.clone();
                                                let backend_bg = this.backend.clone();
                                                cx.background_executor()
                                                    .spawn(async move {
                                                        if let Some((pqid, sel)) = prev_selected {
                                                            backend_bg
                                                                .save_checked_jobs(&pqid, &sel);
                                                        }
                                                        let _ = backend_bg
                                                            .select_queue_tab(&next_qid_bg);
                                                    })
                                                    .detach();

                                                if let Some(ref mut meta) = this.meta {
                                                    meta.active_queue_id = qid_select.clone();
                                                }
                                                this.settings.settings_open = false;
                                                this.library_view_active = false;
                                                this.selected_job_id = None;
                                                this.selected_job_index = None;
                                                this.transcode.detail_job_id = None;
                                                this.transcode.detail_job_record = None;
                                                this.transcode.preflight_report = None;
                                                this.transcode.queue_checked_ids.clear();
                                                this.transcode.queue_checked_anchor = None;
                                                this.last_checked_anchor = None;
                                                this.tab_drive_status = None;
                                                this.selected_ids =
                                                    this.backend.load_checked_jobs(&qid_select);
                                                if this.tab_rows_cache.contains_key(&qid_select) {
                                                    this.refresh_tab_drive_status(&qid_select, cx);
                                                }
                                                this.forward_menu_open = false;
                                                this.transcode.enc_actions_menu_open = false;
                                                this.lineage_popover_open = false;
                                                this.transcode.running_encodes_popover_open = false;
                                                let mut next_is_organize = false;
                                                this.transcode.custom_flags_menu_open = false;
                                                if let Some(next_tab) = this.active_tab().cloned() {
                                                    next_is_organize =
                                                        next_tab.tab_type == TabType::Organize;
                                                    let tmpl = next_tab
                                                        .output_config
                                                        .path_template
                                                        .unwrap_or_default();
                                                    let rxf = next_tab
                                                        .output_config
                                                        .regex_find
                                                        .unwrap_or_default();
                                                    let rxr = next_tab
                                                        .output_config
                                                        .regex_replace
                                                        .unwrap_or_default();
                                                    let cflg = next_tab
                                                        .recipe
                                                        .custom_flags
                                                        .unwrap_or_default();
                                                    this.transcode.custom_flags_input.update(cx, |s, cx| {
                                                        s.set_value(cflg, window, cx)
                                                    });
                                                    this.transcode.output_tmpl_input.update(cx, |s, cx| {
                                                        s.set_value(tmpl, window, cx)
                                                    });
                                                    this.transcode.regex_find_input.update(cx, |s, cx| {
                                                        s.set_value(rxf, window, cx)
                                                    });
                                                    this.transcode.regex_replace_input.update(cx, |s, cx| {
                                                        s.set_value(rxr, window, cx)
                                                    });
                                                }
                                                if next_is_organize {
                                                    this.refresh_organize_overview(&qid_select);
                                                }
                                                this.queue_ui.open_menu_job_id = None;
                                                this.queue_ui.priority_menu_open = false;
                                                if this.transcode.queue_view_active {
                                                    this.ensure_queue_jobs_loaded(
                                                        &qid_select,
                                                        true,
                                                        cx,
                                                    );
                                                }
                                                this.ensure_tab_rows_loaded(&qid_select, false, cx);
                                            }))
                                            .child(lucide_icon(
                                                mode_icon,
                                                13.0,
                                                if is_active {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            ))
                                            .child(tab_name)
                                            .child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.0))
                                                    .rounded_full()
                                                    .bg(if live_pct.is_some() {
                                                        Palette::accent_soft()
                                                    } else if is_active {
                                                        Palette::surface_elevated()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if live_pct.is_some() {
                                                        Palette::accent_text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(match live_pct {
                                                        Some(pct) => {
                                                            format!("{}%", pct.round() as u32)
                                                        }
                                                        None => format_compact_count(count),
                                                    }),
                                            )
                                            .when(tab_count > 1, |el| {
                                                el.child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "close-{}",
                                                            tab.id
                                                        )))
                                                        .p(px(2.0))
                                                        .rounded_full()
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(Palette::surface_elevated())
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.persist_selected_ids();
                                                                if let Err(err) = this
                                                                    .backend
                                                                    .delete_queue_tab(&qid_close)
                                                                {
                                                                    this.set_error(err);
                                                                } else {
                                                                    // Evict closed tab from RAM cache immediately
                                                                    this.tab_rows_cache
                                                                        .remove(&qid_close);
                                                                    this.status_message = None;
                                                                    this.status_is_error = false;
                                                                }
                                                                this.reload_meta_only(cx);
                                                                let next_qid =
                                                                    this.active_queue_id();
                                                                if !next_qid.is_empty() {
                                                                    this.selected_job_id = None;
                                                                    this.selected_job_index = None;
                                                                    this.selected_ids = this
                                                                        .backend
                                                                        .load_checked_jobs(
                                                                            &next_qid,
                                                                        );
                                                                    this.ensure_tab_rows_loaded(
                                                                        &next_qid, false, cx,
                                                                    );
                                                                } else {
                                                                    this.selected_ids.clear();
                                                                }
                                                            },
                                                        ))
                                                        .child(lucide_icon(
                                                            IconName::X,
                                                            11.0,
                                                            Palette::muted(),
                                                        )),
                                                )
                                            }),
                                    )
                                    .when(!is_active && !next_is_active, |el| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .w(px(1.0))
                                                .h(px(18.0))
                                                .bg(Palette::border()),
                                        )
                                    })
                            }))
                            .when(self.settings.settings_tab_mounted, |el| {
                                let is_active = self.settings.settings_open;
                                el.child(
                                    div().flex().flex_shrink_0().items_center().child(
                                        div()
                                            .id("tab-settings")
                                            .flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(6.0))
                                            .h(px(36.0))
                                            .px(px(12.0))
                                            .rounded_t(px(10.0))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .bg(if is_active {
                                                Palette::active_tab_bg()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .when(is_active && Palette::is_translucent(), |el2| {
                                                el2.border_t_1()
                                                    .border_l_1()
                                                    .border_r_1()
                                                    .border_color(Palette::border())
                                            })
                                            .text_color(if is_active {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .when(!is_active, |el2| {
                                                el2.hover(|s| {
                                                    s.bg(Palette::tab_hover())
                                                        .text_color(Palette::text())
                                                })
                                            })
                                            .text_size(px(12.5))
                                            .font_weight(if is_active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.settings_tab_mounted = true;
                                                this.settings.settings_open = true;
                                                this.library_view_active = false;
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(
                                                IconName::Settings,
                                                13.0,
                                                if is_active {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            ))
                                            .child("Settings")
                                            .child(
                                                div()
                                                    .id("btn-close-settings-tab")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .w(px(16.0))
                                                    .h(px(16.0))
                                                    .rounded(px(4.0))
                                                    .hover(|s| s.bg(Palette::surface_elevated()))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.settings.settings_open = false;
                                                        this.settings.settings_tab_mounted = false;
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::X,
                                                        11.0,
                                                        Palette::muted(),
                                                    )),
                                            ),
                                    ),
                                )
                            }),
                    )
                    .when(tabs_overflowing, |el| {
                        el.child(
                            div()
                                .id("btn-tab-scroll-right")
                                .flex_shrink_0()
                                .mb(px(4.0))
                                .ml(px(2.0))
                                .w(px(24.0))
                                .h(px(26.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .when(can_scroll_right, |btn| {
                                    btn.cursor_pointer()
                                        .hover(|s| s.bg(Palette::surface_elevated()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.scroll_tab_strip(-1.0, cx);
                                        }))
                                })
                                .when(!can_scroll_right, |btn| btn.opacity(0.35))
                                .child(lucide_icon(
                                    IconName::ChevronRight,
                                    14.0,
                                    if can_scroll_right {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    },
                                )),
                        )
                    })
                    .child(
                        div()
                            .id("btn-new-tab")
                            .flex_shrink_0()
                            .mb(px(4.0))
                            .ml(px(4.0))
                            .w(px(26.0))
                            .h(px(26.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .tooltip(shell_tooltip("New independent resource tab"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.persist_selected_ids();
                                this.settings.settings_open = false;
                                this.library_view_active = false;
                                this.transcode.stats_view_active = false;
                                this.transcode.queue_view_active = false;
                                this.lineage_popover_open = false;
                                this.armed_remove_source = None;
                                match this.backend.create_queue_tab(None, Some(TabType::Encode)) {
                                    Ok(new_tab) => {
                                        this.tab_rows_cache
                                            .insert(new_tab.id.clone(), Arc::new(Vec::new()));
                                    }
                                    Err(err) => {
                                        this.set_error(err);
                                    }
                                }
                                this.selected_ids.clear();
                                this.reload_meta_only(cx);
                            }))
                            .child(lucide_icon(IconName::Plus, 14.0, Palette::muted())),
                    ),
            )
            .when(!self.settings.ui_settings.show_status_bar, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.0))
                        .pb(px(5.0))
                        .pl(px(8.0))
                        .child(
                            div()
                                .id("btn-open-settings-tab-top")
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(if self.settings.settings_open {
                                    Palette::seg_active()
                                } else {
                                    Palette::surface_elevated()
                                })
                                .border_1()
                                .border_color(Palette::border())
                                .tooltip(shell_tooltip(
                                    "Open Settings Tab (Theme, Updates, FFmpeg, Privacy)",
                                ))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.settings_tab_mounted = true;
                                    this.settings.settings_open = true;
                                    this.library_view_active = false;
                                    cx.notify();
                                }))
                                .child(lucide_icon(
                                    IconName::Settings,
                                    13.5,
                                    if self.settings.settings_open {
                                        Palette::accent_text()
                                    } else {
                                        Palette::muted()
                                    },
                                )),
                        ),
                )
            })
            .when(!cfg!(target_os = "macos"), |el| {
                el.child(self.render_window_controls(window, cx))
            })
    }

    pub(in crate::ui) fn render_action_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let active_mode = active_tab
            .as_ref()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);
        let is_running = active_tab.as_ref().map(|t| t.is_running).unwrap_or(false);
        let ready_count = self.filter.cached_ready_count;
        let sel_count = self.selected_ids.len();

        let modes = [
            (TabType::Explore, "Explore", IconName::Search),
            (TabType::Encode, "Transcode", IconName::Zap),
            (TabType::Organize, "Organize", IconName::FolderOpen),
            (TabType::Repair, "Repair", IconName::Wrench),
        ];

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(44.0))
            .px(px(14.0))
            .bg(Palette::surface())
            .border_b_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .p(px(3.0))
                            .rounded(px(8.0))
                            .bg(Palette::seg_track())
                            .border_1()
                            .border_color(Palette::border())
                            .children(modes.into_iter().map(|(mode, label, icon)| {
                                let is_current = mode == active_mode;
                                let qid = active_tab.as_ref().map(|t| t.id.clone());
                                div()
                                    .id(SharedString::from(format!("mode-{label}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if is_current {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .bg(if is_current {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if is_current {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(!is_current, |el| {
                                        el.hover(|s| {
                                            s.bg(Palette::hover_bg()).text_color(Palette::text())
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(ref id) = qid {
                                            if let Err(err) =
                                                this.backend.set_queue_tab_type(id, mode)
                                            {
                                                this.set_error(err);
                                            }
                                            if mode == TabType::Explore
                                                && this.filter.sort_by == SortBy::Order
                                            {
                                                this.filter.sort_by = SortBy::SizeDesc;
                                            }
                                            if mode == TabType::Organize {
                                                this.refresh_organize_overview(id);
                                            }
                                            this.reload_meta_only(cx);
                                        }
                                    }))
                                    .child(lucide_icon(
                                        icon,
                                        13.0,
                                        if is_current {
                                            mode_accent_color(mode)
                                        } else {
                                            Palette::muted()
                                        },
                                    ))
                                    .child(label)
                            })),
                    )
                    .child(div().w(px(1.0)).h(px(20.0)).bg(Palette::border()))
                    .child(add_media_segmented_group(
                        "btn-add-files",
                        "btn-add-folder",
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.trigger_add_files(cx);
                        }),
                        cx.listener(|this, _, _, cx| {
                            this.trigger_add_folder(cx);
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("btn-forward-tab")
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .h(px(28.0))
                            .rounded(px(7.0))
                            .when(sel_count > 0, |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.bg(Palette::surface_elevated()))
                            })
                            .when(sel_count == 0, |el| el.opacity(0.45))
                            .bg(if sel_count > 0 {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .text_xs()
                            .text_color(if sel_count > 0 {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .tooltip(shell_tooltip(if sel_count > 0 {
                                format!(
                                    "Forward {sel_count} selected item{} to another tab",
                                    if sel_count == 1 { "" } else { "s" }
                                )
                            } else {
                                "Select items to forward to another tab".to_string()
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.selected_ids.is_empty() {
                                    this.forward_menu_open = !this.forward_menu_open;
                                    cx.notify();
                                }
                            }))
                            .child(lucide_icon(
                                IconName::Send,
                                14.5,
                                if sel_count > 0 {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .when(sel_count > 0, |el| el.child(format!("{sel_count}"))),
                    )
                    .child(
                        div()
                            .id("btn-open-library")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(if self.library_view_active {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .tooltip(shell_tooltip("Toggle Catalog Library"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.library_view_active = !this.library_view_active;
                                if this.library_view_active {
                                    this.transcode.stats_view_active = false;
                                    this.transcode.queue_view_active = false;
                                    this.refresh_library_data(cx);
                                }
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                IconName::Database,
                                14.0,
                                if self.library_view_active {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            )),
                    )
                    .when(
                        active_mode == TabType::Encode && self.filter.cached_active_count > 0,
                        |el| {
                            el.child(
                                div()
                                    .id("btn-view-encode-stats")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(if self.transcode.stats_view_active {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .hover(|s| s.bg(Palette::surface_elevated()))
                                    .tooltip(shell_tooltip(if self.transcode.stats_view_active {
                                        "Back to Video List"
                                    } else {
                                        "Stats & Graphs"
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transcode.stats_view_active = !this.transcode.stats_view_active;
                                        if this.transcode.stats_view_active {
                                            this.transcode.queue_view_active = false;
                                        }
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::ChartColumn,
                                        14.5,
                                        if self.transcode.stats_view_active {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        },
                                    )),
                            )
                        },
                    )
                    .when(is_running && active_mode != TabType::Encode, |el| {
                        let qid_pause = active_tab.as_ref().map(|t| t.id.clone());
                        let pause_scheduled = active_tab
                            .as_ref()
                            .map(|t| t.pause_after_current)
                            .unwrap_or(false);
                        el.child(
                            div()
                                .id("btn-pause-after")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(10.0))
                                .py(px(5.0))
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
                                    if let Some(ref id) = qid_pause {
                                        if let Err(err) = this.backend.pause_after_current(id) {
                                            this.set_error(err);
                                        }
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(lucide_icon(IconName::Pause, 12.5, Palette::muted()))
                                .child(if pause_scheduled {
                                    "Cancel pause"
                                } else {
                                    "Pause after current"
                                }),
                        )
                        .child(
                            div()
                                .id("btn-cancel-file")
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .border_1()
                                .border_color(Palette::danger())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::danger())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Err(err) = this.backend.cancel_current_file() {
                                        this.set_error(err);
                                    }
                                    this.reload_meta_only(cx);
                                }))
                                .child(lucide_icon(IconName::X, 12.5, Palette::danger()))
                                .child("Cancel file"),
                        )
                    })
                    .when(active_mode == TabType::Encode, |el| {
                        let qid_start = active_tab.as_ref().map(|t| t.id.clone());
                        let _ = ready_count;
                        el.when(
                            !self.transcode.queue_view_active
                                && !self.transcode.stats_view_active
                                && (sel_count > 0
                                    || (!is_running && !self.has_paused_waiting_jobs())),
                            |el| {
                                el.child(
                                    div()
                                        .id("btn-start-queue")
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(30.0))
                                        .px(px(12.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent())
                                        .border_1()
                                        .border_color(Palette::accent())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_fg())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(ref id) = qid_start {
                                                let sel: Vec<String> =
                                                    this.selected_ids.iter().cloned().collect();
                                                if sel.is_empty() {
                                                    this.run_start_queue_with_consent(id, None, cx);
                                                } else {
                                                    this.run_enqueue_with_consent(
                                                        id, &sel, None, cx,
                                                    );
                                                }
                                            }
                                        }))
                                        .child(if sel_count > 0 {
                                            if is_running {
                                                format!("Add to Queue ({sel_count})")
                                            } else {
                                                format!("Start ({sel_count})")
                                            }
                                        } else {
                                            "Start".to_string()
                                        }),
                                )
                            },
                        )
                    })
                    .child(
                        div()
                            .id("btn-toggle-sidebar")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(rgba(0x00000000))
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .tooltip(shell_tooltip("Toggle Side Panel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_open = !this.sidebar_open;
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                IconName::PanelRight,
                                14.5,
                                if self.sidebar_open {
                                    Palette::text()
                                } else {
                                    Palette::muted()
                                },
                            )),
                    ),
            )
    }

    pub(in crate::ui) fn render_lineage_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab();
        let qid_for_rescan = active_tab.map(|t| t.id.clone()).unwrap_or_default();
        let qid_for_expand = qid_for_rescan.clone();
        let qid_for_pill = qid_for_rescan.clone();
        let meta_info = self
            .meta
            .as_ref()
            .and_then(|s| active_tab.and_then(|t| s.tab_meta.get(&t.id)));
        let sources: Vec<crate::models::TabSourceSummary> = self
            .meta
            .as_ref()
            .and_then(|s| active_tab.and_then(|t| s.tab_job_summaries.get(&t.id)))
            .map(|sum| sum.sources.clone())
            .unwrap_or_default();
        let is_expanded =
            !qid_for_rescan.is_empty() && self.lineage_expanded_tabs.contains(&qid_for_rescan);
        let source_count = sources.len();
        let source_label = meta_info
            .and_then(|m| m.resource_source.clone())
            .or_else(|| sources.first().map(|s| s.path.clone()))
            .unwrap_or_else(|| "No folder attached".to_string());
        let forwarded_from = meta_info.and_then(|m| m.forwarded_from.clone());
        let count_summary = if self.loading_tab_id.is_some() {
            "Loading…".to_string()
        } else if source_count > 1 {
            format!(
                "{source_count} sources · {}",
                format_bytes(self.filter.cached_total_bytes),
            )
        } else {
            format_bytes(self.filter.cached_total_bytes)
        };

        div()
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .text_xs()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(30.0))
                    .gap(px(8.0))
                    .px(px(10.0))
                    .child(
                        div()
                            .flex()
                            .relative()
                            .items_center()
                            .gap(px(6.0))
                            .flex_1()
                            .min_w_0()
                            .when(source_count > 0, |el| {
                                let qid_btn = qid_for_expand.clone();
                                el.child(
                                    div()
                                        .id("btn-lineage-expand")
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Palette::surface_elevated()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.lineage_expanded_tabs.remove(&qid_btn) {
                                                this.lineage_expanded_tabs.insert(qid_btn.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            if is_expanded {
                                                IconName::ChevronDown
                                            } else {
                                                IconName::ChevronRight
                                            },
                                            12.0,
                                            Palette::muted(),
                                        )),
                                )
                            })
                            .when(!is_expanded, |el| {
                                el.child(lucide_icon(IconName::FolderOpen, 13.0, Palette::muted()))
                            })
                            .when_some(forwarded_from.clone(), |el2, from| {
                                el2.child(
                                    div()
                                        .px(px(5.0))
                                        .py(px(0.5))
                                        .rounded(px(4.0))
                                        .bg(Palette::accent_soft())
                                        .text_color(Palette::accent_text())
                                        .child(format!("← Forwarded from {from}")),
                                )
                            })
                            .when(!is_expanded, |el| {
                                el.child(
                                    div()
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(source_label),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("btn-lineage-summary")
                                    .cursor_pointer()
                                    .text_color(Palette::muted())
                                    .hover(|s| s.text_color(Palette::text()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if source_count > 0 {
                                            if !this.lineage_expanded_tabs.remove(&qid_for_pill) {
                                                this.lineage_expanded_tabs.insert(qid_for_pill.clone());
                                            }
                                            cx.notify();
                                        }
                                    }))
                                    .child(count_summary),
                            )
                            .child(
                                div()
                                    .id("btn-delta-rescan")
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(if self.is_rescanning {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .text_color(if self.is_rescanning {
                                Palette::accent_text()
                            } else {
                                Palette::text()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_delta_rescan(qid_for_rescan.clone(), None, cx);
                            }))
                            .child(lucide_icon(
                                IconName::RotateCcw,
                                12.0,
                                if self.is_rescanning {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .child(if self.is_rescanning {
                                "Rescanning…"
                            } else if source_count > 1 {
                                "Rescan All"
                            } else {
                                "Rescan"
                            }),
                    ),
                ),
            )
            .when(is_expanded && !sources.is_empty(), |el| {
                let qid_drawer = active_tab.map(|t| t.id.clone()).unwrap_or_default();
                let is_rescanning = self.is_rescanning;
                el.child(
                    div()
                        .id("lineage-sources-drawer")
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .border_t_1()
                        .border_color(Palette::border())
                        .children(sources.iter().enumerate().map(|(idx, src)| {
                            let is_folder = src.kind == "folder";
                            let src_path = src.path.clone();
                            let src_path_rm = src.path.clone();
                            let src_kind_rm = src.kind.clone();
                            let qid_row = qid_drawer.clone();
                            let qid_rm = qid_drawer.clone();
                            div()
                                .id(SharedString::from(format!("lineage-src-{idx}")))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(5.0))
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(lucide_icon(
                                            if is_folder {
                                                IconName::FolderOpen
                                            } else {
                                                IconName::Film
                                            },
                                            12.0,
                                            Palette::muted(),
                                        ))
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(src.path.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .text_color(Palette::muted())
                                                .child(format!(
                                                    "{} {} · {}",
                                                    format_thousands(src.count),
                                                    if src.count == 1 { "item" } else { "items" },
                                                    format_bytes(src.bytes)
                                                )),
                                        )
                                        .when(!src.path.starts_with("mock://"), |b| {
                                            b.child(
                                                div()
                                                    .id(SharedString::from(format!("lineage-src-rescan-{idx}")))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .w(px(20.0))
                                                    .h(px(20.0))
                                                    .rounded(px(4.0))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(Palette::surface_elevated()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.start_delta_rescan(
                                                            qid_row.clone(),
                                                            Some(src_path.clone()),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::RotateCcw,
                                                        11.5,
                                                        if is_rescanning {
                                                            Palette::accent_text()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    )),
                                            )
                                        })
                                        .child({
                                            let is_armed = self.is_remove_source_armed(&src_path_rm);
                                            div()
                                                .id(SharedString::from(format!("lineage-src-remove-{idx}")))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .when(is_armed, |el| {
                                                    el.h(px(20.0))
                                                        .px(px(6.0))
                                                        .bg(Palette::danger())
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::accent_fg())
                                                })
                                                .when(!is_armed, |el| {
                                                    el.w(px(20.0))
                                                        .h(px(20.0))
                                                        .hover(|s| s.bg(Palette::danger_soft()))
                                                })
                                                .rounded(px(4.0))
                                                .cursor_pointer()
                                                .tooltip(shell_tooltip(if is_armed {
                                                    "Click again to remove from tab (keeps files on disk)"
                                                } else {
                                                    "Remove from tab (keeps files on disk)"
                                                }))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.handle_remove_source_click(
                                                        qid_rm.clone(),
                                                        src_path_rm.clone(),
                                                        src_kind_rm.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .when(is_armed, |el| el.child("Confirm"))
                                                .when(!is_armed, |el| {
                                                    el.child(lucide_icon(
                                                        IconName::Trash,
                                                        11.5,
                                                        Palette::muted(),
                                                    ))
                                                })
                                        }),
                                )
                        })),
                )
            })
    }

    pub(in crate::ui) fn render_status_bar_lineage_center(
        &self,
        vw: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let active_tab = self.active_tab()?;
        let qid = active_tab.id.clone();
        let meta_info = self.meta.as_ref().and_then(|s| s.tab_meta.get(&qid));
        let summary = self
            .meta
            .as_ref()
            .and_then(|s| s.tab_job_summaries.get(&qid));
        let sources: Vec<crate::models::TabSourceSummary> =
            summary.map(|s| s.sources.clone()).unwrap_or_default();
        let total_count = summary
            .map(|s| s.total_count)
            .unwrap_or(self.filter.cached_active_count);
        if total_count == 0 && sources.is_empty() && self.loading_tab_id.is_none() {
            return None;
        }
        let first_path = sources
            .first()
            .map(|s| s.path.clone())
            .or_else(|| meta_info.and_then(|m| m.resource_source.clone()))
            .unwrap_or_else(|| "Attached sources".to_string());
        let total_bytes = summary
            .map(|s| s.total_bytes)
            .filter(|&b| b > 0)
            .unwrap_or(self.filter.cached_total_bytes);
        let size_label = if self.loading_tab_id.is_some() {
            "Loading…".to_string()
        } else {
            format_bytes(total_bytes)
        };
        let extra_count = sources.len().saturating_sub(1);
        let icon_only = vw < 560.0;
        let path_max_w = if vw < 780.0 {
            px(120.0)
        } else if vw < 960.0 {
            px(180.0)
        } else {
            px(260.0)
        };
        let tip_text = format!("{first_path} · {size_label} (Click to manage folders & rescan)");

        Some(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink(1.0)
                .min_w_0()
                .h_full()
                .px(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h_full()
                        .max_w(px(460.0))
                        .min_w_0()
                        .child({
                            let lineage_open = self.lineage_popover_open;
                            div()
                                .id("btn-status-lineage")
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .h_full()
                                .px(px(10.0))
                                .min_w_0()
                                .cursor_pointer()
                                .bg(if lineage_open {
                                    Palette::text().opacity(0.11)
                                } else {
                                    rgba(0x00000000)
                                })
                                .hover(move |s| {
                                    s.bg(if lineage_open {
                                        Palette::text().opacity(0.16)
                                    } else {
                                        Palette::text().opacity(0.08)
                                    })
                                })
                                .tooltip(shell_tooltip(tip_text))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.transcode.running_encodes_popover_open = false;
                                    this.lineage_popover_open = !this.lineage_popover_open;
                                    if !this.lineage_popover_open {
                                        this.armed_remove_source = None;
                                    }
                                    cx.notify();
                                }))
                                .child(lucide_icon(IconName::FolderOpen, 12.0, Palette::muted()))
                                .when(!icon_only, |el| {
                                    el.child(
                                        div()
                                            .max_w(path_max_w)
                                            .truncate()
                                            .text_color(Palette::text())
                                            .child(first_path),
                                    )
                                    .when(extra_count > 0, |el| {
                                        el.child(
                                            div()
                                                .px(px(5.0))
                                                .rounded_full()
                                                .bg(Palette::accent_soft())
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_text())
                                                .flex_shrink_0()
                                                .child(format!("+{extra_count}")),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_color(Palette::muted())
                                            .flex_shrink_0()
                                            .child(size_label),
                                    )
                                })
                        }),
                )
                .into_any_element(),
        )
    }

    pub(in crate::ui) fn render_lineage_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab();
        let qid = active_tab.map(|t| t.id.clone()).unwrap_or_default();
        let summary = self
            .meta
            .as_ref()
            .and_then(|s| s.tab_job_summaries.get(&qid));
        let sources: Vec<crate::models::TabSourceSummary> =
            summary.map(|s| s.sources.clone()).unwrap_or_default();
        let total_bytes = summary
            .map(|s| s.total_bytes)
            .filter(|&b| b > 0)
            .unwrap_or(self.filter.cached_total_bytes);
        let qid_rescan_all = qid.clone();
        let is_rescanning = self.is_rescanning;

        div()
            .id("status-lineage-popover-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .pb(px(32.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.lineage_popover_open = false;
                    this.armed_remove_source = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("status-lineage-popover")
                    .w(px(560.0))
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
                                            .child("Sources"),
                                    )
                                    .child(
                                        div().text_color(Palette::muted()).child(format!(
                                            "{} {} · {}",
                                            sources.len(),
                                            if sources.len() == 1 { "source" } else { "sources" },
                                            format_bytes(total_bytes)
                                        )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(add_media_segmented_group(
                                        "btn-pop-add-files",
                                        "btn-pop-add-folder",
                                        true,
                                        cx.listener(|this, _, _, cx| {
                                            this.lineage_popover_open = false;
                                            this.trigger_add_files(cx);
                                        }),
                                        cx.listener(|this, _, _, cx| {
                                            this.lineage_popover_open = false;
                                            this.trigger_add_folder(cx);
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .id("btn-pop-rescan-all")
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .h(px(26.0))
                                            .px(px(9.0))
                                            .rounded(px(6.0))
                                            .when(!is_rescanning, |el| el.cursor_pointer())
                                            .when(is_rescanning, |el| el.opacity(0.55))
                                            .bg(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.is_rescanning {
                                                    this.start_delta_rescan(qid_rescan_all.clone(), None, cx);
                                                }
                                            }))
                                            .child(if is_rescanning {
                                                "Rescanning…"
                                            } else {
                                                "Rescan All"
                                            }),
                                    ),
                            ),
                    )
                    // Scrollable sources list
                    .child(
                        div()
                            .id("status-lineage-pop-list")
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .px(px(12.0))
                            .py(px(10.0))
                            .max_h(px(240.0))
                            .overflow_y_scroll()
                            .when(sources.is_empty(), |el| {
                                el.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(12.0))
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("No folders or files attached yet."),
                                )
                            })
                            .children(sources.iter().enumerate().map(|(idx, src)| {
                                let is_folder = src.kind == "folder";
                                let is_virtual = src.path.starts_with("mock://");
                                let src_path = src.path.clone();
                                let src_path_rm = src.path.clone();
                                let src_kind_rm = src.kind.clone();
                                let qid_row = qid.clone();
                                let qid_rm = qid.clone();
                                div()
                                    .id(SharedString::from(format!("pop-lineage-src-{idx}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .text_xs()
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(lucide_icon(
                                                if is_folder {
                                                    IconName::FolderOpen
                                                } else {
                                                    IconName::Film
                                                },
                                                12.5,
                                                Palette::muted(),
                                            ))
                                            .child(
                                                div()
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(src.path.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_shrink_0()
                                            .child(
                                                div().text_color(Palette::muted()).child(format!(
                                                    "{} {} · {}",
                                                    format_thousands(src.count),
                                                    if src.count == 1 { "item" } else { "items" },
                                                    format_bytes(src.bytes)
                                                )),
                                            )
                                            .when(!is_virtual, |b| {
                                                b.child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "pop-lineage-rescan-{idx}"
                                                        )))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .h(px(22.0))
                                                        .px(px(7.0))
                                                        .rounded(px(5.0))
                                                        .when(!is_rescanning, |el| {
                                                            el.cursor_pointer()
                                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                        })
                                                        .when(is_rescanning, |el| el.opacity(0.55))
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if !this.is_rescanning {
                                                                this.start_delta_rescan(
                                                                    qid_row.clone(),
                                                                    Some(src_path.clone()),
                                                                    cx,
                                                                );
                                                            }
                                                        }))
                                                        .child(lucide_icon(
                                                            IconName::RotateCcw,
                                                            11.0,
                                                            if is_rescanning {
                                                                Palette::accent_text()
                                                            } else {
                                                                Palette::muted()
                                                            },
                                                        ))
                                                        .child("Rescan"),
                                                )
                                            })
                                            .child({
                                                let is_armed = self.is_remove_source_armed(&src_path_rm);
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "pop-lineage-remove-{idx}"
                                                    )))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(is_armed, |el| {
                                                        el.h(px(22.0))
                                                            .px(px(7.0))
                                                            .bg(Palette::danger())
                                                            .text_size(px(10.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::accent_fg())
                                                    })
                                                    .when(!is_armed, |el| {
                                                        el.w(px(22.0))
                                                            .h(px(22.0))
                                                            .hover(|s| s.bg(Palette::danger_soft()))
                                                    })
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .tooltip(shell_tooltip(if is_armed {
                                                        "Click again to remove from tab (keeps files on disk)"
                                                    } else {
                                                        "Remove from tab (keeps files on disk)"
                                                    }))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.handle_remove_source_click(
                                                            qid_rm.clone(),
                                                            src_path_rm.clone(),
                                                            src_kind_rm.clone(),
                                                            cx,
                                                        );
                                                    }))
                                                    .when(is_armed, |el| el.child("Confirm"))
                                                    .when(!is_armed, |el| {
                                                        el.child(lucide_icon(
                                                            IconName::Trash,
                                                            11.5,
                                                            Palette::muted(),
                                                        ))
                                                    })
                                            }),
                                    )
                            })),
                    ),
            )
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
            "Locate FFmpeg".to_string()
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
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(Palette::accent()),
                            )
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
                                    div()
                                        .w(px(44.0))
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
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child(format!("{:.0}%", clamped)),
                                )
                            })
                            .when(extra > 0, |d| {
                                d.child(
                                    div()
                                        .px(px(5.0))
                                        .rounded_full()
                                        .bg(Palette::accent())
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xffffff))
                                        .child(format!("+{extra}")),
                                )
                            })
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(if power_active {
                                        Palette::warn()
                                    } else {
                                        Palette::muted()
                                    }),
                            )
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
                        let failed = self.preview.poster_retry_after.keys().cloned().collect::<HashSet<_>>();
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
                                    div()
                                        .w(px(44.0))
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
                            + usize::from(self.loading_tab_id.is_some());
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
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(if paused_cnt > 0 || disabled_cnt > 0 {
                                        Palette::warn()
                                    } else {
                                        Palette::muted().opacity(0.55)
                                    })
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
                                    this.status_message = Some(if this.settings.ui_settings.allow_external_files {
                                        "Sandbox Mode disabled (Dev) — external local file & folder access is now allowed."
                                            .to_string()
                                    } else {
                                        "Sandbox Mode enabled (Dev) — restricted to isolated mock catalog."
                                            .to_string()
                                    });
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(if sandbox_on {
                                            Palette::accent()
                                        } else {
                                            Palette::warn()
                                        }),
                                )
                                .child(if sandbox_on {
                                    "Sandbox"
                                } else {
                                    "Sandbox: Off"
                                }),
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
                                .tooltip(shell_tooltip("Inspect or locate FFmpeg and ffprobe"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.tools_modal_open = true;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(if tools_ok {
                                            Palette::ok()
                                        } else {
                                            Palette::danger()
                                        }),
                                )
                                .child(tools_label),
                        )
                        .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    })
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
        let active_cnt = managed
            .iter()
            .filter(|t| matches!(t.state.as_str(), "running" | "queued"))
            .count()
            + usize::from(self.preview.poster_bg_loading_active)
            + usize::from(self.is_rescanning);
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

        div()
            .id("status-bg-tasks-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .items_start()
            .justify_end()
            .pl(px(14.0))
            .pb(px(34.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.settings.bg_tasks_popover_open = false;
                    cx.notify();
                }),
            )
            .child(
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
                                    .when(active_cnt > 0 || !managed.is_empty(), |el| {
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
                                                    this.preview.poster_tab_preload_gen = this.preview.poster_tab_preload_gen.wrapping_add(1);
                                                    this.preview.poster_bg_loading_active = false;
                                                    this.preview.poster_prewarm_active_qid = None;
                                                    let _ = this.backend.tasks_cancel_all();
                                                    this.refresh_tasks_and_cache(cx);
                                                    cx.notify();
                                                }))
                                                .child("Stop All"),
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
                                                                            this.preview.poster_tab_preload_gen = this.preview.poster_tab_preload_gen.wrapping_add(1);
                                                                            this.preview.poster_bg_loading_active = false;
                                                                            this.preview.poster_prewarm_active_qid = None;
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
                                                        .when(self.preview.poster_bg_loading_active, |el| el.child(
                                                            div()
                                                                .h(px(4.0))
                                                                .w_full()
                                                                .rounded_full()
                                                                .bg(Palette::canvas())
                                                                .overflow_hidden()
                                                                .child(
                                                                    div()
                                                                        .h_full()
                                                                        .w(relative(pct))
                                                                        .rounded_full()
                                                                        .bg(Palette::accent()),
                                                                ),
                                                        ))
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
                                                                                if is_paused {
                                                                                    let _ = this.backend.tasks_resume(&tid_p);
                                                                                } else {
                                                                                    let _ = this.backend.tasks_pause(&tid_p);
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
                                                                                let _ = this.backend.tasks_cancel(&tid_c);
                                                                                this.refresh_tasks_and_cache(cx);
                                                                                cx.notify();
                                                                            }))
                                                                            .child("Stop"),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(4.0))
                                                            .w_full()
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
                                                                        div()
                                                                            .px(px(6.0))
                                                                            .py(px(1.0))
                                                                            .rounded_full()
                                                                            .bg(state_bg)
                                                                            .text_size(px(10.0))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(state_fg)
                                                                            .child(state_lbl),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.0))
                                                                    .text_color(Palette::muted())
                                                                    .truncate()
                                                                    .child(desc),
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
    }
}
