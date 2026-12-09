use super::super::MediaShackApp;
use crate::models::{CleanupPolicy, QueueTab};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(super) fn render_encode_setup_originals_card(
        &self,
        tab: &QueueTab,
        replacing: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let cleanup_hint = match tab.cleanup_policy {
            CleanupPolicy::TrashAfterEachFile => {
                "Auto-moves verified originals to OS Trash after each encode"
            }
            CleanupPolicy::ReviewAfterCompletion => {
                "Keeps source files and prompts you to compare & clean up later"
            }
            CleanupPolicy::KeepOriginals => "Keeps source files untouched on disk",
        };

        let tab_min_sav_tog = tab.clone();
        let tab_pct_dec = tab.clone();
        let tab_pct_inc = tab.clone();
        let tab_mb_dec = tab.clone();
        let tab_mb_inc = tab.clone();
        let tab_sav_50 = tab.clone();
        let tab_sav_5 = tab.clone();
        let tab_ea_tog = tab.clone();
        let tab_ea_chk_dec = tab.clone();
        let tab_ea_chk_inc = tab.clone();
        let tab_ea_min_dec = tab.clone();
        let tab_ea_min_inc = tab.clone();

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
                    .child("Originals & Decide Later"),
            )
            .when(!replacing, |card| {
                let policies = [
                    (CleanupPolicy::KeepOriginals, "Keep originals (default)"),
                    (
                        CleanupPolicy::ReviewAfterCompletion,
                        "Keep & prompt to review later",
                    ),
                    (
                        CleanupPolicy::TrashAfterEachFile,
                        "Auto-delete / Trash after verify",
                    ),
                ];
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("After Encoding Policy"),
                        )
                        .children(policies.into_iter().map(|(pol, lbl)| {
                            let on = tab.cleanup_policy == pol;
                            let tab_p = tab.clone();
                            div()
                                .id(SharedString::from(format!("clean-{pol:?}")))
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .text_xs()
                                .bg(if on {
                                    Palette::accent_soft()
                                } else {
                                    Palette::surface()
                                })
                                .border_1()
                                .border_color(if on {
                                    Palette::accent_border()
                                } else {
                                    Palette::border()
                                })
                                .text_color(if on {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_p.clone();
                                    next.cleanup_policy = pol;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(lbl)
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(cleanup_hint),
                        ),
                )
            })
            // Minimum savings guardrail + Tauri presets
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("toggle-min-savings")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = tab_min_sav_tog.clone();
                                next.min_savings_enabled = !next.min_savings_enabled;
                                if this.backend.update_queue_tab(&next).is_ok() {
                                    this.reload_meta_only(cx);
                                }
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::text())
                                            .child("Minimum savings guardrail"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child(format!(
                                                "Keep original if < {:.0}% or < {:.0} MB",
                                                tab.min_savings_pct, tab.min_savings_mb
                                            )),
                                    ),
                            )
                            .child(render_toggle_pill(tab.min_savings_enabled)),
                    )
                    .when(tab.min_savings_enabled, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("btn-sav-pct-dec")
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_color(Palette::text())
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        let mut next = tab_pct_dec.clone();
                                                        next.min_savings_pct =
                                                            (next.min_savings_pct - 1.0)
                                                                .max(0.0);
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    },
                                                ))
                                                .child("−"),
                                        )
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .child(format!(
                                                    "{:.0}%",
                                                    tab.min_savings_pct
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("btn-sav-pct-inc")
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_color(Palette::text())
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        let mut next = tab_pct_inc.clone();
                                                        next.min_savings_pct =
                                                            (next.min_savings_pct + 1.0)
                                                                .min(95.0);
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    },
                                                ))
                                                .child("+"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("btn-sav-mb-dec")
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_color(Palette::text())
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        let mut next = tab_mb_dec.clone();
                                                        next.min_savings_mb =
                                                            (next.min_savings_mb - 5.0)
                                                                .max(0.0);
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    },
                                                ))
                                                .child("−"),
                                        )
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .child(format!(
                                                    "{:.0} MB",
                                                    tab.min_savings_mb
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("btn-sav-mb-inc")
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_color(Palette::text())
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        let mut next = tab_mb_inc.clone();
                                                        next.min_savings_mb =
                                                            (next.min_savings_mb + 5.0)
                                                                .min(50000.0);
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    },
                                                ))
                                                .child("+"),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child({
                                let on = tab.min_savings_enabled
                                    && (tab.min_savings_pct - 5.0).abs() < 0.01
                                    && (tab.min_savings_mb - 50.0).abs() < 0.01;
                                div()
                                    .id("preset-sav-5-50")
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .bg(if on {
                                        Palette::accent_soft()
                                    } else {
                                        Palette::surface()
                                    })
                                    .border_1()
                                    .border_color(if on {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    })
                                    .text_color(if on {
                                        Palette::accent_text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = tab_sav_50.clone();
                                        next.min_savings_enabled = true;
                                        next.min_savings_pct = 5.0;
                                        next.min_savings_mb = 50.0;
                                        if this.backend.update_queue_tab(&next).is_ok() {
                                            this.reload_meta_only(cx);
                                        }
                                    }))
                                    .child("Preset: 5% & 50 MB")
                            })
                            .child({
                                let on = tab.min_savings_enabled
                                    && (tab.min_savings_pct - 5.0).abs() < 0.01
                                    && (tab.min_savings_mb - 5.0).abs() < 0.01;
                                div()
                                    .id("preset-sav-5-5")
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .bg(if on {
                                        Palette::accent_soft()
                                    } else {
                                        Palette::surface()
                                    })
                                    .border_1()
                                    .border_color(if on {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    })
                                    .text_color(if on {
                                        Palette::accent_text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = tab_sav_5.clone();
                                        next.min_savings_enabled = true;
                                        next.min_savings_pct = 5.0;
                                        next.min_savings_mb = 5.0;
                                        if this.backend.update_queue_tab(&next).is_ok() {
                                            this.reload_meta_only(cx);
                                        }
                                    }))
                                    .child("Preset: 5% & 5 MB")
                            }),
                    )
                    // Early abort low-savings encode
                    .child(
                        div()
                            .mt(px(4.0))
                            .pt(px(8.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("toggle-early-abort")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = tab_ea_tog.clone();
                                        next.output_config.early_abort_enabled =
                                            !next.output_config.early_abort_enabled;
                                        if this.backend.update_queue_tab(&next).is_ok() {
                                            this.reload_meta_only(cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Early abort low-savings encode"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "At {}% done, skip if est. < {}% smaller",
                                                        tab.output_config.early_abort_check_pct,
                                                        tab.output_config.early_abort_min_savings_pct
                                                    )),
                                            ),
                                    )
                                    .child(render_toggle_pill(
                                        tab.output_config.early_abort_enabled,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::muted())
                                                    .child("Check:"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-ea-chk-dec")
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = tab_ea_chk_dec.clone();
                                                        next.output_config.early_abort_check_pct = next
                                                            .output_config
                                                            .early_abort_check_pct
                                                            .saturating_sub(5)
                                                            .clamp(5, 90);
                                                        if this.backend.update_queue_tab(&next).is_ok() {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    }))
                                                    .child("−"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(format!(
                                                        "{}%",
                                                        tab.output_config.early_abort_check_pct
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-ea-chk-inc")
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = tab_ea_chk_inc.clone();
                                                        next.output_config.early_abort_check_pct = next
                                                            .output_config
                                                            .early_abort_check_pct
                                                            .saturating_add(5)
                                                            .clamp(5, 90);
                                                        if this.backend.update_queue_tab(&next).is_ok() {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    }))
                                                    .child("+"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::muted())
                                                    .child("Min:"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-ea-min-dec")
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = tab_ea_min_dec.clone();
                                                        next.output_config.early_abort_min_savings_pct = next
                                                            .output_config
                                                            .early_abort_min_savings_pct
                                                            .saturating_sub(5)
                                                            .clamp(0, 95);
                                                        if this.backend.update_queue_tab(&next).is_ok() {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    }))
                                                    .child("−"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(format!(
                                                        "{}%",
                                                        tab.output_config.early_abort_min_savings_pct
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-ea-min-inc")
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = tab_ea_min_inc.clone();
                                                        next.output_config.early_abort_min_savings_pct = next
                                                            .output_config
                                                            .early_abort_min_savings_pct
                                                            .saturating_add(5)
                                                            .clamp(0, 95);
                                                        if this.backend.update_queue_tab(&next).is_ok() {
                                                            this.reload_meta_only(cx);
                                                        }
                                                    }))
                                                    .child("+"),
                                            ),
                                    ),
                            ),
                    ),
            )
    }
}
