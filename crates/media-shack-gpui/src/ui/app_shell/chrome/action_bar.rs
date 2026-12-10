use super::super::helpers::*;
use super::super::state::*;
use super::super::MediaShackApp;
use crate::models::TabType;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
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
            (TabType::Playground, "Playground", IconName::LayoutGrid),
            (TabType::Edit, "Edit", IconName::SlidersHorizontal),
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
                                            if mode == TabType::Playground {
                                                this.playground_ensure_default_source(cx);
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

}
