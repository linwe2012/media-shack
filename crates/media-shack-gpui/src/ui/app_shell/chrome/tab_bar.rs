use super::super::helpers::*;
use super::super::MediaShackApp;
use crate::models::TabType;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

impl MediaShackApp {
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
                                                            if let Err(err) = this
                                                                .backend
                                                                .select_queue_tab(&qid_dbl)
                                                            {
                                                                this.set_error(err);
                                                                cx.notify();
                                                            }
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
                                                cx.spawn(async move |this, cx| {
                                                    let res = cx
                                                        .background_executor()
                                                        .spawn(async move {
                                                            if let Some((pqid, sel)) = prev_selected {
                                                                backend_bg
                                                                    .save_checked_jobs(&pqid, &sel);
                                                            }
                                                            backend_bg
                                                                .select_queue_tab(&next_qid_bg)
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

}
