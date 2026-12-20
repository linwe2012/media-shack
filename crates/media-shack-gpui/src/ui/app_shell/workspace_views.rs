use super::edit_view::WorkspaceDrag;
use crate::ui::components::motion::{Entrance, Motion};
use gpui_kit::component::scroll::ScrollableElement;
use super::filters::ColFilterColumn;
use super::helpers::*;
use super::state::*;
use super::navigation::{rows_phase, RowsPhase};
use super::MediaShackApp;
use crate::db::JobRowSummary;
use crate::models::{JobStatus, TabType};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};

fn explore_savings_rates(codec: &str) -> Option<(f64, f64)> {
    let c = codec.trim().to_ascii_uppercase();
    if c.is_empty() {
        return None;
    }
    match c.as_str() {
        "H264" | "AVC1" => Some((0.35, 0.55)),
        "PRORES" => Some((0.65, 0.85)),
        "MPEG2VIDEO" | "MPEG2" | "MPEG4" | "MSMPEG4V3" | "VC1" | "WMV1" | "WMV2" | "WMV3"
        | "VP8" | "MJPEG" | "XVID" | "DIVX" | "MPEG1VIDEO" | "FLV1" | "THEORA" => {
            Some((0.40, 0.65))
        }
        "VP9" => Some((0.10, 0.25)),
        "HEVC" | "H265" | "AV1" => Some((0.0, 0.0)),
        _ => Some((0.25, 0.45)),
    }
}

fn explore_codec_bucket_color(bucket: &str) -> Rgba {
    match bucket {
        "HEVC" => Palette::ok(),
        "AV1" => Palette::accent(),
        "H.264" => Palette::warn(),
        "ProRes" => Palette::compare_b(),
        "VP9" => Palette::compare_a(),
        "Legacy" => Palette::danger(),
        "Unprobed" => Palette::muted(),
        _ => Palette::muted(),
    }
}

impl MediaShackApp {
    pub(in crate::ui) fn metric_bar_ratio_and_color(&self, job: &JobRowSummary) -> Option<(f32, Rgba)> {
        match self.transcode.metric_bar_kind {
            MetricBarKind::Off => None,
            MetricBarKind::Size => {
                let max_b = self.filter.cached_max_bytes.max(1) as f64;
                let ratio = ((job.effective_bytes() as f64) / max_b).clamp(0.04, 1.0) as f32;
                Some((ratio, Palette::accent()))
            }
            MetricBarKind::Bitrate => {
                let br = job.bitrate_mbps().unwrap_or(0.0);
                if br <= 0.0 {
                    return Some((0.0, Palette::warn()));
                }
                let ratio = (br / self.filter.cached_max_bitrate.max(0.1)).clamp(0.04, 1.0) as f32;
                Some((ratio, Palette::warn()))
            }
            MetricBarKind::Duration => {
                let d = job.duration_secs.unwrap_or(0.0);
                if d <= 0.0 {
                    return Some((0.0, Palette::ok()));
                }
                let ratio = (d / self.filter.cached_max_duration.max(0.1)).clamp(0.04, 1.0) as f32;
                Some((ratio, Palette::ok()))
            }
        }
    }

    pub(in crate::ui) fn render_virtualized_table(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered_count = self.filter.cached_filtered_indices.len();
        let active_mode = self
            .active_tab()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);
        let tbl_fs_u8 = self.settings.ui_settings.table_font_size.clamp(9, 16);
        let sub_fs = px((tbl_fs_u8.saturating_sub(1)).max(9) as f32);
        let all_filtered_checked = filtered_count > 0
            && self.selected_ids.len() >= filtered_count
            && self
                .active_rows()
                .map(|rows| {
                    self.filter.cached_filtered_indices.iter().all(|&ix| {
                        rows.get(ix)
                            .map(|j| self.selected_ids.contains(&j.id))
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
        let some_filtered_checked = !all_filtered_checked
            && filtered_count > 0
            && !self.selected_ids.is_empty()
            && self
                .active_rows()
                .map(|rows| {
                    self.filter.cached_filtered_indices.iter().any(|&ix| {
                        rows.get(ix)
                            .map(|j| self.selected_ids.contains(&j.id))
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
        let sort_icon = |asc: SortBy, desc: SortBy| -> Option<IconName> {
            if self.filter.sort_by == asc {
                Some(IconName::ChevronUp)
            } else if self.filter.sort_by == desc {
                Some(IconName::ChevronDown)
            } else {
                None
            }
        };
        let vcols = self.transcode.video_col_widths;
        let is_video_resizing = self.transcode.video_resizing_col.is_some();
        let make_resize_handle = |col_key: &'static str, cur_w: f32, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("vl-col-res-{col_key}")))
                .w(px(6.0))
                .h(px(16.0))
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
                            this.transcode.video_col_widths = VideoListColWidths::default();
                            this.transcode.video_resizing_col = None;
                            this.persist_ui_filters();
                        } else {
                            this.transcode.video_resizing_col =
                                Some((col_key, f32::from(ev.position.x), cur_w));
                        }
                        cx.notify();
                    }),
                )
                .child(div().w(px(1.0)).h(px(11.0)).bg(Palette::border_strong()))
        };

        let open_col_flt = self.open_col_filter();
        let col_flt_btn = |col: ColFilterColumn, id: &'static str, cx: &mut Context<Self>| {
            let active = self.is_col_filter_active(col) || open_col_flt == Some(col);
            div()
                .id(id)
                .flex_shrink_0()
                .w(px(16.0))
                .h(px(16.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if active {
                    Palette::accent_soft()
                } else {
                    rgba(0x00000000)
                })
                .hover(|s| s.bg(Palette::hover_bg()))
                .tooltip(shell_tooltip("Filter column"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_col_filter(col);
                    cx.notify();
                }))
                .child(lucide_icon(
                    IconName::SlidersHorizontal,
                    10.0,
                    if active {
                        Palette::accent_text()
                    } else {
                        Palette::muted()
                    },
                ))
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .rounded(px(12.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .overflow_hidden()
            .when(is_video_resizing, |el| {
                el.on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if let Some((col_key, start_x, start_w)) = this.transcode.video_resizing_col {
                        let dx = f32::from(ev.position.x) - start_x;
                        let next = (start_w + dx).round();
                        match col_key {
                            "codec" => this.transcode.video_col_widths.codec = next.clamp(48.0, 180.0),
                            "res" => this.transcode.video_col_widths.res = next.clamp(64.0, 220.0),
                            "dur" => this.transcode.video_col_widths.dur = next.clamp(44.0, 180.0),
                            "size" => this.transcode.video_col_widths.size = next.clamp(52.0, 180.0),
                            "bitrate" => this.transcode.video_col_widths.bitrate = next.clamp(56.0, 200.0),
                            "status" => this.transcode.video_col_widths.status = next.clamp(76.0, 280.0),
                            "actions" => this.transcode.video_col_widths.actions = next.clamp(68.0, 180.0),
                            _ => {}
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.transcode.video_resizing_col.take().is_some() {
                            this.persist_ui_filters();
                            cx.notify();
                        }
                    }),
                )
            })
            .child(
                // Fixed Table Header matching original Media Shack column order:
                // Checkbox | File | Codec | Resolution | Duration | Size | Bitrate | Status | Actions
                div()
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(26.0))
                    .px(px(10.0))
                    .gap(px(6.0))
                    .bg(Palette::surface_elevated())
                    .border_b_1()
                    .border_color(Palette::border())
                    .text_size(sub_fs)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::muted())
                    .child(
                        div()
                            .w(px(22.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id("hdr-chk-all")
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.5))
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(if all_filtered_checked || some_filtered_checked {
                                        Palette::accent()
                                    } else {
                                        Palette::border_strong()
                                    })
                                    .bg(if all_filtered_checked || some_filtered_checked {
                                        Palette::accent()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(rows) = this.active_rows().cloned() {
                                            if all_filtered_checked || some_filtered_checked {
                                                for &ix in &this.filter.cached_filtered_indices {
                                                    if let Some(job) = rows.get(ix) {
                                                        this.selected_ids.remove(&job.id);
                                                    }
                                                }
                                            } else {
                                                for &ix in &this.filter.cached_filtered_indices {
                                                    if let Some(job) = rows.get(ix) {
                                                        this.selected_ids.insert(job.id.clone());
                                                    }
                                                }
                                            }
                                            this.persist_selected_ids();
                                            cx.notify();
                                        }
                                    }))
                                    .when(all_filtered_checked, |el| {
                                        el.child(lucide_icon(
                                            IconName::Check,
                                            10.5,
                                            Palette::accent_fg(),
                                        ))
                                    })
                                    .when(some_filtered_checked, |el| {
                                        el.child(
                                            div()
                                                .w(px(8.0))
                                                .h(px(2.0))
                                                .rounded_full()
                                                .bg(Palette::accent_fg()),
                                        )
                                    }),
                            ),
                    )
                    .when(self.transcode.show_row_num_col, |el| {
                        el.child(
                            div()
                                .w(px(24.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child("#"),
                        )
                    })
                    .when(self.transcode.show_preview_col, |el| {
                        el.child(
                            div()
                                .w(px(76.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child("Preview"),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("hdr-name")
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(Palette::text()))
                                    .when(
                                        matches!(self.filter.sort_by, SortBy::NameAsc | SortBy::NameDesc),
                                        |el| el.text_color(Palette::text()),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filter.sort_by = this.filter.sort_by.toggle(SortBy::NameAsc, SortBy::NameDesc);
                                        this.persist_ui_filters();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(match active_mode {
                                        TabType::Explore => "File & Triage",
                                        TabType::Edit => "Edit Clip",
                                        TabType::Organize => "Collection File",
                                        TabType::Repair => "Damaged Clip",
                                        TabType::Encode => "File",
                                        TabType::Playground => "Sample Clip",
                                    })
                                    .when_some(sort_icon(SortBy::NameAsc, SortBy::NameDesc), |el, ic| {
                                        el.child(lucide_icon(ic, 11.0, Palette::accent_text()))
                                    }),
                            )
                            .child(col_flt_btn(ColFilterColumn::File, "hdr-flt-name", cx)),
                    )
                    .when(self.transcode.show_codec_col, |el| {
                        el.child(
                            div()
                                .w(px(vcols.codec))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("hdr-codec")
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(Palette::text()))
                                        .when(
                                            matches!(self.filter.sort_by, SortBy::CodecAsc | SortBy::CodecDesc),
                                            |el| el.text_color(Palette::text()),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.sort_by = this.filter.sort_by.toggle(SortBy::CodecAsc, SortBy::CodecDesc);
                                            this.persist_ui_filters();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child("Codec")
                                        .when_some(sort_icon(SortBy::CodecAsc, SortBy::CodecDesc), |el, ic| {
                                            el.child(lucide_icon(ic, 11.0, Palette::accent_text()))
                                        }),
                                )
                                .child(col_flt_btn(ColFilterColumn::Codec, "hdr-flt-codec", cx))
                                .child(make_resize_handle("codec", vcols.codec, cx)),
                        )
                    })
                    .when(self.transcode.show_res_col, |el| {
                        el.child(
                            div()
                                .w(px(vcols.res))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("hdr-res")
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(Palette::text()))
                                        .when(
                                            matches!(self.filter.sort_by, SortBy::ResAsc | SortBy::ResDesc),
                                            |el| el.text_color(Palette::text()),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.sort_by = this.filter.sort_by.toggle(SortBy::ResDesc, SortBy::ResAsc);
                                            this.persist_ui_filters();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child("Resolution")
                                        .when_some(sort_icon(SortBy::ResAsc, SortBy::ResDesc), |el, ic| {
                                            el.child(lucide_icon(ic, 11.0, Palette::accent_text()))
                                        }),
                                )
                                .child(col_flt_btn(ColFilterColumn::Resolution, "hdr-flt-res", cx))
                                .child(make_resize_handle("res", vcols.res, cx)),
                        )
                    })
                    .when(self.transcode.show_dur_col, |el| {
                        let dur_sorted =
                            matches!(self.filter.sort_by, SortBy::DurationAsc | SortBy::DurationDesc);
                        let dur_tight = vcols.dur < 62.0 || dur_sorted;
                        el.child(
                            div()
                                .w(px(vcols.dur))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("hdr-dur")
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .tooltip(shell_tooltip("Duration"))
                                        .hover(|s| s.text_color(Palette::text()))
                                        .when(dur_sorted, |el| el.text_color(Palette::text()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.sort_by =
                                                this.filter.sort_by.toggle(SortBy::DurationDesc, SortBy::DurationAsc);
                                            this.persist_ui_filters();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(if dur_tight {
                                            lucide_icon(IconName::Clock, 12.5, Palette::text())
                                                .into_any_element()
                                        } else {
                                            "Duration".into_any_element()
                                        })
                                        .when_some(
                                            sort_icon(SortBy::DurationAsc, SortBy::DurationDesc),
                                            |el, ic| el.child(lucide_icon(ic, 11.0, Palette::accent_text())),
                                        ),
                                )
                                .child(col_flt_btn(ColFilterColumn::Duration, "hdr-flt-dur", cx))
                                .child(make_resize_handle("dur", vcols.dur, cx)),
                        )
                    })
                    .when(self.transcode.show_size_col, |el| {
                        el.child(
                            div()
                                .w(px(vcols.size))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .id("hdr-size")
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(3.0))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(Palette::text()))
                                        .when(
                                            matches!(self.filter.sort_by, SortBy::SizeAsc | SortBy::SizeDesc),
                                            |el| el.text_color(Palette::text()),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.sort_by = this.filter.sort_by.toggle(SortBy::SizeDesc, SortBy::SizeAsc);
                                            this.persist_ui_filters();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .when_some(sort_icon(SortBy::SizeAsc, SortBy::SizeDesc), |el, ic| {
                                            el.child(lucide_icon(ic, 11.0, Palette::accent_text()))
                                        })
                                        .child("Size"),
                                )
                                .child(col_flt_btn(ColFilterColumn::Size, "hdr-flt-size", cx))
                                .child(make_resize_handle("size", vcols.size, cx)),
                        )
                    })
                    .when(self.transcode.show_bitrate_col, |el| {
                        el.child(
                            div()
                                .w(px(vcols.bitrate))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .id("hdr-br")
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(3.0))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(Palette::text()))
                                        .when(
                                            matches!(self.filter.sort_by, SortBy::BitrateAsc | SortBy::BitrateDesc),
                                            |el| el.text_color(Palette::text()),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.filter.sort_by =
                                                this.filter.sort_by.toggle(SortBy::BitrateDesc, SortBy::BitrateAsc);
                                            this.persist_ui_filters();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .when_some(
                                            sort_icon(SortBy::BitrateAsc, SortBy::BitrateDesc),
                                            |el, ic| el.child(lucide_icon(ic, 11.0, Palette::accent_text())),
                                        )
                                        .child("Bitrate"),
                                )
                                .child(col_flt_btn(ColFilterColumn::Bitrate, "hdr-flt-br", cx))
                                .child(make_resize_handle("bitrate", vcols.bitrate, cx)),
                        )
                    })
                    .when(active_mode == TabType::Explore || self.transcode.show_status_col, |el| {
                        el.child(
                            div()
                                .w(if active_mode == TabType::Explore {
                                    px(236.0)
                                } else {
                                    px(vcols.status)
                                })
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(if active_mode == TabType::Explore {
                                    "Triage Actions"
                                } else {
                                    "Status"
                                })
                                .when(active_mode != TabType::Explore, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.0))
                                            .child(col_flt_btn(
                                                ColFilterColumn::Status,
                                                "hdr-flt-status",
                                                cx,
                                            ))
                                            .child(make_resize_handle("status", vcols.status, cx)),
                                    )
                                }),
                        )
                    })
                    .when(active_mode != TabType::Explore, |el| {
                        el.child(
                            div()
                                .w(px(vcols.actions))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(3.0))
                                .whitespace_nowrap()
                                .child("Actions")
                                .child(make_resize_handle("actions", vcols.actions, cx)),
                        )
                    }),
            )
            .when(filtered_count == 0, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_1()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(10.0))
                        .p(px(24.0))
                        .child(lucide_icon(IconName::Search, 24.0, Palette::muted()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("No files match your active filters"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Adjust filter rules or reset filters to see all clips in this tab."),
                        )
                        .child(
                            div()
                                .id("btn-empty-reset-filters")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(Palette::accent())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::accent_fg())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_all_filters();
                                    this.filter.explore_filter = ExploreFilter::All;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }))
                                .child("Reset Filters"),
                        ),
                )
            })
            .when(filtered_count > 0, |el| {
                el.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                // Native GPU Virtualized List reading compact in-memory `JobRowSummary` rows
                uniform_list(
                    "virtual-file-table",
                    filtered_count,
                    cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                        if this.transcode.show_preview_col {
                            this.schedule_posters_debounced(range.clone(), cx);
                        }
                        let Some(meta) = this.meta.as_ref() else {
                            return Vec::new();
                        };
                        let Some(rows) = this.active_rows() else {
                            return Vec::new();
                        };
                        let mut runnable_order: Vec<&JobRowSummary> = rows
                            .iter()
                            .filter(|row| row.status != JobStatus::Listed)
                            .collect();
                        runnable_order.sort_by(|a, b| {
                            a.position
                                .cmp(&b.position)
                                .then_with(|| a.created_at.cmp(&b.created_at))
                                .then_with(|| a.id.cmp(&b.id))
                        });
                        let run_rank: HashMap<&str, usize> = runnable_order
                            .iter()
                            .enumerate()
                            .map(|(index, row)| (row.id.as_str(), index + 1))
                            .collect();
                        let mut variants_by_source: HashMap<String, Vec<&JobRowSummary>> = HashMap::new();
                        for candidate in &runnable_order {
                            variants_by_source
                                .entry(candidate.source_path.clone())
                                .or_default()
                                .push(candidate);
                        }
                        let mut variant_labels: HashMap<String, String> = HashMap::new();
                        for variants in variants_by_source.values_mut() {
                            variants.sort_by_key(|candidate| {
                                run_rank.get(candidate.id.as_str()).copied().unwrap_or(usize::MAX)
                            });
                            if variants.len() > 1 {
                                let count = variants.len();
                                for (index, candidate) in variants.iter().enumerate() {
                                    let rank = run_rank.get(candidate.id.as_str()).copied().unwrap_or(index + 1);
                                    variant_labels.insert(
                                        candidate.id.clone(),
                                        format!("#{rank} · Variant {}/{}", index + 1, count),
                                    );
                                }
                            }
                        }
                        let tbl_fs_u8 = this.settings.ui_settings.table_font_size.clamp(9, 16);
                        let cell_fs = px(tbl_fs_u8 as f32);
                        let sub_fs = px((tbl_fs_u8.saturating_sub(1)).max(9) as f32);
                        let base_h = (tbl_fs_u8 as f32 * 2.6 + 6.0).clamp(30.0, 44.0);
                        let row_h = px(if this.transcode.show_preview_col { base_h.max(48.0) } else { base_h });
                        let show_row_num = this.transcode.show_row_num_col;
                        let show_preview = this.transcode.show_preview_col;
                        let show_codec = this.transcode.show_codec_col;
                        let show_res = this.transcode.show_res_col;
                        let show_dur = this.transcode.show_dur_col;
                        let show_size = this.transcode.show_size_col;
                        let show_bitrate = this.transcode.show_bitrate_col;
                        let show_status = this.transcode.show_status_col;
                        let vcols = this.transcode.video_col_widths;
                        let active_mode = this
                            .active_tab()
                            .map(|t| t.tab_type)
                            .unwrap_or(TabType::Encode);
                        let protected_set: HashSet<&str> = meta
                            .protected_sources
                            .iter()
                            .map(String::as_str)
                            .collect();
                        let decisions = &meta.job_decisions;

                        range
                            .filter_map(|ix| {
                                let job_ix = *this.filter.cached_filtered_indices.get(ix)?;
                                Some((ix, job_ix, rows.get(job_ix)?))
                            })
                            .map(|(row_idx, job_ix, job)| {
                                let id = job.id.clone();
                                let fname = job.filename_ref().to_string();
                                let rel_path = job.source_rel_path.clone();
                                let variant_label = variant_labels.get(&job.id).cloned();
                                let codec = if job.video_codec.is_empty() {
                                    "—".to_string()
                                } else {
                                    job.video_codec.clone()
                                };
                                let (codec_bg, codec_fg) = codec_pill_colors(&codec);
                                let res = job.resolution_label();
                                let dur = format_duration(job.duration_secs);
                                let br = format_bitrate(job.bitrate_mbps());
                                let size_str = format_bytes(job.effective_bytes());
                                let decision = decisions
                                    .get(&id)
                                    .map(String::as_str)
                                    .unwrap_or("unreviewed");
                                let is_dec_protected = decision == "protected";
                                let is_dec_balanced = decision == "compress_balanced";
                                let is_dec_compact = decision == "compress_compact";
                                let is_dec_repair = decision == "repair";
                                let is_prot = protected_set.contains(job.source_path.as_str())
                                    || is_dec_protected;
                                let is_checked = this.selected_ids.contains(&id);
                                let is_active_row =
                                    this.selected_job_id.as_deref() == Some(id.as_str());
                                let status = job.status;
                                let poster_path = if show_preview {
                                    this.preview.poster_cache_paths
                                        .get(&job.source_path)
                                        .cloned()
                                } else {
                                    None
                                };

                                let id_chk = id.clone();
                                let id_row = id.clone();
                                let id_rctx = id.clone();
                                let id_prot = id.clone();
                                let id_bal = id.clone();
                                let id_cmp = id.clone();
                                let id_rep = id.clone();

                                div()
                                    .id(SharedString::from(format!("vrow-{id}")))
                                    .when(active_mode == TabType::Encode, |el| {
                                        let ids = if this.selected_ids.contains(&id) {
                                            let mut ids = vec![id.clone()];
                                            ids.extend(this.selected_ids.iter().filter(|other| *other != &id).cloned());
                                            ids
                                        } else { vec![id.clone()] };
                                        el.on_drag(WorkspaceDrag::Jobs { tab: this.active_queue_id(), ids }, WorkspaceDrag::preview)
                                    })
                                    .debug_selector(|| format!("vrow-{id}"))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .w_full()
                                    .h(row_h)
                                    .px(px(10.0))
                                    .gap(px(6.0))
                                    .border_b_1()
                                    .border_color(Palette::border())
                                    .cursor_pointer()
                                    .bg(if is_checked || is_active_row {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .when(!is_checked && !is_active_row, |el| {
                                        el.hover(|s| s.bg(Palette::hover_bg()))
                                    })
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            this.open_tab_job_context_menu(
                                                ev.position,
                                                id_rctx.clone(),
                                                Some(job_ix),
                                                window,
                                                cx,
                                            );
                                        }),
                                    )
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                        if ev.modifiers().shift {
                                            this.toggle_filtered_job_selection(&id_row, true);
                                        }
                                        this.selected_job_id = Some(id_row.clone());
                                        this.selected_job_index = Some(job_ix);
                                        this.sidebar_tab = SidebarTab::JobDetails;
                                        this.ensure_detail_job_loaded(&id_row, cx);
                                        this.sync_inline_preview_for_selected(cx);
                                        cx.notify();
                                    }))

                                    // Checkbox cell (exact 22px wrapper matching header)
                                    .child(
                                        div()
                                            .w(px(22.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("chk-{id}")))
                                                    .debug_selector(|| format!("chk-{id}"))
                                                    .w(px(18.0))
                                                    .h(px(18.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(5.0))
                                                    .border_1()
                                                    .border_color(if is_checked {
                                                        Palette::accent()
                                                    } else {
                                                        Palette::border_strong()
                                                    })
                                                    .bg(if is_checked {
                                                        Palette::accent()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.toggle_filtered_job_selection(&id_chk, ev.modifiers().shift);
                                                        this.selected_job_id = Some(id_chk.clone());
                                                        this.selected_job_index = Some(job_ix);
                                                        cx.notify();
                                                    }))
                                                    .when(is_checked, |el| {
                                                        el.child(lucide_icon(
                                                            IconName::Check,
                                                            11.0,
                                                            Palette::accent_fg(),
                                                        ))
                                                    }),
                                            ),
                                    )
                                    .when(show_row_num, |el| {
                                        el.child(
                                            div()
                                                .w(px(24.0))
                                                .flex_shrink_0()
                                                .text_size(sub_fs)
                                                .text_color(Palette::muted())
                                                .whitespace_nowrap()
                                                .child(format!("{}", row_idx + 1)),
                                        )
                                    })
                                    .when(show_preview, |el| {
                                        el.child(
                                            div()
                                                .w(px(76.0))
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .w(px(68.0))
                                                        .h(px(38.0))
                                                        .rounded(px(5.0))
                                                        .overflow_hidden()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .when_some(poster_path.clone(), |box_el, p| {
                                                            box_el.child(
                                                                img(this.backend.image_source_for_path(p))
                                                                    .w_full()
                                                                    .h_full()
                                                                    .object_fit(ObjectFit::Cover),
                                                            )
                                                        })
                                                        .when(poster_path.is_none(), |box_el| {
                                                            let failed_poster = !job.source_path.starts_with("mock://")
                                                                && this.preview.poster_error_by_source.contains_key(&job.source_path);
                                                            if failed_poster {
                                                                let sp_retry = job.source_path.clone();
                                                                let dur_retry = job.duration_secs;
                                                                box_el.child(
                                                                    div()
                                                                        .id(SharedString::from(format!("row-poster-retry-{id}")))
                                                                        .size_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                                            cx.stop_propagation();
                                                                        })
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            cx.stop_propagation();
                                                                            this.retry_poster_for_source(
                                                                                sp_retry.clone(),
                                                                                dur_retry,
                                                                                cx,
                                                                            );
                                                                        }))
                                                                        .child(lucide_icon(
                                                                            IconName::RotateCcw,
                                                                            12.0,
                                                                            Palette::warn(),
                                                                        )),
                                                                )
                                                            } else {
                                                                box_el.child(lucide_icon(
                                                                    IconName::Film,
                                                                    13.0,
                                                                    Palette::muted(),
                                                                ))
                                                            }
                                                        }),
                                                ),
                                        )
                                    })
                                    // Two-line File cell: chevron + clock + filename + muted relative path + Protected badge
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(lucide_icon(
                                                IconName::ChevronRight,
                                                12.0,
                                                Palette::muted(),
                                            ))
                                            .child(lucide_icon(
                                                IconName::Clock,
                                                12.5,
                                                Palette::muted(),
                                            ))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(0.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .text_size(cell_fs)
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(Palette::text())
                                                                    .truncate()
                                                                    .child(fname),
                                                            )
                                                            .when(is_prot, |el| {
                                                                el.child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(3.0))
                                                                        .px(px(6.0))
                                                                        .py(px(1.0))
                                                                        .rounded_full()
                                                                        .bg(Palette::warn_soft())
                                                                        .text_color(Palette::warn())
                                                                        .text_size(cell_fs)
                                                                        .child(lucide_icon(
                                                                            IconName::Star,
                                                                            10.0,
                                                                            Palette::warn(),
                                                                        ))
                                                                        .child("Protected"),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(sub_fs)
                                                            .text_color(Palette::muted())
                                                            .truncate()
                                                            .child(rel_path),
                                                    )
                                                    .when_some(variant_label, |d, label| {
                                                        d.child(
                                                            div()
                                                                .text_size(sub_fs)
                                                                .text_color(Palette::accent_text())
                                                                .truncate()
                                                                .child(label),
                                                        )
                                                    }),
                                            ),
                                    )
                                    // Colored Codec Pill Badge (matches resizable header width)
                                    .when(show_codec, |el| {
                                        el.child(
                                            div()
                                                .w(px(vcols.codec))
                                                .flex_shrink_0()
                                                .overflow_hidden()
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded_full()
                                                        .bg(codec_bg)
                                                        .text_size(sub_fs)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(codec_fg)
                                                        .whitespace_nowrap()
                                                        .child(codec),
                                                ),
                                        )
                                    })
                                    .when(show_res, |el| {
                                        el.child(
                                            div()
                                                .w(px(vcols.res))
                                                .flex_shrink_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_size(cell_fs)
                                                .text_color(Palette::muted())
                                                .child(res),
                                        )
                                    })
                                    .when(show_dur, |el| {
                                        el.child(
                                            div()
                                                .w(px(vcols.dur))
                                                .flex_shrink_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_size(cell_fs)
                                                .text_color(Palette::muted())
                                                .font_features(crate::ui::typography::numeric())
                                                .child(dur),
                                        )
                                    })
                                    .when(show_size, |el| {
                                        el.child(
                                            div()
                                                .w(px(vcols.size))
                                                .flex_shrink_0()
                                                .overflow_hidden()
                                                .flex()
                                                .justify_end()
                                                .whitespace_nowrap()
                                                .text_size(cell_fs)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .font_features(crate::ui::typography::numeric())
                                                .child(size_str),
                                        )
                                    })
                                    .when(show_bitrate, |el| {
                                        el.child(
                                            div()
                                                .w(px(vcols.bitrate))
                                                .flex_shrink_0()
                                                .overflow_hidden()
                                                .flex()
                                                .justify_end()
                                                .whitespace_nowrap()
                                                .text_size(cell_fs)
                                                .text_color(Palette::muted())
                                                .font_features(crate::ui::typography::numeric())
                                                .child(br),
                                        )
                                    })
                                    .when(active_mode == TabType::Explore || show_status, |el| {
                                        el.child(
                                        div()
                                            .w(if active_mode == TabType::Explore {
                                                px(236.0)
                                            } else {
                                                px(vcols.status)
                                            })
                                            .flex_shrink_0()
                                            .overflow_hidden()
                                            .flex()
                                            .items_center()
                                            .justify_start()
                                            .gap(px(4.0))
                                            .when(active_mode == TabType::Explore, |el| {
                                                el.child(
                                                    div()
                                                        .id(SharedString::from(format!("tr-p-{id}")))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(3.0))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .text_size(cell_fs)
                                                        .bg(if is_dec_protected {
                                                            Palette::warn()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if is_dec_protected {
                                                            Palette::warn_fg()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let next = if is_dec_protected {
                                                                "unreviewed"
                                                            } else {
                                                                "protected"
                                                            };
                                                            if let Err(err) = this.backend.set_job_decision(&id_prot, next) {
                                                                this.set_error(err);
                                                                cx.notify();
                                                            } else {
                                                                this.reload_meta_only(cx);
                                                            }
                                                        }))
                                                        .child(lucide_icon(
                                                            IconName::Star,
                                                            10.5,
                                                            if is_dec_protected {
                                                                Palette::warn_fg()
                                                            } else {
                                                                Palette::muted()
                                                            },
                                                        ))
                                                        .child("Keep"),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("tr-b-{id}")))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .text_size(cell_fs)
                                                        .bg(if is_dec_balanced {
                                                            Palette::accent()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if is_dec_balanced {
                                                            Palette::accent_fg()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let next = if is_dec_balanced {
                                                                "unreviewed"
                                                            } else {
                                                                "compress_balanced"
                                                            };
                                                            if let Err(err) = this.backend.set_job_decision(&id_bal, next) {
                                                                this.set_error(err);
                                                                cx.notify();
                                                            } else {
                                                                this.reload_meta_only(cx);
                                                            }
                                                        }))
                                                        .child("Balanced"),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("tr-c-{id}")))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .text_size(cell_fs)
                                                        .bg(if is_dec_compact {
                                                            Palette::accent()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if is_dec_compact {
                                                            Palette::accent_fg()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let next = if is_dec_compact {
                                                                "unreviewed"
                                                            } else {
                                                                "compress_compact"
                                                            };
                                                            if let Err(err) = this.backend.set_job_decision(&id_cmp, next) {
                                                                this.set_error(err);
                                                                cx.notify();
                                                            } else {
                                                                this.reload_meta_only(cx);
                                                            }
                                                        }))
                                                        .child("Compact"),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("tr-r-{id}")))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .text_size(cell_fs)
                                                        .bg(if is_dec_repair {
                                                            Palette::danger()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if is_dec_repair {
                                                            Palette::danger_fg()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let next = if is_dec_repair {
                                                                "unreviewed"
                                                            } else {
                                                                "repair"
                                                            };
                                                            if let Err(err) = this.backend.set_job_decision(&id_rep, next) {
                                                                this.set_error(err);
                                                                cx.notify();
                                                            } else {
                                                                this.reload_meta_only(cx);
                                                            }
                                                        }))
                                                        .child("Repair"),
                                                )
                                            })
                                            .when(active_mode != TabType::Explore, |el| {
                                                if !job.is_replaced && status == JobStatus::Listed && !is_checked {
                                                    el.child(
                                                        div()
                                                            .px(px(8.0))
                                                            .py(px(2.0))
                                                            .text_color(Palette::text())
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_size(cell_fs)
                                                            .child("Ready"),
                                                    )
                                                } else {
                                                    let (pill_bg, pill_fg, pill_text) = if job.is_replaced {
                                                        (Palette::ok_soft(), Palette::ok(), "Replaced")
                                                    } else if status == JobStatus::Listed && is_checked {
                                                        (Palette::accent_soft(), Palette::accent_text(), "Selected")
                                                    } else {
                                                        (status_bg(status), status_fg(status), status_label(status))
                                                    };
                                                    el.child(
                                                        div()
                                                            .px(px(8.0))
                                                            .py(px(2.0))
                                                            .rounded_full()
                                                            .bg(pill_bg)
                                                            .text_color(pill_fg)
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_size(cell_fs)
                                                            .child(pill_text),
                                                    )
                                                }
                                            }),
                                        )
                                    })
                                    .when(active_mode != TabType::Explore, |el| {
                                        let id_inspect = id.clone();
                                        let id_rename = id.clone();
                                        let id_delete = id.clone();
                                        let can_manage_source = !job.source_path.starts_with("mock://")
                                            && !matches!(
                                                status,
                                                JobStatus::Probing
                                                    | JobStatus::Encoding
                                                    | JobStatus::Verifying
                                                    | JobStatus::Publishing
                                            );
                                        el.child(
                                            div()
                                                .w(px(vcols.actions))
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_end()
                                                .gap(px(2.0))
                                                .when(can_manage_source, |d| {
                                                    d.child(
                                                        div()
                                                            .id(SharedString::from(format!("row-rename-{id}")))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .w(px(22.0))
                                                            .h(px(22.0))
                                                            .rounded(px(5.0))
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(Palette::surface_elevated()))
                                                            .tooltip(shell_tooltip("Rename video on disk (F2)"))
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.open_rename_video_modal(
                                                                    id_rename.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(lucide_icon(
                                                                IconName::Pencil,
                                                                12.0,
                                                                Palette::muted(),
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!("row-delete-{id}")))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .w(px(22.0))
                                                            .h(px(22.0))
                                                            .rounded(px(5.0))
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(Palette::danger_soft()))
                                                            .tooltip(shell_tooltip("Delete video (Trash or Permanent)"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.open_delete_source_modal(
                                                                    vec![id_delete.clone()],
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(lucide_icon(
                                                                IconName::Trash,
                                                                12.0,
                                                                Palette::danger(),
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("row-inspect-{id}")))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .w(px(22.0))
                                                        .h(px(22.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(Palette::surface_elevated()))
                                                        .tooltip(shell_tooltip("Inspect job details"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.selected_job_id = Some(id_inspect.clone());
                                                            this.selected_job_index = Some(job_ix);
                                                            this.sidebar_open = true;
                                                            this.sidebar_tab = SidebarTab::JobDetails;
                                                            this.ensure_detail_job_loaded(&id_inspect, cx);
                                                            this.sync_inline_preview_for_selected(cx);
                                                            cx.notify();
                                                        }))
                                                        .child(lucide_icon(
                                                            IconName::PanelRight,
                                                            12.5,
                                                            Palette::muted(),
                                                        )),
                                                ),
                                        )
                                    })
                            })
                            .collect()
                    }),
                )
                .size_full()
                .track_scroll(&self.transcode.scroll_handle),
                    )
                    .child(Scrollbar::new(&self.transcode.scroll_handle).axis(ScrollbarAxis::Vertical)),
            )
            })
            .when_some(open_col_flt, |el, col| {
                let align_right = matches!(
                    col,
                    ColFilterColumn::Size | ColFilterColumn::Bitrate | ColFilterColumn::Status
                );
                el.child(
                    div()
                        .id("col-flt-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.close_col_filter();
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(28.0))
                                .when(!align_right, |d| d.left(px(12.0)))
                                .when(align_right, |d| d.right(px(12.0)))
                                .child(self.render_col_filter_popover(col, cx)),
                        ),
                )
            })
    }

    pub(in crate::ui) fn render_stats_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_name = self
            .active_tab()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "Workspace".to_string());

        let mut total_files = 0usize;
        let mut probed_files = 0usize;
        let mut total_bytes = 0u64;
        let mut total_dur = 0.0f64;
        let mut modern_count = 0usize;
        let mut modern_bytes = 0u64;
        let mut legacy_count = 0usize;
        let mut legacy_bytes = 0u64;
        let mut peak_mbps = 0.0f64;
        let mut high_br_count = 0usize;

        // Codec buckets: (count, bytes)
        let mut codec_map: HashMap<String, (usize, u64)> = HashMap::new();
        // Size buckets: <100MB, 100-500MB, 500MB-1GB, 1-2GB, 2-5GB, 5+GB
        let mut size_buckets = [(0usize, 0u64); 6];
        // Resolution buckets: 4K+, 1440p, 1080p, 720p, SD
        let mut res_buckets = [(0usize, 0u64); 5];
        // Bitrate buckets: >20, 10-20, 4-10, <4
        let mut br_buckets = [(0usize, 0u64); 4];
        // Duration buckets: <1m, 1-5m, 5-15m, 15-60m, 1h+
        let mut dur_buckets = [(0usize, 0u64); 5];
        // Container buckets: .MP4, .MOV, .MKV, Other
        let mut ext_buckets = [(0usize, 0u64); 4];

        let mut sizes_for_median: Vec<u64> = Vec::with_capacity(self.filter.cached_filtered_indices.len());
        let mut top_indices: Vec<(usize, u64, f64)> = Vec::with_capacity(16);
        let by_bitrate = self.transcode.stats_top_by_bitrate;

        if let Some(rows) = self.active_rows() {
            for &ix in &self.filter.cached_filtered_indices {
                let Some(j) = rows.get(ix) else { continue };
                let eff_bytes = j.effective_bytes();
                total_files += 1;
                total_bytes = total_bytes.saturating_add(eff_bytes);
                sizes_for_median.push(eff_bytes);

                let c = if j.video_codec.is_empty() {
                    "UNKNOWN"
                } else {
                    j.video_codec.as_str()
                };
                if c != "UNKNOWN" {
                    probed_files += 1;
                }
                let entry = codec_map.entry(c.to_string()).or_insert((0, 0));
                entry.0 += 1;
                entry.1 = entry.1.saturating_add(eff_bytes);

                if matches!(c, "HEVC" | "H265" | "AV1") {
                    modern_count += 1;
                    modern_bytes = modern_bytes.saturating_add(eff_bytes);
                } else {
                    legacy_count += 1;
                    legacy_bytes = legacy_bytes.saturating_add(eff_bytes);
                }

                // Size bucket
                let mb = eff_bytes as f64 / 1_000_000.0;
                let sb_ix = if mb < 100.0 {
                    0
                } else if mb < 500.0 {
                    1
                } else if mb < 1_000.0 {
                    2
                } else if mb < 2_000.0 {
                    3
                } else if mb < 5_000.0 {
                    4
                } else {
                    5
                };
                size_buckets[sb_ix].0 += 1;
                size_buckets[sb_ix].1 = size_buckets[sb_ix].1.saturating_add(eff_bytes);

                // Resolution tier
                let h = j.video_height.unwrap_or(0);
                let rb_ix = if h >= 2160 {
                    0
                } else if h >= 1440 {
                    1
                } else if h >= 1080 {
                    2
                } else if h >= 720 {
                    3
                } else {
                    4
                };
                res_buckets[rb_ix].0 += 1;
                res_buckets[rb_ix].1 = res_buckets[rb_ix].1.saturating_add(eff_bytes);

                // Bitrate bucket
                let br = j.bitrate_mbps().unwrap_or(0.0);
                if br > peak_mbps {
                    peak_mbps = br;
                }
                if br >= 20.0 {
                    high_br_count += 1;
                }
                let bb_ix = if br > 20.0 {
                    0
                } else if br >= 10.0 {
                    1
                } else if br >= 4.0 {
                    2
                } else {
                    3
                };
                br_buckets[bb_ix].0 += 1;
                br_buckets[bb_ix].1 = br_buckets[bb_ix].1.saturating_add(eff_bytes);

                // Duration bucket
                let d = j.duration_secs.unwrap_or(0.0);
                total_dur += d;
                let db_ix = if d < 60.0 {
                    0
                } else if d < 300.0 {
                    1
                } else if d < 900.0 {
                    2
                } else if d < 3600.0 {
                    3
                } else {
                    4
                };
                dur_buckets[db_ix].0 += 1;
                dur_buckets[db_ix].1 = dur_buckets[db_ix].1.saturating_add(eff_bytes);

                // Container extension
                let ext = j
                    .source_path
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let eb_ix = match ext.as_str() {
                    "mp4" | "m4v" => 0,
                    "mov" => 1,
                    "mkv" => 2,
                    _ => 3,
                };
                ext_buckets[eb_ix].0 += 1;
                ext_buckets[eb_ix].1 = ext_buckets[eb_ix].1.saturating_add(eff_bytes);

                // Maintain top-8 buffer in O(N)
                let better = if top_indices.len() < 8 {
                    true
                } else {
                    let last = top_indices[7];
                    if by_bitrate {
                        br > last.2
                    } else {
                        eff_bytes > last.1
                    }
                };
                if better {
                    top_indices.push((ix, eff_bytes, br));
                    if by_bitrate {
                        top_indices.sort_by(|a, b| b.2.total_cmp(&a.2));
                    } else {
                        top_indices.sort_by_key(|a| std::cmp::Reverse(a.1));
                    }
                    top_indices.truncate(8);
                }
            }
        }

        let median_bytes = if sizes_for_median.is_empty() {
            0
        } else {
            let mid = sizes_for_median.len() / 2;
            let (_, med, _) = sizes_for_median.select_nth_unstable(mid);
            *med
        };
        let weighted_avg_mbps = if total_dur > 0.0 {
            (total_bytes as f64 * 8.0) / (total_dur * 1_000_000.0)
        } else {
            0.0
        };
        let legacy_pct = if total_bytes > 0 {
            (legacy_bytes as f64 / total_bytes as f64) * 100.0
        } else {
            0.0
        };
        let modern_pct = if total_bytes > 0 {
            (modern_bytes as f64 / total_bytes as f64) * 100.0
        } else {
            0.0
        };

        let mut codec_rows: Vec<(String, usize, u64)> =
            codec_map.into_iter().map(|(k, (c, b))| (k, c, b)).collect();
        codec_rows.sort_by_key(|a| std::cmp::Reverse(a.2));
        let max_codec_bytes = codec_rows.first().map(|r| r.2).unwrap_or(1).max(1);

        let size_labels = [
            "< 100 MB",
            "100 – 500 MB",
            "500 MB – 1 GB",
            "1 – 2 GB",
            "2 – 5 GB",
            "5+ GB",
        ];
        let size_items: Vec<(&str, usize, u64, Rgba)> = size_labels
            .into_iter()
            .enumerate()
            .map(|(i, l)| (l, size_buckets[i].0, size_buckets[i].1, Palette::accent()))
            .collect();

        let res_labels = [
            ("4K (2160p+)", rgb(0xA78BFA)),
            ("1440p", Palette::accent()),
            ("1080p", Palette::ok()),
            ("720p", Palette::warn()),
            ("SD (< 720p)", Palette::muted()),
        ];
        let res_items: Vec<(&str, usize, u64, Rgba)> = res_labels
            .into_iter()
            .enumerate()
            .map(|(i, (l, col))| (l, res_buckets[i].0, res_buckets[i].1, col))
            .collect();

        let br_labels = [
            ("> 20 Mbps (Very High)", Palette::danger()),
            ("10 – 20 Mbps (High)", Palette::warn()),
            ("4 – 10 Mbps (Medium)", Palette::accent()),
            ("< 4 Mbps (Compact)", Palette::ok()),
        ];
        let br_items: Vec<(&str, usize, u64, Rgba)> = br_labels
            .into_iter()
            .enumerate()
            .map(|(i, (l, col))| (l, br_buckets[i].0, br_buckets[i].1, col))
            .collect();

        let dur_labels = ["< 1 min", "1 – 5 min", "5 – 15 min", "15 – 60 min", "1h+"];
        let dur_items: Vec<(&str, usize, u64, Rgba)> = dur_labels
            .into_iter()
            .enumerate()
            .map(|(i, l)| (l, dur_buckets[i].0, dur_buckets[i].1, rgb(0x60A5FA)))
            .collect();

        let ext_labels = [
            (".MP4", Palette::accent()),
            (".MOV", Palette::warn()),
            (".MKV", Palette::ok()),
            ("Other", Palette::muted()),
        ];
        let ext_items: Vec<(&str, usize, u64, Rgba)> = ext_labels
            .into_iter()
            .enumerate()
            .map(|(i, (l, col))| (l, ext_buckets[i].0, ext_buckets[i].1, col))
            .collect();

        // Resolve top 8 rows for rendering
        type TopRowDisplay = (
            usize,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
        );
        let top_rows_data: Vec<TopRowDisplay> = self
            .active_rows()
            .map(|rows| {
                top_indices
                    .iter()
                    .filter_map(|&(ix, _, br)| {
                        let j = rows.get(ix)?;
                        Some((
                            ix,
                            j.id.clone(),
                            j.filename_ref().to_string(),
                            if j.video_codec.is_empty() {
                                "—".to_string()
                            } else {
                                j.video_codec.clone()
                            },
                            j.resolution_label(),
                            format_duration(j.duration_secs),
                            format_bitrate(Some(br)),
                            format_bytes(j.effective_bytes()),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(
        div()
            .id("stats-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(12.0))
            .pr(px(4.0))
            // 1. Hero Header Card
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(
                                        IconName::ChartColumn,
                                        15.0,
                                        Palette::accent_text(),
                                    ))
                                    .child(format!(
                                        "Collection Distribution & Media Statistics · {tab_name}"
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "{} probed of {} files · {} total storage · {} total runtime",
                                        format_thousands(probed_files),
                                        format_thousands(total_files),
                                        format_bytes(total_bytes),
                                        format_duration(Some(total_dur))
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("stats-filter-legacy")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(Palette::accent_soft())
                                    .border_1()
                                    .border_color(Palette::accent_border())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filter.codec_filter = CodecFilter::NonModern;
                                        this.transcode.stats_view_active = false;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(format!(
                                        "Filter Non-HEVC/AV1 ({})",
                                        format_thousands(legacy_count)
                                    )),
                            )
                            .child(
                                div()
                                    .id("stats-back-list")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transcode.stats_view_active = false;
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(IconName::List, 12.0, Palette::muted()))
                                    .child("Back to List"),
                            ),
                    ),
            )
            // 2. 4 KPI Cards Row
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(stats_kpi_card(
                        "Total Collection",
                        format_bytes(total_bytes),
                        format!("{} files · {}", format_thousands(total_files), format_duration(Some(total_dur))),
                        format!("Median file: {}", format_bytes(median_bytes)),
                        Palette::text(),
                    ))
                    .child(stats_kpi_card(
                        "Re-encodable (H.264 / Legacy)",
                        format_bytes(legacy_bytes),
                        format!("{} files ({:.1}% of size)", format_thousands(legacy_count), legacy_pct),
                        "Prime candidates for HEVC / AV1".to_string(),
                        Palette::accent_text(),
                    ))
                    .child(stats_kpi_card(
                        "Already HEVC / AV1",
                        format_bytes(modern_bytes),
                        format!("{} files ({:.1}% of size)", format_thousands(modern_count), modern_pct),
                        "Already modern archival codecs".to_string(),
                        Palette::ok(),
                    ))
                    .child(stats_kpi_card(
                        "Weighted Avg Bitrate",
                        format!("{weighted_avg_mbps:.1} Mbps"),
                        format!("Peak: {peak_mbps:.1} Mbps"),
                        format!("{} high-bitrate (>20 Mbps)", format_thousands(high_br_count)),
                        Palette::warn(),
                    )),
            )
            // 3. Distribution Charts Row 1 (Codec + File Size)
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    // Chart 1: Encoding Format Distribution (clickable codec rows!)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(8.0))
                            .p(px(14.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Encoding Format Distribution"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Click codec to filter"),
                                    ),
                            )
                            .children(codec_rows.into_iter().take(6).map(|(codec, cnt, bytes)| {
                                let ratio = ((bytes as f32) / (max_codec_bytes as f32)).clamp(0.02, 1.0);
                                let (_, pill_fg) = codec_pill_colors(&codec);
                                let filter_target = match codec.as_str() {
                                    "H264" | "AVC1" => CodecFilter::H264,
                                    "HEVC" | "H265" => CodecFilter::Hevc,
                                    "AV1" => CodecFilter::Av1,
                                    "PRORES" => CodecFilter::ProRes,
                                    _ => CodecFilter::All,
                                };
                                let id_str = format!("stat-codec-{codec}");
                                div()
                                    .id(SharedString::from(id_str))
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .p(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::surface_elevated()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.filter.codec_filter = filter_target;
                                        this.transcode.stats_view_active = false;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child(codec),
                                            )
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "{} · {} files",
                                                        format_bytes(bytes),
                                                        format_thousands(cnt)
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h(px(7.0))
                                            .w_full()
                                            .rounded_full()
                                            .bg(Palette::canvas())
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(ratio))
                                                    .rounded_full()
                                                    .bg(pill_fg),
                                            ),
                                    )
                            })),
                    )
                    // Chart 2: File Size Distribution
                    .child(render_dist_chart_card(
                        "File Size Distribution",
                        "By file count & storage",
                        size_items,
                        total_files.max(1),
                    )),
            )
            // 4. Distribution Charts Row 2 (Resolution Tiers + Bitrate Distribution)
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(render_dist_chart_card(
                        "Resolution Tiers",
                        "Vertical pixel height",
                        res_items,
                        total_files.max(1),
                    ))
                    .child(render_dist_chart_card(
                        "Bitrate Distribution",
                        "Average stream bitrate",
                        br_items,
                        total_files.max(1),
                    )),
            )
            // 5. Distribution Charts Row 3 (Duration + Containers & Technical Mix)
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(render_dist_chart_card(
                        "Duration Distribution",
                        "Clip length buckets",
                        dur_items,
                        total_files.max(1),
                    ))
                    .child(render_dist_chart_card(
                        "Containers & Technical Mix",
                        "By wrapper format",
                        ext_items,
                        total_files.max(1),
                    )),
            )
            // 6. Top 8 Largest / Highest-Bitrate Files Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(if by_bitrate {
                                        "Top 8 Highest-Bitrate Files"
                                    } else {
                                        "Top 8 Largest Files"
                                    }),
                            )
                            .child(
                                seg_track()
                                    .child(seg_option(
                                        "top8-by-size",
                                        "By Size",
                                        !by_bitrate,
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.transcode.stats_top_by_bitrate = false;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(seg_option(
                                        "top8-by-br",
                                        "By Bitrate",
                                        by_bitrate,
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.transcode.stats_top_by_bitrate = true;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .children(top_rows_data.into_iter().enumerate().map(
                        |(rank, (job_ix, job_id, fname, codec, res, dur, br, sz))| {
                            let (c_bg, c_fg) = codec_pill_colors(&codec);
                            div()
                                .id(SharedString::from(format!("top8-row-{rank}")))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(Palette::surface_elevated())
                                .cursor_pointer()
                                .hover(|s| s.bg(Palette::seg_active()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_job_id = Some(job_id.clone());
                                    this.selected_job_index = Some(job_ix);
                                    this.sidebar_open = true;
                                    this.sidebar_tab = SidebarTab::JobDetails;
                                    this.sync_inline_preview_for_selected(cx);
                                    this.ensure_detail_job_loaded(&job_id, cx);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w(px(22.0))
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(Palette::muted())
                                                .child(format!("#{}", rank + 1)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(fname),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(c_bg)
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(c_fg)
                                                .child(codec),
                                        )
                                        .child(div().w(px(76.0)).text_xs().text_color(Palette::muted()).child(res))
                                        .child(div().w(px(48.0)).text_xs().text_color(Palette::muted()).child(dur))
                                        .child(div().w(px(72.0)).flex().justify_end().text_xs().text_color(Palette::muted()).child(br))
                                        .child(
                                            div()
                                                .w(px(72.0))
                                                .flex()
                                                .justify_end()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child(sz),
                                        ),
                                )
                        },
                    )),
            )
            .overflow_y_scrollbar(),
            )
    }

    pub(super) fn render_workspace_refresh_notice(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = self.workspace_refresh_issue.clone().unwrap_or_default();
        div().id("workspace-refresh-notice").debug_selector(|| "workspace-refresh-notice".into())
            .role(Role::Alert)
            .flex().items_center().justify_between().flex_shrink_0().gap(px(8.))
            .px(px(12.)).py(px(4.))
            .bg(Palette::surface()).border_b_1().border_color(Palette::border())
            .text_xs().text_color(Palette::warn())
            .child(div().id("workspace-refresh-detail").min_w_0().truncate()
                .tooltip(shell_tooltip(detail)).child("Could not refresh the workspace. Showing the last loaded data."))
            .child(toolbar_control_btn("retry-workspace-refresh", false)
                .debug_selector(|| "retry-workspace-refresh".into())
                .role(Role::Button).aria_label("Retry refreshing the workspace")
                .tab_index(0).focus_visible(|s| s.shadow(Palette::focus_ring()))
                .px(px(9.)).child("Retry")
                .on_click(cx.listener(|app, _, _, cx| app.reload_meta_only(cx))))
    }

    pub(super) fn render_transient_notice(&self, window: &Window) -> impl IntoElement {
        let message = self.status_message.clone().unwrap_or_default();
        let color = if self.status_is_error { Palette::danger() } else { Palette::text() };
        let notice = div().id(SharedString::from(format!("notice-{}", self.status_notice_id)))
            .debug_selector(|| "transient-notice".into())
            .role(Role::Status).aria_label(message.clone())
            .absolute().right(px(16.))
            .bottom(px(if self.settings.ui_settings.show_status_bar { 36. } else { 12. }))
            .max_w((window.viewport_size().width - px(32.)).clamp(px(1.), px(450.)))
            .px(px(12.)).py(px(9.))
            .rounded(px(9.)).bg(Palette::surface_elevated())
            .border_1().border_color(Palette::border_strong()).shadow_md()
            .text_xs().text_color(color)
            .child(message);
        // Paint only. The overlay never occupies a workspace row or captures
        // keyboard focus; copy/dismiss remains in Message Center.
        if self.status_notice_fading {
            notice.with_animation("notice-exit", Animation::new(std::time::Duration::from_millis(Motion::Notice as u64)),
                |el, progress| el.opacity(1. - progress)).into_any_element()
        } else {
            notice.enter("notice-enter", Motion::Notice).into_any_element()
        }
    }

    fn render_missing_ffmpeg_banner(&self, cx: &mut Context<Self>) -> AnyElement {
        let downloading = self.settings.resource_downloading.as_deref() == Some("ffmpeg")
            || self.settings.resource_downloading.as_deref() == Some("all_missing");
        let err_text = if !downloading {
            self.settings.resource_download_error.clone()
        } else {
            None
        };
        let dl_text = if downloading {
            if let Some(prog) =
                crate::intelligence::get_model_download_progress("ffmpeg").filter(|p| p.active)
            {
                let pct = prog
                    .percent
                    .map(|p| format!("{p:.0}%"))
                    .unwrap_or_else(|| "…".to_string());
                let size = match prog.total_bytes {
                    Some(total) => format!(
                        "{} / {}",
                        format_bytes(prog.downloaded_bytes),
                        format_bytes(total)
                    ),
                    None => format_bytes(prog.downloaded_bytes),
                };
                format!("Downloading FFmpeg & ffprobe ({pct}) · {size}")
            } else {
                "Downloading FFmpeg & ffprobe…".to_string()
            }
        } else if let Some(ref e) = err_text {
            format!("FFmpeg download failed: {e}")
        } else {
            "FFmpeg & ffprobe not found — download once (~75–205 MB) to enable previews, probing, encoding, and repair."
                .to_string()
        };
        let is_err = err_text.is_some();
        let accent = if is_err {
            Palette::danger()
        } else {
            Palette::warn()
        };
        let bg = if is_err {
            Palette::danger_soft()
        } else {
            Palette::warn_soft()
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(32.0))
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(8.0))
            .bg(bg)
            .border_1()
            .border_color(accent)
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(accent)
                    .child(dl_text),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .child({
                        let mut btn = div()
                            .id("bn-download-ffmpeg")
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(if downloading {
                                Palette::surface_elevated()
                            } else {
                                Palette::accent()
                            })
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if downloading {
                                Palette::muted()
                            } else {
                                Palette::accent_fg()
                            });
                        if !downloading {
                            btn = btn
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.start_resource_download("ffmpeg", false, cx);
                                }));
                        }
                        btn.child(if downloading {
                            "Downloading…"
                        } else if is_err {
                            "Retry Download"
                        } else {
                            "Download FFmpeg (~75 MB)"
                        })
                    })
                    .child(
                        div()
                            .id("bn-locate-ffmpeg")
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .border_1()
                            .border_color(Palette::border_strong())
                            .bg(Palette::surface())
                            .text_color(Palette::text())
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.tools_modal_open = true;
                                cx.notify();
                            }))
                            .child("Locate Manually…"),
                    )
                    .child(
                        div()
                            .id("bn-dismiss-ffmpeg")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.ffmpeg_banner_dismissed = true;
                                cx.notify();
                            }))
                            .child(lucide_icon(IconName::X, 12.0, accent)),
                    ),
            )
            .into_any_element()
    }

    pub(in crate::ui) fn render_workspace_main(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let total_count = self.filter.cached_active_count;
        let active_tab = self.active_tab();
        let active_mode = active_tab.map(|t| t.tab_type).unwrap_or(TabType::Encode);

        let mut container = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(12.0))
            .py(px(6.0))
            .gap(px(6.0));

        if let Some(ref prog) = self.import_progress {
            container = container.child(self.render_import_progress_card(prog, cx));
        }

        if let Some(staged_card) = self.render_staged_import_review_card(cx) {
            container = container.child(staged_card);
        }

        if let Some(probes_banner) = self.render_pending_probes_banner(cx) {
            container = container.child(probes_banner);
        }

        if self.meta.as_ref().is_some_and(|s| !s.tools.discovered)
            && !self.settings.ffmpeg_banner_dismissed
        {
            container = container.child(self.render_missing_ffmpeg_banner(cx));
        }

        if self.has_paused_waiting_jobs() {
            if let Some(tab) = active_tab {
                if !self.transcode.dismissed_paused_banner_tabs.contains(&tab.id) {
                    let qid_resume = tab.id.clone();
                    let qid_dismiss = tab.id.clone();
                    let reason = tab.waiting_reason.clone().unwrap_or_else(|| {
                        "Queue is paused with waiting jobs ready to resume.".to_string()
                    });
                    container = container.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(30.0))
                            .gap(px(8.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .bg(Palette::warn_soft())
                            .border_1()
                            .border_color(Palette::warn())
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(Palette::warn())
                                    .child(reason),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id("bn-resume-queue")
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_start_queue_with_consent(
                                                    &qid_resume,
                                                    None,
                                                    cx,
                                                );
                                            }))
                                            .child("Resume Queue"),
                                    )
                                    .child(
                                        div()
                                            .id("bn-dismiss-paused")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.transcode.dismissed_paused_banner_tabs
                                                    .insert(qid_dismiss.clone());
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(IconName::X, 12.0, Palette::warn())),
                                    ),
                            ),
                    );
                }
            }
        }

        let in_queue_view =
            active_mode == TabType::Encode && self.transcode.queue_view_active && !self.transcode.stats_view_active;
        if !self.settings.ui_settings.show_status_bar
            && !in_queue_view
            && (total_count > 0 || self.loading_tab_id.is_some())
        {
            container = container.child(self.render_lineage_bar(cx));
        }

        if active_mode == TabType::Playground && !self.transcode.stats_view_active {
            return container.child(self.render_playground_workspace(cx));
        }

        if active_mode == TabType::Organize && !self.transcode.stats_view_active {
            return container.child(self.render_organize_workspace(cx));
        }

        if let Some(tab) = active_tab {
            let mut phase = rows_phase(
                self.active_rows().map(|rows| !rows.is_empty()),
                self.loading_tab_id.as_deref(),
                &tab.id,
            );
            if in_queue_view && phase == RowsPhase::Ready && total_count > 0 {
                phase = rows_phase(
                    self.queue_ui.queued_jobs_cache.get(&tab.id).map(|jobs| !jobs.is_empty()),
                    self.queue_ui.loading_queue_id.as_deref(),
                    &tab.id,
                );
            }
            if phase != RowsPhase::Ready {
                let loading = phase == RowsPhase::Loading;
                let message = if loading {
                    format!("Loading “{}”…", tab.name)
                } else {
                    format!("Could not load “{}”.", tab.name)
                };
                return container.child(
                    div()
                        .id(if loading { "workspace-loading" } else { "workspace-load-error" })
                        .debug_selector(|| if loading { "workspace-loading" } else { "workspace-load-error" }.to_owned())
                        .flex()
                        .flex_col()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .text_sm()
                        .text_color(Palette::muted())
                        .child(message)
                        .when(!loading, |el| {
                            el.child(modal_btn(
                                "workspace-retry",
                                "Retry",
                                false,
                                cx.listener(|app, _, _, cx| app.reload_active_queue_data(cx)),
                            ))
                        }),
                );
            }
        }

        if active_mode == TabType::Edit {
            return container.child(self.render_edit_workspace(cx));
        }

        if total_count == 0 {
            if self.import_progress.is_some() || self.has_staged_import_review() {
                return container;
            }
            let tab_name = active_tab
                .map(|t| t.name.clone())
                .unwrap_or_else(|| "Queue 1".to_string());
            let sandbox_blocked = cfg!(debug_assertions) && !self.settings.ui_settings.allow_external_files;
            return container.child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(14.0))
                            .w(px(640.0))
                            .max_w_full()
                            .p(px(24.0))
                            .rounded(px(16.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border_strong())
                            .child(
                                div()
                                    .w(px(44.0))
                                    .h(px(44.0))
                                    .rounded(px(12.0))
                                    .bg(Palette::accent_soft())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_icon(
                                        IconName::FolderOpen,
                                        20.0,
                                        Palette::accent_text(),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        Label::new(format!(
                                            "Attach videos or a folder to \"{tab_name}\""
                                        ))
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text()),
                                    )
                                    .child(
                                        Label::new(format!(
                                            "Active mode: {} — Original files are preserved by default.",
                                            mode_full_label(active_mode)
                                        ))
                                        .text_xs()
                                        .text_color(Palette::muted()),
                                    ),
                            )
                            .child(self.workspace_mode_rail(true, false, cx))
                            .child(empty_media_actions(
                                "empty-btn-add-folder",
                                "empty-btn-add-files",
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_add_folder(cx);
                                }),
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_add_files(cx);
                                }),
                            ))
                            .child(choice_pill(
                                "empty-toggle-review-import",
                                if Self::review_before_import() {
                                    "✓ Review files before import"
                                } else {
                                    "Review files before import"
                                },
                                Self::review_before_import(),
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_review_before_import(cx);
                                }),
                            ))
                            .when(sandbox_blocked, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(Palette::warn_soft())
                                        .border_1()
                                        .border_color(Palette::warn())
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(Palette::warn())
                                                .child("Dev Sandbox Mode is ON — local disk access is blocked."),
                                        )
                                        .child(
                                            div()
                                                .id("empty-btn-disable-sandbox")
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::warn())
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::warn())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.settings.ui_settings.allow_external_files = true;
                                                    this.persist_settings();
                                                    this.set_status(
                                                        "Sandbox Mode disabled (Dev) — you can now add local folders and files.",
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Turn Off"),
                                        ),
                                )
                            }),
                    ),
            );
        }

        if let Some(drive_st) = self.tab_drive_status.as_ref().filter(|st| {
            !st.offline_mounts.is_empty()
                && self.tab_drive_status_queue_id.as_deref()
                    == Some(self.active_queue_id().as_str())
                && !self
                    .transcode
                    .dismissed_drive_offline_banner_tabs
                    .contains(&self.active_queue_id())
        }) {
            let mounts_label = drive_st
                .offline_mounts
                .iter()
                .map(|m| m.mount_point.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let offline_cnt = drive_st.offline_count;
            let total_cnt = drive_st.total_checked;
            let checking = self.tab_drive_checking;
            let qid_recheck = self.active_queue_id();
            let qid_dismiss = qid_recheck.clone();
            container = container.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(Palette::warn_soft())
                    .border_1()
                    .border_color(Palette::warn())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .flex_1()
                            .child(lucide_icon(IconName::HardDrive, 15.0, Palette::warn()))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::warn())
                                            .truncate()
                                            .child(format!(
                                                "Drive dismounted: {mounts_label} ({offline_cnt}/{total_cnt} files offline)"
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .child("Most operations (encoding, previews, scans, moving, deleting) are unavailable until reconnected. Cached metadata remains viewable."),
                                    ),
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
                                    .id("btn-recheck-drive")
                                    .flex_shrink_0()
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(Palette::warn())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::warn())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.refresh_tab_drive_status(&qid_recheck, cx);
                                        cx.notify();
                                    }))
                                    .child(if checking { "Checking…" } else { "Recheck Drive" }),
                            )
                            .child(
                                div()
                                    .id("bn-dismiss-drive-offline")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .tooltip(shell_tooltip("Dismiss"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.transcode
                                            .dismissed_drive_offline_banner_tabs
                                            .insert(qid_dismiss.clone());
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(IconName::X, 12.0, Palette::warn())),
                            ),
                    ),
            );
        }

        if active_mode == TabType::Encode && !self.transcode.stats_view_active {
            container = container.child(self.render_encode_strip(cx));
        }

        if active_mode == TabType::Explore {
            container = container.child(self.render_explore_filter_bar(cx));
            if !self.transcode.stats_view_active {
                container = container.child(self.render_explore_insights_bar(cx));
                if let Some(fwd_strip) = self.render_explore_forward_ready_strip(cx) {
                    container = container.child(fwd_strip);
                }
            }
        } else if !(active_mode == TabType::Encode
            && self.transcode.queue_view_active
            && !self.transcode.stats_view_active)
        {
            container = container.child(self.render_transcode_controls_bar(cx));
        }

        if self.transcode.stats_view_active {
            container.child(self.render_stats_view(cx))
        } else if active_mode == TabType::Encode && self.transcode.queue_view_active {
            container.child(self.render_queue_view(cx))
        } else if self.transcode.view_display_mode == ViewDisplayMode::Gallery
            && matches!(active_mode, TabType::Encode | TabType::Explore)
        {
            container.child(self.render_gallery_view(cx))
        } else {
            container.child(self.render_virtualized_table(cx))
        }
    }

    pub(in crate::ui) fn render_explore_insights_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(rows) = self.active_rows() else {
            return div().into_any_element();
        };
        if rows.is_empty() {
            return div().into_any_element();
        }

        let visible: Vec<&crate::db::JobRowSummary> = self
            .filter
            .cached_filtered_indices
            .iter()
            .filter_map(|&idx| rows.get(idx))
            .collect();

        let total_visible = visible.len();
        let mut visible_bytes = 0u64;
        let mut est_save_low = 0.0f64;
        let mut est_save_high = 0.0f64;
        let mut unprobed_count = 0usize;
        for j in &visible {
            let bytes = j.effective_bytes();
            visible_bytes = visible_bytes.saturating_add(bytes);
            if j.needs_probe || j.video_codec.is_empty() {
                unprobed_count += 1;
            } else if let Some((lo, hi)) = explore_savings_rates(&j.video_codec) {
                est_save_low += bytes as f64 * lo;
                est_save_high += bytes as f64 * hi;
            }
        }

        // Codec distribution across all rows in this tab
        let mut bucket_counts: HashMap<&'static str, (usize, u64)> = HashMap::new();
        let mut total_all_bytes = 0u64;
        for j in rows.iter() {
            let b = super::filters::explore_codec_bucket_name(j);
            let bytes = j.effective_bytes();
            total_all_bytes = total_all_bytes.saturating_add(bytes);
            let entry = bucket_counts.entry(b).or_insert((0, 0));
            entry.0 += 1;
            entry.1 = entry.1.saturating_add(bytes);
        }
        let mut buckets: Vec<(&'static str, usize, u64)> = bucket_counts
            .into_iter()
            .map(|(k, (c, b))| (k, c, b))
            .collect();
        buckets.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)));

        let active_smart = self.filter.explore_smart_filter;
        let active_bucket = self.filter.explore_codec_bucket.clone();
        let has_triage_filter =
            active_smart != ExploreSmartFilter::None || active_bucket.is_some();

        let smart_chips: [(&'static str, &'static str, ExploreSmartFilter); 5] = [
            ("explore-smart-legacy", "Legacy codecs", ExploreSmartFilter::Legacy),
            ("explore-smart-4k", "4K+", ExploreSmartFilter::Uhd),
            ("explore-smart-br", "≥ 15 Mbps", ExploreSmartFilter::HighBitrate),
            ("explore-smart-size", "≥ 1 GB", ExploreSmartFilter::Large),
            ("explore-smart-unprobed", "Unprobed", ExploreSmartFilter::Unprobed),
        ];

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(8.0))
            .bg(Palette::surface())
            .border_b_1()
            .border_color(Palette::border())
            .text_xs()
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
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "{total_visible} clips · {}",
                                        format_bytes(visible_bytes)
                                    )),
                            )
                            .when(est_save_high >= 1024.0, |d| {
                                d.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(Palette::ok_soft())
                                        .text_color(Palette::ok())
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!(
                                            "Est. savings {}–{}",
                                            format_bytes(est_save_low.round() as u64),
                                            format_bytes(est_save_high.round() as u64)
                                        )),
                                )
                            })
                            .when(unprobed_count > 0, |d| {
                                d.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(Palette::warn_soft())
                                        .text_color(Palette::warn())
                                        .child(format!("{unprobed_count} unprobed")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(4.0))
                            .children(smart_chips.into_iter().map(|(id, label, filter_val)| {
                                let is_on = active_smart == filter_val;
                                choice_pill(
                                    id,
                                    label,
                                    is_on,
                                    cx.listener(move |this, _, _, cx| {
                                        this.filter.explore_smart_filter =
                                            if this.filter.explore_smart_filter == filter_val {
                                                ExploreSmartFilter::None
                                            } else {
                                                filter_val
                                            };
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }),
                                )
                            }))
                            .when(has_triage_filter, |d| {
                                d.child(modal_btn(
                                    "explore-triage-clear",
                                    "Clear",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.filter.explore_smart_filter = ExploreSmartFilter::None;
                                        this.filter.explore_codec_bucket = None;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }),
                                ))
                            }),
                    ),
            )
            // Codec distribution bar + interactive legend
            .when(!buckets.is_empty(), |d| {
                let denom = if total_all_bytes > 0 {
                    total_all_bytes as f32
                } else {
                    rows.len().max(1) as f32
                };
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .w_full()
                                .h(px(7.0))
                                .rounded(px(4.0))
                                .overflow_hidden()
                                .bg(Palette::surface_elevated())
                                .gap(px(1.0))
                                .children(buckets.iter().enumerate().map(|(bi, (name, count, bytes))| {
                                    let weight = if total_all_bytes > 0 {
                                        (*bytes as f32 / denom).max(0.02)
                                    } else {
                                        (*count as f32 / denom).max(0.02)
                                    };
                                    let is_selected =
                                        active_bucket.as_deref() == Some(*name);
                                    let dimmed = active_bucket.is_some() && !is_selected;
                                    let color = explore_codec_bucket_color(name);
                                    let bucket_name = (*name).to_string();
                                    div()
                                        .id(SharedString::from(format!("explore-codec-seg-{bi}")))
                                        .flex_grow(1.0)
                                        .flex_basis(relative(weight))
                                        .h_full()
                                        .bg(color)
                                        .when(dimmed, |s| s.opacity(0.32))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.filter.explore_codec_bucket.as_deref()
                                                == Some(bucket_name.as_str())
                                            {
                                                this.filter.explore_codec_bucket = None;
                                            } else {
                                                this.filter.explore_codec_bucket =
                                                    Some(bucket_name.clone());
                                            }
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(8.0))
                                .children(buckets.iter().enumerate().map(|(bi, (name, count, bytes))| {
                                    let is_selected =
                                        active_bucket.as_deref() == Some(*name);
                                    let color = explore_codec_bucket_color(name);
                                    let bucket_name = (*name).to_string();
                                    div()
                                        .id(SharedString::from(format!("explore-codec-leg-{bi}")))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .when(is_selected, |s| {
                                            s.bg(Palette::accent_soft())
                                                .border_1()
                                                .border_color(Palette::accent())
                                        })
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.filter.explore_codec_bucket.as_deref()
                                                == Some(bucket_name.as_str())
                                            {
                                                this.filter.explore_codec_bucket = None;
                                            } else {
                                                this.filter.explore_codec_bucket =
                                                    Some(bucket_name.clone());
                                            }
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(div().w(px(7.0)).h(px(7.0)).rounded(px(2.0)).bg(color))
                                        .child(
                                            div()
                                                .text_color(if is_selected {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::text()
                                                })
                                                .font_weight(if is_selected {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .child(format!("{name} ({count})")),
                                        )
                                        .when(*bytes > 0, |s| {
                                            s.child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(format_bytes(*bytes)),
                                            )
                                        })
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    pub(in crate::ui) fn render_explore_forward_ready_strip(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let meta = self.meta.as_ref()?;
        let rows = self.active_rows()?;
        let mut compress_ids = Vec::new();
        let mut compress_bytes = 0u64;
        let mut compress_save_low = 0.0f64;
        let mut compress_save_high = 0.0f64;
        let mut compress_unprobed = 0usize;
        let mut repair_ids = Vec::new();
        for j in rows.iter() {
            match meta.job_decisions.get(&j.id).map(String::as_str) {
                Some("compress_balanced" | "compress_compact") => {
                    compress_ids.push(j.id.clone());
                    let bytes = j.effective_bytes();
                    compress_bytes = compress_bytes.saturating_add(bytes);
                    if j.needs_probe || j.video_codec.is_empty() {
                        compress_unprobed += 1;
                    } else if let Some((lo, hi)) = explore_savings_rates(&j.video_codec) {
                        compress_save_low += bytes as f64 * lo;
                        compress_save_high += bytes as f64 * hi;
                    }
                }
                Some("repair") => {
                    repair_ids.push(j.id.clone());
                }
                _ => {}
            }
        }
        if compress_ids.is_empty() && repair_ids.is_empty() {
            return None;
        }
        let qid = self.active_queue_id();
        let qid_rep = qid.clone();
        let qid_enc = qid;
        let rep_count = repair_ids.len();
        let comp_count = compress_ids.len();

        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(7.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::accent_border())
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Ready to forward:"),
                        )
                        .when(comp_count > 0, |d| {
                            let mut label = format!(
                                "{comp_count} to Compress ({})",
                                format_bytes(compress_bytes)
                            );
                            if compress_save_high >= 1024.0 {
                                label.push_str(&format!(
                                    " · Est. save {}–{}",
                                    format_bytes(compress_save_low.round() as u64),
                                    format_bytes(compress_save_high.round() as u64)
                                ));
                            }
                            if compress_unprobed > 0 {
                                label.push_str(&format!(
                                    " · {compress_unprobed} unprobed excluded"
                                ));
                            }
                            d.child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::ok())
                                    .child(label),
                            )
                        })
                        .when(rep_count > 0, |d| {
                            d.child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::danger())
                                    .child(format!("{rep_count} to Repair")),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .when(rep_count > 0, |d| {
                            let ids = repair_ids.clone();
                            d.child(modal_btn(
                                "exp-fwd-ready-repair",
                                format!("Forward {rep_count} → Repair Tab"),
                                false,
                                cx.listener(move |this, _, window, cx| {
                                    this.forward_to_new_tab(qid_rep.clone(), TabType::Repair, ids.clone(), window, cx);
                                }),
                            ))
                        })
                        .when(comp_count > 0, |d| {
                            let ids = compress_ids.clone();
                            d.child(modal_btn(
                                "exp-fwd-ready-encode",
                                format!("Forward {comp_count} → Transcode"),
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_in_transcode(&qid_enc, &ids, cx);
                                }),
                            ))
                        }),
                )
                .into_any_element(),
        )
    }

    pub(in crate::ui) fn render_gallery_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered_count = self.filter.cached_filtered_indices.len();
        let card_w = self.transcode.gallery_card_size.card_width();
        let thumb_h = self.transcode.gallery_card_size.thumb_height();
        let pad_x = 20.0_f32;
        let gap = 10.0_f32;
        let avail_w = if self.transcode.gallery_viewport_width > 100.0 {
            (self.transcode.gallery_viewport_width - pad_x).max(card_w)
        } else {
            960.0
        };
        let cols = (((avail_w + gap) / (card_w + gap)).floor() as usize).max(1);
        let row_count = filtered_count.div_ceil(cols);
        let cur_vp_w = self.transcode.gallery_viewport_width;
        let entity_vp = cx.entity().downgrade();
        let active_mode = self
            .active_tab()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .rounded(px(12.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .overflow_hidden()
            .when(filtered_count == 0, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("No files match your active filters."),
                )
            })
            .when(filtered_count > 0, |el| {
                el.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                            canvas(
                                move |bounds, window, cx| {
                                    let w = f32::from(bounds.size.width);
                                    if w > 100.0 && (w - cur_vp_w).abs() > 1.0 {
                                        let entity = entity_vp.clone();
                                        window.defer(cx, move |_, cx| {
                                            let _ = entity.update(cx, |app, cx| {
                                                if (app.transcode.gallery_viewport_width - w).abs() > 1.0 {
                                                    app.transcode.gallery_viewport_width = w;
                                                    cx.notify();
                                                }
                                            });
                                        });
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                    uniform_list(
                        "gallery-grid-rows",
                        row_count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                            let vis_start = range.start.saturating_mul(cols);
                            let vis_end = range.end.saturating_mul(cols).min(this.filter.cached_filtered_indices.len());
                            this.schedule_posters_debounced(vis_start..vis_end, cx);
                            let Some(meta) = this.meta.as_ref() else {
                                return Vec::new();
                            };
                            let Some(rows) = this.active_rows() else {
                                return Vec::new();
                            };
                            let decisions = &meta.job_decisions;
                            let footer_h = if active_mode == TabType::Explore { 68.0 } else { 44.0 };
                            let card_h = px(thumb_h + footer_h + 10.0);

                            range
                                .map(|grid_row| {
                                    let start = grid_row * cols;
                                    let mut line = div()
                                        .id(SharedString::from(format!("grow-{grid_row}")))
                                        .flex()
                                        .items_stretch()
                                        .w_full()
                                        .h(card_h)
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .gap(px(10.0));
                                    for c in 0..cols {
                                        let filt_ix = start + c;
                                        let Some(&job_ix) = this.filter.cached_filtered_indices.get(filt_ix) else {
                                            break;
                                        };
                                        let Some(job) = rows.get(job_ix) else {
                                            break;
                                        };
                                        let id = job.id.clone();
                                        let fname = job.filename_ref().to_string();
                                        let codec = if job.video_codec.is_empty() {
                                            "—".to_string()
                                        } else {
                                            job.video_codec.clone()
                                        };
                                        let res = job.resolution_label();
                                        let dur = format_duration(job.duration_secs);
                                        let size_str = format_bytes(job.effective_bytes());
                                        let br_str = format_bitrate(job.bitrate_mbps());
                                        let is_checked = this.selected_ids.contains(&id);
                                        let is_active = this.selected_job_id.as_deref() == Some(id.as_str());
                                        let metric_bar = this.metric_bar_ratio_and_color(job);
                                        let poster_path = this
                                            .preview.poster_cache_paths
                                            .get(&job.source_path)
                                            .cloned();
                                        let decision = decisions.get(&id).map(String::as_str).unwrap_or("unreviewed");
                                        let id_card = id.clone();
                                        let id_gctx = id.clone();
                                        let id_chk = id.clone();
                                        let id_p = id.clone();
                                        let id_b = id.clone();
                                        let id_c = id.clone();
                                        let id_r = id.clone();

                                        line = line.child(
                                            div()
                                                .id(SharedString::from(format!("gcard-{id}")))
                                    .when(active_mode == TabType::Encode, |el| {
                                        let ids = if this.selected_ids.contains(&id) {
                                            let mut ids = vec![id.clone()];
                                            ids.extend(this.selected_ids.iter().filter(|other| *other != &id).cloned());
                                            ids
                                        } else { vec![id.clone()] };
                                        el.on_drag(WorkspaceDrag::Jobs { tab: this.active_queue_id(), ids }, WorkspaceDrag::preview)
                                    })
                                                .flex()
                                                .flex_col()
                                                .w(px(card_w))
                                                .flex_shrink_0()
                                                .h_full()
                                                .rounded(px(9.0))
                                                .overflow_hidden()
                                                .cursor_pointer()
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(if is_active || is_checked {
                                                    Palette::accent()
                                                } else {
                                                    Palette::border()
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                        cx.stop_propagation();
                                                        this.open_tab_job_context_menu(
                                                            ev.position,
                                                            id_gctx.clone(),
                                                            Some(job_ix),
                                                            window,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                                    if ev.modifiers().shift {
                                                        this.toggle_filtered_job_selection(&id_card, true);
                                                    }
                                                    this.selected_job_id = Some(id_card.clone());
                                                    this.selected_job_index = Some(job_ix);
                                                    this.sidebar_tab = SidebarTab::JobDetails;
                                                    this.ensure_detail_job_loaded(&id_card, cx);
                                                    this.sync_inline_preview_for_selected(cx);
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .relative()
                                                        .w_full()
                                                        .h(px(thumb_h))
                                                        .bg(Palette::surface_elevated())
                                                        .overflow_hidden()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .when_some(poster_path.clone(), |el, p| {
                                                            el.child(
                                                                img(this.backend.image_source_for_path(p))
                                                                    .w_full()
                                                                    .h_full()
                                                                    .object_fit(ObjectFit::Cover),
                                                            )
                                                        })
                                                        .when(poster_path.is_none(), |el| {
                                                            let failed_poster = !job.source_path.starts_with("mock://")
                                                                && this.preview.poster_error_by_source.contains_key(&job.source_path);
                                                            let in_flight = this.preview.poster_inflight_keys.contains(&job.source_path);
                                                            if failed_poster && !in_flight {
                                                                let sp_retry = job.source_path.clone();
                                                                let dur_retry = job.duration_secs;
                                                                el.child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .items_center()
                                                                        .gap(px(6.0))
                                                                        .child(lucide_icon(
                                                                            IconName::Film,
                                                                            20.0,
                                                                            Palette::muted(),
                                                                        ))
                                                                        .child(
                                                                            div()
                                                                                .id(SharedString::from(format!("gal-retry-{id}")))
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(4.0))
                                                                                .px(px(8.0))
                                                                                .py(px(3.0))
                                                                                .rounded(px(6.0))
                                                                                .cursor_pointer()
                                                                                .bg(Palette::surface())
                                                                                .border_1()
                                                                                .border_color(Palette::border_strong())
                                                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                                                .text_size(px(10.5))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(Palette::text())
                                                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                                                    cx.stop_propagation();
                                                                                })
                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                    cx.stop_propagation();
                                                                                    this.retry_poster_for_source(
                                                                                        sp_retry.clone(),
                                                                                        dur_retry,
                                                                                        cx,
                                                                                    );
                                                                                }))
                                                                                .child(lucide_icon(
                                                                                    IconName::RotateCcw,
                                                                                    11.0,
                                                                                    Palette::accent_text(),
                                                                                ))
                                                                                .child("Retry"),
                                                                        ),
                                                                )
                                                            } else {
                                                                el.child(lucide_icon(IconName::Film, 22.0, Palette::muted()))
                                                            }
                                                        })
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("gchk-{id}")))
                                                                .absolute()
                                                                .top(px(6.0))
                                                                .left(px(6.0))
                                                                .w(px(18.0))
                                                                .h(px(18.0))
                                                                .rounded(px(5.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .border_1()
                                                                .border_color(if is_checked {
                                                                    Palette::accent()
                                                                } else {
                                                                    rgba(0xFFFFFF88)
                                                                })
                                                                .bg(if is_checked {
                                                                    Palette::accent()
                                                                } else {
                                                                    rgba(0x0F1218A6)
                                                                })
                                                                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                                                    cx.stop_propagation();
                                                                    this.toggle_filtered_job_selection(&id_chk, ev.modifiers().shift);
                                                                    cx.notify();
                                                                }))
                                                                .when(is_checked, |el| {
                                                                    el.child(lucide_icon(IconName::Check, 11.0, Palette::accent_fg()))
                                                                }),
                                                        )
                                                        .when(
                                                            active_mode != TabType::Explore
                                                                && (job.is_replaced
                                                                    || job.status != JobStatus::Listed
                                                                    || is_checked),
                                                            |el| {
                                                            let g_status = job.status;
                                                            let (pill_bg, pill_fg, pill_text) = if job.is_replaced {
                                                                (Palette::ok_soft(), Palette::ok(), "Replaced")
                                                            } else if g_status == JobStatus::Listed && is_checked {
                                                                (Palette::accent_soft(), Palette::accent_text(), "Selected")
                                                            } else {
                                                                (status_bg(g_status), status_fg(g_status), status_label(g_status))
                                                            };
                                                            el.child(
                                                                div()
                                                                    .absolute()
                                                                    .top(px(6.0))
                                                                    .right(px(6.0))
                                                                    .px(px(7.0))
                                                                    .py(px(2.0))
                                                                    .rounded_full()
                                                                    .bg(pill_bg)
                                                                    .text_color(pill_fg)
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_size(px(10.5))
                                                                    .child(pill_text),
                                                            )
                                                        })
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .left(px(6.0))
                                                                .right(px(6.0))
                                                                .bottom(px(5.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(4.0))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(4.0))
                                                                        .child(
                                                                            div()
                                                                                .px(px(5.0))
                                                                                .py(px(1.0))
                                                                                .rounded(px(4.0))
                                                                                .bg(rgba(0x0F1218BA))
                                                                                .text_size(px(10.0))
                                                                                .text_color(rgba(0xF8FAFCFF))
                                                                                .child(codec),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .px(px(5.0))
                                                                                .py(px(1.0))
                                                                                .rounded(px(4.0))
                                                                                .bg(rgba(0x0F1218BA))
                                                                                .text_size(px(10.0))
                                                                                .text_color(rgba(0xF8FAFCFF))
                                                                                .child(res),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .px(px(5.0))
                                                                        .py(px(1.0))
                                                                        .rounded(px(4.0))
                                                                        .bg(rgba(0x0F1218BA))
                                                                        .text_size(px(10.0))
                                                                        .text_color(rgba(0xF8FAFCFF))
                                                                        .child(dur),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .relative()
                                                        .overflow_hidden()
                                                        .flex()
                                                        .flex_col()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(px(8.0))
                                                        .py(px(5.0))
                                                        .when_some(metric_bar, |el, (ratio, mut col)| {
                                                            if ratio > 0.0 {
                                                                col.a = 0.18;
                                                                el.child(
                                                                    div()
                                                                        .absolute()
                                                                        .top_0()
                                                                        .bottom_0()
                                                                        .left_0()
                                                                        .w(relative(ratio))
                                                                        .bg(col),
                                                                )
                                                            } else {
                                                                el
                                                            }
                                                        })
                                                        .child(
                                                            div()
                                                                .relative()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.0))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(Palette::text())
                                                                        .truncate()
                                                                        .child(fname),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .text_size(px(10.5))
                                                                        .text_color(Palette::muted())
                                                                        .child(format!("{size_str} · {br_str}")),
                                                                )
                                                                .when(active_mode == TabType::Explore, |el| {
                                                                    let mk_tag = |tag_id: &'static str, lbl: &'static str, job_id_str: String| {
                                                                        let on = decision == tag_id;
                                                                        div()
                                                                            .id(SharedString::from(format!("gtag-{job_id_str}-{tag_id}")))
                                                                            .flex_1()
                                                                            .flex()
                                                                            .justify_center()
                                                                            .py(px(2.0))
                                                                            .rounded(px(4.0))
                                                                            .border_1()
                                                                            .border_color(if on { Palette::accent_border() } else { Palette::border() })
                                                                            .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                                                            .text_size(px(10.0))
                                                                            .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                                cx.stop_propagation();
                                                                                let next = if on { "unreviewed" } else { tag_id };
                                                                                if let Err(err) = this.backend.set_job_decision(&job_id_str, next) {
                                                                                    this.set_error(err);
                                                                                    cx.notify();
                                                                                } else {
                                                                                    this.reload_meta_only(cx);
                                                                                }
                                                                            }))
                                                                            .child(lbl)
                                                                    };
                                                                    el.child(
                                                                        div()
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap(px(4.0))
                                                                            .mt(px(2.0))
                                                                            .child(mk_tag("protected", "Keep", id_p))
                                                                            .child(mk_tag("compress_balanced", "Bal", id_b))
                                                                            .child(mk_tag("compress_compact", "Cmp", id_c))
                                                                            .child(mk_tag("repair", "Rep", id_r)),
                                                                    )
                                                                }),
                                                        ),
                                                ),
                                        );
                                    }
                                    line
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.transcode.gallery_scroll_handle)
                    .size_full(),
                        )
                        .child(Scrollbar::new(&self.transcode.gallery_scroll_handle).axis(ScrollbarAxis::Vertical)),
                )
            })
    }
}
