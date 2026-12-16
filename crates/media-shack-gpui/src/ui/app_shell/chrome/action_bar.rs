use super::super::edit_view::WorkspaceDrag;
use super::super::helpers::*;
use super::super::MediaShackApp;
use crate::models::TabType;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    /// The header and empty workspace differ only in available space. Share
    /// ordering, icons, semantics, focus treatment, and the action itself.
    pub(in crate::ui) fn workspace_mode_rail(
        &self,
        empty: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_mode = self.active_tab().map(|tab| tab.tab_type);
        let prefix = if empty { "empty-mode" } else { "mode" };
        let modes = [
            (TabType::Explore, "Explore"),
            (TabType::Encode, "Transcode"),
            (TabType::Playground, "Playground"),
            (TabType::Edit, "Edit"),
            (TabType::Organize, "Organize"),
            (TabType::Repair, "Repair"),
        ];
        let track = if empty {
            seg_track_bar().justify_center().max_w_full()
        } else {
            seg_track().flex_shrink_0()
        };
        track
            .id(if empty {
                "empty-mode-picker"
            } else {
                "tab-mode-switcher"
            })
            .tab_group()
            .role(Role::TabList)
            .aria_label(if empty {
                "Empty workspace mode"
            } else {
                "Tab action mode"
            })
            .children(modes.into_iter().map(|(mode, label)| {
                let selected = active_mode == Some(mode);
                let show_label = !compact || selected;
                let high_contrast = selected && Palette::is_high_contrast();
                segmented::seg_option_base(
                    SharedString::from(format!("{prefix}-{label}")),
                    selected,
                    false,
                    cx.listener(move |app, _, _, cx| app.switch_active_tab_mode(mode, cx)),
                )
                .when(matches!(mode, TabType::Edit | TabType::Playground), |el| {
                    el.on_drop(cx.listener(move |app, drag: &WorkspaceDrag, window, cx| {
                        app.accept_workspace_drag(
                            drag,
                            None,
                            mode == TabType::Playground,
                            window,
                            cx,
                        );
                    }))
                })
                .debug_selector(|| format!("{prefix}-{label}"))
                .role(Role::Tab)
                .aria_label(label)
                .aria_selected(selected)
                .tooltip(shell_tooltip(mode_full_label(mode)))
                .gap(px(5.0))
                .h(px(28.0))
                .px(px(if compact { 7.0 } else { 9.0 }))
                .rounded(px(6.0))
                .when(high_contrast, |el| {
                    el.bg(Palette::accent()).text_color(Palette::accent_fg())
                })
                .child(lucide_icon(
                    mode_icon_name(mode),
                    13.0,
                    if high_contrast {
                        Palette::accent_fg()
                    } else if selected {
                        mode_accent_color(mode)
                    } else {
                        Palette::muted()
                    },
                ))
                .when(show_label, |el| el.child(label))
            }))
    }

    pub(in crate::ui) fn render_action_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let active_mode = active_tab
            .as_ref()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);
        let is_running = active_tab.as_ref().map(|t| t.is_running).unwrap_or(false);
        let rows_ready = self.active_rows().is_some();
        let sel_count = if rows_ready {
            self.selected_ids.len()
        } else {
            0
        };
        let label_threshold = if sel_count > 0 || is_running {
            1120.0
        } else {
            970.0
        };
        let compact = f32::from(window.viewport_size().width) < label_threshold;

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
                    .child(self.workspace_mode_rail(false, compact, cx))
                    .when(active_mode != TabType::Edit, |el| el.child(div().w(px(1.0)).h(px(20.0)).bg(Palette::border())))
                    .when(active_mode != TabType::Edit, |el| el.child(add_media_segmented_group(
                        "btn-add-files",
                        "btn-add-folder",
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.trigger_add_files(cx);
                        }),
                        cx.listener(|this, _, _, cx| {
                            this.trigger_add_folder(cx);
                        }),
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("btn-forward-tab")
                            .debug_selector(|| "btn-forward-tab".into())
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
                                    "Open {sel_count} selected item{} in Playground or forward to another tab",
                                    if sel_count == 1 { "" } else { "s" }
                                )
                            } else {
                                "Select items to forward to another tab".to_string()
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.selected_ids.is_empty() {
                                    this.forward_selected();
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
                    .when(sel_count > 0, |el| {
                        el.child(
                            div()
                                .id("btn-delete-selected")
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .px(px(6.0))
                                .h(px(28.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .hover(|s| s.bg(Palette::danger().opacity(0.22)))
                                .text_xs()
                                .text_color(Palette::danger())
                                .tooltip(shell_tooltip(format!(
                                    "Delete {sel_count} selected source video{} (Trash or Permanent)",
                                    if sel_count == 1 { "" } else { "s" }
                                )))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let ids: Vec<String> =
                                        this.selected_ids.iter().cloned().collect();
                                    if !ids.is_empty() {
                                        this.open_delete_source_modal(ids, cx);
                                    }
                                }))
                                .child(lucide_icon(IconName::Trash, 14.0, Palette::danger()))
                                .child(format!("{sel_count}")),
                        )
                    })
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
                    .when(
                        active_mode == TabType::Encode
                            && !self.transcode.queue_view_active
                            && !self.transcode.stats_view_active,
                        |el| {
                            let qid = active_tab.as_ref().map(|tab| tab.id.clone());
                            let qid_start = qid.clone();
                            let reason = if self.transcode.queue_launch_in_flight {
                                Some("Preparing selected videos and output paths")
                            } else if self.transcode.pending_cleanup_consent.is_some() {
                                Some("Review source cleanup first")
                            } else if !rows_ready {
                                Some("Waiting for the video list")
                            } else {
                                None
                            };
                            let add_disabled = reason.or(if sel_count == 0 {
                                Some("Select one or more videos to add to the queue")
                            } else {
                                None
                            });
                            let can_start_waiting = !is_running
                                && !self.has_paused_waiting_jobs()
                                && self.filter.cached_ready_count > 0;
                            let start_disabled = reason.or(if sel_count == 0 && !can_start_waiting {
                                Some("Select videos to start encoding, or resume a paused queue")
                            } else {
                                None
                            });
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .gap(px(4.0))
                                    .child(modal_btn_when(
                                        "btn-add-to-queue",
                                        "Add to Queue",
                                        false,
                                        add_disabled,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(id) = &qid {
                                                let selected: Vec<_> = this.selected_ids.iter().cloned().collect();
                                                this.run_admit_jobs_with_consent(id, &selected, None, false, cx);
                                            }
                                        }),
                                    ))
                                    .child(modal_btn_when(
                                        "btn-start-queue",
                                        "Start",
                                        true,
                                        start_disabled,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(id) = &qid_start {
                                                let selected: Vec<_> = this.selected_ids.iter().cloned().collect();
                                                if selected.is_empty() {
                                                    this.run_start_queue_with_consent(id, None, cx);
                                                } else {
                                                    this.run_enqueue_with_consent(id, &selected, None, cx);
                                                }
                                            }
                                        }),
                                    )),
                            )
                        },
                    )
                    .child(
                        div()
                            .id("btn-toggle-sidebar")
                            .debug_selector(|| "btn-toggle-sidebar".to_owned())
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
}
