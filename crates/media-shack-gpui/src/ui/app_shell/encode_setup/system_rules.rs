use super::super::MediaShackApp;
use crate::models::{ErrorPolicy, ProcessPriority, QueueTab};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(super) fn render_encode_setup_system_rules_card(
        &self,
        tab: &QueueTab,
        cx: &mut Context<Self>,
    ) -> Div {
        let prio_label = match tab.priority {
            ProcessPriority::Background => "Background",
            ProcessPriority::BelowNormal => "Below Normal",
            ProcessPriority::Normal => "Normal",
        };
        let advanced_summary = format!(
            "{} · {} · {}",
            prio_label,
            if tab.keep_awake {
                "Keep awake"
            } else {
                "Allow sleep"
            },
            if tab.error_policy == ErrorPolicy::Continue {
                "Continue on error"
            } else {
                "Pause on error"
            }
        );

        let tab_rec = tab.clone();
        let tab_awake = tab.clone();
        let tab_decode = tab.clone();

        div()
            .flex()
            .flex_col()
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .overflow_hidden()
            .child(
                div()
                    .id("btn-toggle-advanced-rules")
                    .flex()
                    .items_center()
                    .justify_between()
                    .p(px(12.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.transcode.setup_advanced_open = !this.transcode.setup_advanced_open;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Overnight & System Rules"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(advanced_summary),
                            ),
                    )
                    .child(lucide_icon(
                        if self.transcode.setup_advanced_open {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        },
                        13.0,
                        Palette::muted(),
                    )),
            )
            .when(self.transcode.setup_advanced_open, |card| {
                let prios = [
                    (ProcessPriority::Background, "Background"),
                    (ProcessPriority::BelowNormal, "Quiet"),
                    (ProcessPriority::Normal, "Normal"),
                ];
                let err_policies = [
                    (ErrorPolicy::Continue, "Continue on error"),
                    (ErrorPolicy::PauseOnFirst, "Pause on first error"),
                ];
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .pb(px(12.0))
                        .pt(px(2.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        // Parallel Queue Items
                        .child({
                            let cur_par = self
                                .meta
                                .as_ref()
                                .map(|m| m.parallel_encode_limit)
                                .unwrap_or(1);
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Parallel queue items"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .p(px(2.0))
                                        .rounded(px(7.0))
                                        .bg(Palette::seg_track())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .children([1usize, 2, 3, 4, 6, 8].into_iter().map(|n| {
                                            let on = cur_par == n;
                                            div()
                                                .id(SharedString::from(format!("par-enc-{n}")))
                                                .px(px(7.0))
                                                .py(px(3.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .text_xs()
                                                .bg(if on {
                                                    Palette::seg_active()
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .text_color(if on {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.backend.set_parallel_encode_limit(n).is_ok() {
                                                        this.reload_meta_only(cx);
                                                    }
                                                }))
                                                .child(format!("{n}"))
                                        })),
                                )
                        })
                        // CPU Priority
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("CPU Priority (applies live & next files)"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(2.0))
                                        .p(px(2.0))
                                        .rounded(px(7.0))
                                        .bg(Palette::seg_track())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .children(prios.into_iter().map(|(pr, lbl)| {
                                            let on = tab.priority == pr;
                                            let tab_pr = tab.clone();
                                            div()
                                                .id(SharedString::from(format!(
                                                    "prio-{pr:?}"
                                                )))
                                                .flex_1()
                                                .py(px(4.0))
                                                .rounded(px(5.0))
                                                .flex()
                                                .justify_center()
                                                .cursor_pointer()
                                                .text_xs()
                                                .bg(if on {
                                                    Palette::seg_active()
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .text_color(if on {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        let mut next = tab_pr.clone();
                                                        next.priority = pr;
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    },
                                                ))
                                                .child(lbl)
                                        })),
                                ),
                        )
                        // Error Policy
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Error Policy"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(2.0))
                                        .p(px(2.0))
                                        .rounded(px(7.0))
                                        .bg(Palette::seg_track())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .children(err_policies.into_iter().map(
                                            |(ep, lbl)| {
                                                let on = tab.error_policy == ep;
                                                let tab_ep = tab.clone();
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "errpol-{ep:?}"
                                                    )))
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if on {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if on {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let mut next = tab_ep.clone();
                                                            next.error_policy = ep;
                                                            if this
                                                                .backend
                                                                .update_queue_tab(&next)
                                                                .is_ok()
                                                            {
                                                                this.reload_meta_only(cx);
                                                            }
                                                        },
                                                    ))
                                                    .child(lbl)
                                            },
                                        )),
                                ),
                        )
                        // Toggles: Include nested subfolders, Keep computer awake, Full A/V decode verify
                        .child(
                            div()
                                .id("tog-recursive-import")
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_rec.clone();
                                    next.recursive_import = !next.recursive_import;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .child("Include nested subfolders"),
                                )
                                .child(render_toggle_pill(tab.recursive_import)),
                        )
                        .child(
                            div()
                                .id("tog-keep-awake")
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_awake.clone();
                                    next.keep_awake = !next.keep_awake;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .child("Keep computer awake"),
                                )
                                .child(render_toggle_pill(tab.keep_awake)),
                        )
                        .child(
                            div()
                                .id("tog-full-decode")
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_decode.clone();
                                    next.full_decode_verify = !next.full_decode_verify;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .child("Full A/V decode verify"),
                                )
                                .child(render_toggle_pill(tab.full_decode_verify)),
                        ),
                )
            })
    }
}
