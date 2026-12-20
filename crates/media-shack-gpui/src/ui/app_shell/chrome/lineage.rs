use super::super::helpers::*;
use super::super::MediaShackApp;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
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
        let count_summary = if self.loading_tab_id.is_some() && self.active_rows().is_none() {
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
                                if this.is_rescanning {
                                    this.cancel_delta_rescan(cx);
                                } else {
                                    this.start_delta_rescan(qid_for_rescan.clone(), None, cx);
                                }
                            }))
                            .child(lucide_icon(
                                if self.is_rescanning { IconName::X } else { IconName::RotateCcw },
                                12.0,
                                if self.is_rescanning {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .child(if self.is_rescanning {
                                "Stop rescan"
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
                                                        if this.is_rescanning {
                                                            this.cancel_delta_rescan(cx);
                                                        } else {
                                                            this.start_delta_rescan(
                                                                qid_row.clone(),
                                                                Some(src_path.clone()),
                                                                cx,
                                                            );
                                                        }
                                                    }))
                                                    .child(lucide_icon(
                                                        if is_rescanning { IconName::X } else { IconName::RotateCcw },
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
        if self.settings.settings_open || self.library_view_active {
            return None;
        }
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
        let size_label = if self.loading_tab_id.is_some() && self.active_rows().is_none() {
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h_full()
                        .max_w(px(460.0))
                        .min_w_0()
                        .child({
                            let lineage_open = self.lineage_popover_open;
                            status_bar_btn("btn-status-lineage", lineage_open)
                                .flex_shrink(1.0)
                                .min_w_0()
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
                    .w(px(520.0))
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
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Sources"),
                                    )
                                    .when(sources.len() > 1, |el| {
                                        el.child(div().text_color(Palette::muted()).child(format!(
                                            "{} sources · {}",
                                            sources.len(),
                                            format_bytes(total_bytes)
                                        )))
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(add_media_segmented_group(
                                        "btn-pop-add-files",
                                        "btn-pop-add-folder",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.lineage_popover_open = false;
                                            this.trigger_add_files(cx);
                                        }),
                                        cx.listener(|this, _, _, cx| {
                                            this.lineage_popover_open = false;
                                            this.trigger_add_folder(cx);
                                        }),
                                    ))
                                    .when(sources.len() > 1, |el| {
                                        el.child(
                                            div()
                                                .id("btn-pop-rescan-all")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(5.0))
                                                .h(px(30.0))
                                                .px(px(10.0))
                                                .rounded(px(8.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::text())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.is_rescanning {
                                                        this.cancel_delta_rescan(cx);
                                                    } else {
                                                        this.start_delta_rescan(qid_rescan_all.clone(), None, cx);
                                                    }
                                                }))
                                                .child(lucide_icon(
                                                    if is_rescanning {
                                                        IconName::X
                                                    } else {
                                                        IconName::RotateCcw
                                                    },
                                                    13.0,
                                                    Palette::muted(),
                                                ))
                                                .child(if is_rescanning {
                                                    "Stop rescan"
                                                } else {
                                                    "Rescan All"
                                                }),
                                        )
                                    }),
                            ),
                    )
                    // Scrollable sources list
                    .child(
                        div()
                            .id("status-lineage-pop-list")
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .px(px(10.0))
                            .py(px(6.0))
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
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if this.is_rescanning {
                                                                this.cancel_delta_rescan(cx);
                                                            } else {
                                                                this.start_delta_rescan(
                                                                    qid_row.clone(),
                                                                    Some(src_path.clone()),
                                                                    cx,
                                                                );
                                                            }
                                                        }))
                                                        .child(lucide_icon(
                                                            if is_rescanning { IconName::X } else { IconName::RotateCcw },
                                                            11.0,
                                                            if is_rescanning {
                                                                Palette::accent_text()
                                                            } else {
                                                                Palette::muted()
                                                            },
                                                        ))
                                                        .child(if is_rescanning { "Stop" } else { "Rescan" }),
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

}
