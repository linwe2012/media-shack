use gpui_kit::component::scroll::ScrollableElement;
use super::helpers::*;
use super::state::*;
use super::MediaShackApp;
use crate::db::JobRowSummary;
use crate::models::{JobStatus, QueueTab, TabType};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(in crate::ui) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let active_mode = active_tab
            .as_ref()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);
        let selected_job = self
            .selected_job_index
            .and_then(|ix| self.active_rows()?.get(ix))
            .or_else(|| {
                let first_ix = *self.filter.cached_filtered_indices.first()?;
                self.active_rows()?.get(first_ix)
            })
            .cloned();

        let (tab_left_label, tab_right_label) = match active_mode {
            TabType::Encode => ("Queue Setup", "Preview"),
            TabType::Edit => ("Edit Guide", "Preview"),
            TabType::Explore => ("Triage Setup", "Preview"),
            TabType::Organize => ("Organize Setup", "Preview"),
            TabType::Repair => ("Repair Setup", "Diagnosis"),
            TabType::Playground => ("Playground Setup", "Preview"),
        };

        div()
            .flex()
            .flex_col()
            .text_size(px(crate::ui::typography::SIDEBAR))
            .w(px(336.0))
            .h_full()
            .bg(Palette::surface())
            .border_l_1()
            .border_color(Palette::border())
            .child(
                div()
                    .p(px(10.0))
                    .border_b_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .gap(px(4.0))
                            .p(px(3.0))
                            .rounded(px(8.0))
                            .bg(Palette::seg_track())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .id("sb-setup")
                                    .flex_1()
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(if self.sidebar_tab == SidebarTab::Setup {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if self.sidebar_tab == SidebarTab::Setup {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(self.sidebar_tab != SidebarTab::Setup, |el| {
                                        el.hover(|s| {
                                            s.bg(Palette::hover_bg()).text_color(Palette::text())
                                        })
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sidebar_tab = SidebarTab::Setup;
                                        cx.notify();
                                    }))
                                    .child(tab_left_label),
                            )
                            .child(
                                div()
                                    .id("sb-job")
                                    .flex_1()
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(if self.sidebar_tab == SidebarTab::JobDetails {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if self.sidebar_tab == SidebarTab::JobDetails {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(self.sidebar_tab != SidebarTab::JobDetails, |el| {
                                        el.hover(|s| {
                                            s.bg(Palette::hover_bg()).text_color(Palette::text())
                                        })
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sidebar_tab = SidebarTab::JobDetails;
                                        this.sync_inline_preview_for_selected(cx);
                                        cx.notify();
                                    }))
                                    .child(tab_right_label),
                            ),
                    ),
            )
            .child(
                div().flex_1().min_h_0().w_full().overflow_hidden().child(
                    div()
                        .id("sidebar-scroll")
                        .flex()
                        .flex_col()
                        .size_full()
                        .p(px(12.0))
                        .gap(px(10.0))
                        // ──────────────────────────────────────────────────────────────
                        // TAB 1: MODE-SPECIFIC SETUP PANEL
                        // ──────────────────────────────────────────────────────────────
                        .when(
                            self.sidebar_tab == SidebarTab::Setup && active_mode == TabType::Encode,
                            |el| self.render_encode_setup_panel(el, active_tab.clone(), cx),
                        )
                        .when(
                            self.sidebar_tab == SidebarTab::Setup && active_mode == TabType::Edit,
                            |el| self.render_edit_setup_panel(el, cx),
                        )
                        .when(
                            self.sidebar_tab == SidebarTab::Setup
                                && active_mode == TabType::Explore,
                            |el| self.render_explore_setup_panel(el, cx),
                        )
                        .when(
                            self.sidebar_tab == SidebarTab::Setup
                                && active_mode == TabType::Organize,
                            |el| self.render_organize_setup_real(el, active_tab.clone(), cx),
                        )
                        .when(
                            self.sidebar_tab == SidebarTab::Setup && active_mode == TabType::Repair,
                            |el| self.render_repair_setup_real(el, active_tab.clone(), cx),
                        )
                        .when(
                            self.sidebar_tab == SidebarTab::Setup
                                && active_mode == TabType::Playground,
                            |el| self.render_playground_setup_panel(el, cx),
                        )
                        // ──────────────────────────────────────────────────────────────
                        // TAB 2: MODE-SPECIFIC DETAIL / INSPECTOR PANEL
                        // ──────────────────────────────────────────────────────────────
                        .when(self.sidebar_tab == SidebarTab::JobDetails, |el| {
                            self.render_mode_detail_panel(
                                el,
                                active_mode,
                                active_tab,
                                selected_job,
                                cx,
                            )
                        })
                        .overflow_y_scrollbar(),
                ),
            )
    }

    pub(in crate::ui) fn render_explore_setup_panel(
        &self,
        el: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (c_all, c_unrev, c_comp, c_prot, c_rep) = self.filter.cached_explore_counts;
        let est_reclaim_bytes = (self.filter.cached_total_bytes as f64 * 0.45) as u64;
        let rows_data = [
            ("Unreviewed", c_unrev, Palette::muted()),
            ("Marked to Compress", c_comp, Palette::accent_text()),
            ("Protected Originals", c_prot, Palette::warn()),
            ("Flagged for Repair", c_rep, Palette::danger()),
        ];

        el.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(lucide_icon(IconName::Search, 12.5, Palette::accent_text()))
                        .child("Explore & Triage Summary"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(format!(
                            "{} total clips · {} total · est. ~{} reclaimable",
                            format_thousands(c_all),
                            format_bytes(self.filter.cached_total_bytes),
                            format_bytes(est_reclaim_bytes)
                        )),
                )
                .children(rows_data.into_iter().map(|(lbl, cnt, col)| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(Palette::canvas())
                        .text_xs()
                        .child(div().text_color(Palette::text()).child(lbl))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(col)
                                .child(format_thousands(cnt)),
                        )
                })),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child("Triage Actions"),
                )
                .child(
                    div()
                        .id("exp-sb-open-stats")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .cursor_pointer()
                        .bg(Palette::accent_soft())
                        .border_1()
                        .border_color(Palette::accent_border())
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::accent_text())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.transcode.stats_view_active = !this.transcode.stats_view_active;
                            cx.notify();
                        }))
                        .child(lucide_icon(
                            IconName::ChartColumn,
                            13.0,
                            Palette::accent_text(),
                        ))
                        .child(if self.transcode.stats_view_active {
                            "Switch to Triage List"
                        } else {
                            "Open Stats & Graphs"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("Select clips and use Send (→) in the toolbar to forward decisions to a dedicated Transcode or Repair tab."),
                ),
        )
    }

    pub(in crate::ui) fn render_mode_detail_panel(
        &self,
        el: Stateful<Div>,
        active_mode: TabType,
        active_tab: Option<QueueTab>,
        selected_job: Option<JobRowSummary>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(job) = selected_job else {
            return el.child(
                div()
                    .text_xs()
                    .text_color(Palette::muted())
                    .child("Select a file to play it inline and inspect its streams."),
            );
        };

        let fname = job.filename_ref().to_string();
        let _dur_secs = job.duration_secs.unwrap_or(60.0);
        let codec_str = if job.video_codec.is_empty() {
            "—".to_string()
        } else {
            job.video_codec.clone()
        };

        let show_delta_card = active_mode == TabType::Encode
            && !job.is_replaced
            && (self.transcode.queue_view_active
                || self.preview.inline_compare.can_compare
                || job.status == JobStatus::Encoding);
        let mut out = if show_delta_card && !self.preview.inline_compare.show_video_player {
            el.child(self.render_inline_delta_preview_card(&job, cx))
        } else if show_delta_card {
            el.child(self.render_inline_delta_mode_bar(
                job.id.clone(),
                self.preview.inline_compare.can_compare,
                true,
                cx,
            ))
            .child(self.render_inline_video_player_card(&job, cx))
        } else {
            el.child(self.render_inline_video_player_card(&job, cx))
        };
        let show_rel_path = !job.source_rel_path.is_empty() && job.source_rel_path != fname;
        let is_real_source = !job.source_path.is_empty() && !job.source_path.starts_with("mock://");
        let display_source_path = if show_rel_path {
            job.source_rel_path.clone()
        } else {
            job.source_path.clone()
        };
        let fname_copy = fname.clone();
        let src_path_copy = job.source_path.clone();
        out = out.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(fname),
                        )
                        .child(
                            div()
                                .id("sidebar-copy-filename")
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .p(px(4.0))
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        fname_copy.clone(),
                                    ));
                                    this.set_status("Copied file name to clipboard.");
                                    cx.notify();
                                }))
                                .child(lucide_icon(IconName::Copy, 11.5, Palette::muted())),
                        ),
                )
                .when(is_real_source, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(display_source_path),
                            )
                            .child(
                                div()
                                    .id("sidebar-copy-source-path")
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p(px(4.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            src_path_copy.clone(),
                                        ));
                                        this.set_status("Copied source path to clipboard.");
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(IconName::Copy, 11.0, Palette::muted())),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .flex_wrap()
                        .child(div().text_xs().text_color(Palette::text()).child(format!(
                            "{codec_str} · {} · {} · {}",
                            job.resolution_label(),
                            format_bitrate(job.bitrate_mbps()),
                            format_bytes(job.effective_bytes()),
                        )))
                        .when(job.is_replaced, |d| {
                            d.child(
                                div()
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(Palette::ok_soft())
                                    .text_color(Palette::ok())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Replaced"),
                            )
                        }),
                ),
        );

        if active_mode == TabType::Organize {
            if let Some(groups) = self.meta.as_ref().and_then(|m| {
                active_tab
                    .as_ref()
                    .and_then(|t| m.tab_dedupe_groups.get(&t.id))
            }) {
                if !groups.is_empty() {
                    let (g_idx, g) = groups
                        .iter()
                        .enumerate()
                        .find(|(_, grp)| grp.items.iter().any(|it| it.job_id == job.id))
                        .unwrap_or((0, &groups[0]));
                    out = out.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .p(px(12.0))
                            .rounded(px(10.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(format!(
                                                "Duplicate Group #{} ({})",
                                                g_idx + 1,
                                                g.match_type
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_color(Palette::accent_text())
                                            .child(format!("{} copies", g.items.len())),
                                    ),
                            )
                            .children(g.items.iter().enumerate().map(|(i, item)| {
                                let is_prot = self
                                    .meta
                                    .as_ref()
                                    .map(|m| m.protected_sources.iter().any(|p| p == &item.path))
                                    .unwrap_or(false);
                                let is_keep = i == 0 || item.role == "keep" || is_prot;
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if is_keep {
                                        Palette::ok()
                                    } else {
                                        Palette::border()
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(item.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.0))
                                                    .rounded_full()
                                                    .bg(if is_keep {
                                                        Palette::ok_soft()
                                                    } else {
                                                        Palette::warn_soft()
                                                    })
                                                    .text_color(if is_keep {
                                                        Palette::ok()
                                                    } else {
                                                        Palette::warn()
                                                    })
                                                    .child(if is_prot {
                                                        "★ Protected"
                                                    } else if is_keep {
                                                        "Keep Master"
                                                    } else {
                                                        "Trash Candidate"
                                                    }),
                                            ),
                                    )
                                    .child(div().text_xs().text_color(Palette::muted()).child(
                                        format!(
                                            "{} · {} · {} · {:.1} Mbps",
                                            format_bytes(item.input_bytes),
                                            item.resolution,
                                            item.codec,
                                            item.bitrate_mbps
                                        ),
                                    ))
                            })),
                    );
                }
            }
        }

        if active_mode == TabType::Organize {
            out = out.children(self.render_organize_detail_real(&job, cx));
        }

        if active_mode == TabType::Repair {
            out = out.child(self.render_repair_detail_real(&job, cx));
        } else {
            let full_rec = self.transcode.detail_job_record.as_ref().filter(|d| d.id == job.id);
            out = out.children(self.render_job_record_detail_sections(&job, full_rec, cx));

            if active_mode == TabType::Explore {
                let jid_p = job.id.clone();
                let jid_b = job.id.clone();
                let jid_c = job.id.clone();
                let jid_r = job.id.clone();
                out = out.child(
                    div()
                        .flex()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id("sb-exp-keep")
                                .flex_1()
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .bg(Palette::warn_soft())
                                .text_xs()
                                .text_color(Palette::warn())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(err) = this.backend.set_job_decision(&jid_p, "protected") {
                                        this.set_error(err);
                                        cx.notify();
                                    } else {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child("★ Keep"),
                        )
                        .child(
                            div()
                                .id("sb-exp-bal")
                                .flex_1()
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .bg(Palette::accent_soft())
                                .text_xs()
                                .text_color(Palette::accent_text())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(err) =
                                        this.backend.set_job_decision(&jid_b, "compress_balanced")
                                    {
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
                                .id("sb-exp-cmp")
                                .flex_1()
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .bg(Palette::accent_soft())
                                .text_xs()
                                .text_color(Palette::accent_text())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(err) =
                                        this.backend.set_job_decision(&jid_c, "compress_compact")
                                    {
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
                                .id("sb-exp-rep")
                                .flex_1()
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .text_xs()
                                .text_color(Palette::danger())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(err) = this.backend.set_job_decision(&jid_r, "repair") {
                                        this.set_error(err);
                                        cx.notify();
                                    } else {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child("Repair"),
                        ),
                );
            }
        }
        out
    }
}
