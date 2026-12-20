use super::super::edit_view::WorkspaceDrag;
use super::super::helpers::*;
use super::super::MediaShackApp;
use crate::models::TabType;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

#[cfg(all(test, feature = "queue-benchmark", debug_assertions))]
use super::super::navigation_render_tests::TitlebarProbe;

const ADD_TAB_SIZE: f32 = 32.0;

#[derive(Clone)]
struct TabDrag {
    tab_id: String,
    label: String,
    tab_type: TabType,
}

struct TabDragPreview {
    label: String,
    tab_type: TabType,
}

impl Render for TabDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .bg(Palette::surface_elevated())
            .border_1()
            .border_color(Palette::accent())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(Palette::text())
            .shadow_md()
            .child(lucide_icon(
                mode_icon_name(self.tab_type),
                13.0,
                Palette::accent_text(),
            ))
            .child(self.label.clone())
    }
}

impl TabDrag {
    fn preview(
        drag: &Self,
        _: Point<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Entity<TabDragPreview> {
        cx.new(|_| TabDragPreview {
            label: drag.label.clone(),
            tab_type: drag.tab_type,
        })
    }
}

fn reorder_tab_ids(
    ordered: &[String],
    source_id: &str,
    target_id: &str,
    place_before: bool,
) -> Option<Vec<String>> {
    if source_id == target_id || ordered.len() < 2 {
        return None;
    }
    if !ordered.iter().any(|id| id == source_id) || !ordered.iter().any(|id| id == target_id) {
        return None;
    }
    let mut next: Vec<String> = ordered
        .iter()
        .filter(|id| id.as_str() != source_id)
        .cloned()
        .collect();
    let target_idx = next.iter().position(|id| id == target_id)?;
    let insert_idx = if place_before {
        target_idx
    } else {
        target_idx + 1
    };
    next.insert(insert_idx, source_id.to_string());
    if next.as_slice() == ordered {
        return None;
    }
    Some(next)
}

fn handle_macos_titlebar_mouse_down(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    cx.stop_propagation();
    if event.click_count >= 2 {
        window.titlebar_double_click();
    } else if !window.is_fullscreen() {
        #[cfg(all(test, feature = "queue-benchmark", debug_assertions))]
        if let Some(probe) = cx.try_global::<TitlebarProbe>() {
            probe.moves.set(probe.moves.get() + 1);
            return;
        }
        window.start_window_move();
    }
}

// Keep the native resize edge outside the drag target. Only empty siblings,
// never a parent of tabs, +, Settings or caption buttons, are drag regions.
fn titlebar_drag_space(id: &'static str, macos: bool) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.to_owned())
        .flex_shrink_0()
        .h(px(32.0))
        .mb(px(2.0))
        .cursor_default()
        .window_control_area(WindowControlArea::Drag)
        // Windows handles HTCAPTION in the native hit test. AppKit does not
        // use GPUI's caption hitboxes; forward the original left-down event.
        .when(macos, |el| {
            el.on_mouse_down(MouseButton::Left, handle_macos_titlebar_mouse_down)
        })
}

impl MediaShackApp {
    fn current_tab_order(&self) -> Vec<String> {
        self.meta
            .as_ref()
            .map(|s| s.queues.iter().map(|q| q.id.clone()).collect())
            .unwrap_or_default()
    }

    fn clear_tab_drag_state(&mut self, cx: &mut Context<Self>) {
        if self.dragging_tab_id.is_some() || self.tab_drag_drop_target.is_some() {
            self.dragging_tab_id = None;
            self.tab_drag_drop_target = None;
            cx.notify();
        }
    }

    fn update_tab_drag_target(
        &mut self,
        drag_tab_id: &str,
        target_tab_id: &str,
        inside: bool,
        place_before: bool,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        if self.dragging_tab_id.as_deref() != Some(drag_tab_id) {
            self.dragging_tab_id = Some(drag_tab_id.to_string());
            changed = true;
        }
        if inside && drag_tab_id != target_tab_id {
            let ordered = self.current_tab_order();
            let next = reorder_tab_ids(&ordered, drag_tab_id, target_tab_id, place_before)
                .map(|_| (target_tab_id.to_string(), place_before));
            if next.is_some() {
                if self.tab_drag_drop_target != next {
                    self.tab_drag_drop_target = next;
                    changed = true;
                }
            } else if self
                .tab_drag_drop_target
                .as_ref()
                .is_some_and(|(id, _)| id == target_tab_id)
            {
                self.tab_drag_drop_target = None;
                changed = true;
            }
        } else if self
            .tab_drag_drop_target
            .as_ref()
            .is_some_and(|(id, _)| id == target_tab_id)
        {
            self.tab_drag_drop_target = None;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn drop_tab_drag_target(
        &mut self,
        drag_tab_id: &str,
        target_tab_id: &str,
        cx: &mut Context<Self>,
    ) {
        let ordered = self.current_tab_order();
        let cached_side = self
            .tab_drag_drop_target
            .as_ref()
            .filter(|(id, _)| id == target_tab_id)
            .map(|(_, before)| *before);
        self.dragging_tab_id = None;
        self.tab_drag_drop_target = None;
        if drag_tab_id == target_tab_id {
            cx.notify();
            return;
        }
        let place_before = cached_side.unwrap_or_else(|| {
            let src = ordered.iter().position(|id| id == drag_tab_id);
            let dst = ordered.iter().position(|id| id == target_tab_id);
            matches!((src, dst), (Some(s), Some(d)) if s > d)
        });
        if let Some(next) = reorder_tab_ids(&ordered, drag_tab_id, target_tab_id, place_before) {
            if let Err(err) = self.backend.reorder_queue_tabs(&next) {
                self.set_error(err);
            } else {
                self.reload_meta_only(cx);
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn render_tab_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let macos = cfg!(target_os = "macos");
        #[cfg(all(test, feature = "queue-benchmark", debug_assertions))]
        let macos = cx.try_global::<TitlebarProbe>().map_or(macos, |p| p.macos);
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
        let has_active_drag = cx.has_active_drag();
        let dragging_tab_id = if has_active_drag {
            self.dragging_tab_id.clone()
        } else {
            None
        };
        let tab_drag_drop_target = if has_active_drag {
            self.tab_drag_drop_target.clone()
        } else {
            None
        };
        let max_scroll_x = f32::from(self.tab_strip_scroll_handle.max_offset().x).abs();
        let cur_scroll_x = f32::from(self.tab_strip_scroll_handle.offset().x);
        let tabs_overflowing = max_scroll_x > 1.0;
        let can_scroll_left = tabs_overflowing && cur_scroll_x < -1.0;
        let can_scroll_right = tabs_overflowing && (-cur_scroll_x) < (max_scroll_x - 1.0);

        div()
            .id("titlebar-tab-strip")
            .debug_selector(|| "titlebar-tab-strip".to_owned())
            .on_drop(cx.listener(|this, _: &TabDrag, _, cx| {
                this.clear_tab_drag_state(cx);
            }))
            .flex()
            .flex_shrink_0()
            .items_end()
            .justify_between()
            .h(px(40.0))
            .pl(px(if macos { 78.0 } else { 10.0 }))
            .pr(px(if macos { 12.0 } else { 0.0 }))
            .bg(Palette::tab_strip())
            .when(self.library_view_active && !self.settings.settings_open, |el| {
                el.border_b_1().border_color(Palette::border())
            })
            // Interactive children call cx.stop_propagation() on left-down, so
            // empty tab-bar background and padding remain draggable on macOS.
            .when(macos, |el| {
                el.on_mouse_down(MouseButton::Left, handle_macos_titlebar_mouse_down)
                    .child(titlebar_drag_space("titlebar-drag-leading", macos).w(px(28.0)))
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
                    .when(tabs_overflowing, |el| {
                        el.child(
                            div()
                                .id("btn-tab-scroll-left")
                                .debug_selector(|| "btn-tab-scroll-left".to_owned())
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
                                    btn.cursor_default()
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
                            .debug_selector(|| "tabs-scroll-strip".to_owned())
                            .flex()
                            .items_end()
                            .min_w_0()
                            .overflow_x_scroll()
                            .track_scroll(&self.tab_strip_scroll_handle)
                            .on_scroll(cx.listener(|_this, _, _, cx| {
                                cx.notify();
                            }))
                            .children((0..queues.len()).map(|idx| {
                                let tab = &queues[idx];
                                let is_active = tab.id == active_qid && !self.settings.settings_open;
                                let has_next_tab =
                                    (idx + 1 < queues.len()) || self.settings.settings_tab_mounted;
                                let next_is_active = queues
                                    .get(idx + 1)
                                    .map(|next| next.id == active_qid && !self.settings.settings_open)
                                    .unwrap_or(
                                        self.settings.settings_tab_mounted
                                            && self.settings.settings_open,
                                    );
                                let count =
                                    summaries.get(&tab.id).map(|s| s.total_count).unwrap_or(0);
                                let qid_select = tab.id.clone();
                                let qid_close = tab.id.clone();
                                let qid_drag_move = tab.id.clone();
                                let qid_drag_drop = tab.id.clone();
                                let tab_drag_payload = TabDrag {
                                    tab_id: tab.id.clone(),
                                    label: tab.name.clone(),
                                    tab_type: tab.tab_type,
                                };
                                let is_dragging_this =
                                    dragging_tab_id.as_deref() == Some(tab.id.as_str());
                                let drop_indicator = tab_drag_drop_target
                                    .as_ref()
                                    .filter(|(id, _)| id == &tab.id)
                                    .map(|(_, before)| *before);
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
                                            sum += encoding_progress_pct(p.out_time_secs, d);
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
                                                sum += encoding_progress_pct(p.out_time_secs, d);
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
                                            .relative()
                                            .when(tab.tab_type == TabType::Edit, |el| {
                                                let dest=tab.id.clone();
                                                el.on_drop(cx.listener(move |app,drag:&WorkspaceDrag,window,cx| {
                                                    app.accept_workspace_drag(drag,Some(&dest),false,window,cx);
                                                }))
                                            })
                                            .when(tab_count > 1, |el| {
                                                el.on_drag(tab_drag_payload, TabDrag::preview)
                                                    .on_drag_move(cx.listener(
                                                        move |this,
                                                              ev: &DragMoveEvent<TabDrag>,
                                                              _,
                                                              cx| {
                                                            let drag_id =
                                                                ev.drag(cx).tab_id.clone();
                                                            let mid_x = ev.bounds.origin.x
                                                                + ev.bounds.size.width * 0.5;
                                                            this.update_tab_drag_target(
                                                                &drag_id,
                                                                &qid_drag_move,
                                                                ev.bounds
                                                                    .contains(&ev.event.position),
                                                                ev.event.position.x < mid_x,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .on_drop(cx.listener(
                                                        move |this, drag: &TabDrag, _, cx| {
                                                            cx.stop_propagation();
                                                            this.drop_tab_drag_target(
                                                                &drag.tab_id,
                                                                &qid_drag_drop,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                            })
                                            .when(is_dragging_this, |el| el.opacity(0.45))
                                .debug_selector(|| format!("tab-{}", tab.id))
                                            .flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(6.0))
                                            .h(px(36.0))
                                            .px(px(12.0))
                                            .rounded_t(px(10.0))
                                            .whitespace_nowrap()
                                            .cursor_default()
                                            .when(drop_indicator == Some(true), |el| {
                                                el.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(6.0))
                                                        .bottom(px(6.0))
                                                        .left(px(0.0))
                                                        .w(px(2.0))
                                                        .rounded_full()
                                                        .bg(Palette::accent()),
                                                )
                                            })
                                            .when(drop_indicator == Some(false), |el| {
                                                el.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(6.0))
                                                        .bottom(px(6.0))
                                                        .right(px(0.0))
                                                        .w(px(2.0))
                                                        .rounded_full()
                                                        .bg(Palette::accent()),
                                                )
                                            })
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
                                                            this.select_resource_tab(&qid_dbl, window, cx);
                                                        this.open_rename_active_tab(window, cx);
                                                        }
                                                    },
                                                )
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.select_resource_tab(&qid_select, window, cx);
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
                                                        .debug_selector(|| format!("close-{}", tab.id))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .w(px(16.0))
                                                        .h(px(16.0))
                                                        .rounded(px(4.0))
                                                        .cursor_default()
                                                        .hover(|s| {
                                                            s.bg(Palette::surface_elevated())
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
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
                                                                    this.forget_table(&qid_close);
                                                                }
                                                                this.reload_meta_only(cx);
                                                                this.sync_active_tab_ui_state(
                                                                    window, cx,
                                                                );
                                                                let next_qid =
                                                                    this.active_queue_id();
                                                                if !next_qid.is_empty() {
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
                                    .when(has_next_tab && !is_active && !next_is_active, |el| {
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
                                            .cursor_default()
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
                                                this.open_settings_and_refresh_review(cx);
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
                                                    .cursor_default()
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
                                .debug_selector(|| "btn-tab-scroll-right".to_owned())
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
                                    btn.cursor_default()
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
                            .debug_selector(|| "btn-new-tab".to_owned())
                            .flex_shrink_0()
                            .mb(px(2.0))
                            .ml(px(4.0))
                            .w(px(ADD_TAB_SIZE))
                            .h(px(ADD_TAB_SIZE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_default()
                            .hover(|s| s.bg(Palette::tab_hover()))
                            .tooltip(shell_tooltip("New independent resource tab"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.persist_selected_ids();
                                this.settings.settings_open = false;
                                this.library_view_active = false;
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
                                this.reload_meta_only(cx);
                                this.sync_active_tab_ui_state(window, cx);
                            }))
                            .child(lucide_icon(IconName::Plus, 14.0, Palette::muted())),
                    )
                    .child(
                        titlebar_drag_space("titlebar-drag-trailing", macos)
                            .min_w(px(48.0))
                            .flex_grow(1.0),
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
                                .debug_selector(|| "btn-open-settings-tab-top".to_owned())
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(7.0))
                                .cursor_default()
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
                                    this.open_settings_and_refresh_review(cx);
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
            .when(!macos, |el| {
                el.child(self.render_window_controls(window, cx))
            })
    }

}

#[cfg(test)]
mod tests {
    use super::reorder_tab_ids;

    fn ids(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn reorder_tab_ids_moves_tabs_and_skips_noops() {
        let ordered = ids(&["a", "b", "c"]);
        assert_eq!(reorder_tab_ids(&ordered, "a", "b", true), None);
        assert_eq!(
            reorder_tab_ids(&ordered, "a", "b", false),
            Some(ids(&["b", "a", "c"]))
        );
        assert_eq!(
            reorder_tab_ids(&ordered, "a", "c", false),
            Some(ids(&["b", "c", "a"]))
        );
        assert_eq!(reorder_tab_ids(&ordered, "c", "b", false), None);
        assert_eq!(
            reorder_tab_ids(&ordered, "c", "b", true),
            Some(ids(&["a", "c", "b"]))
        );
        assert_eq!(
            reorder_tab_ids(&ordered, "c", "a", true),
            Some(ids(&["c", "a", "b"]))
        );
        assert_eq!(reorder_tab_ids(&ordered, "b", "b", true), None);
        assert_eq!(reorder_tab_ids(&ordered, "missing", "b", true), None);
        assert_eq!(reorder_tab_ids(&ids(&["a"]), "a", "a", false), None);
    }
}
