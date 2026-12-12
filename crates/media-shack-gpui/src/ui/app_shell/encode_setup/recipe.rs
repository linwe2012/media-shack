use super::{render_choice_rows_guide, setup_help_btn as help_btn};
use super::super::MediaShackApp;
use crate::models::{ContainerFormat, EncodeRecipe, PresetFamily, PresetVariant, QueueTab, VideoCodec};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(super) fn render_encode_setup_recipe_card(
        &self,
        tab: &QueueTab,
        cx: &mut Context<Self>,
    ) -> Div {
        let recipe = tab.recipe.clone();
        let is_remux = recipe.family == PresetFamily::Remux;
        let is_av1 = recipe.codec == VideoCodec::Av1;
        let crf_max = if is_av1 { 63u32 } else { 51u32 };
        let efforts: [(&str, &str); 4] = if is_av1 {
            [("6", "P6"), ("5", "P5"), ("4", "P4"), ("3", "P3")]
        } else {
            [
                ("medium", "Medium"),
                ("slow", "Slow"),
                ("slower", "Slower"),
                ("veryslow", "Veryslow"),
            ]
        };

        let help_crf = self.transcode.setup_help_open.contains("crf");
        let help_effort = self.transcode.setup_help_open.contains("effort");
        let help_max_res = self.transcode.setup_help_open.contains("max_res");
        let help_tune = self.transcode.setup_help_open.contains("tune");

        let tab_reset = tab.clone();
        let tab_arch = tab.clone();
        let tab_remux = tab.clone();
        let tab_hevc = tab.clone();
        let tab_av1 = tab.clone();
        let tab_mkv = tab.clone();
        let tab_mp4 = tab.clone();
        let tab_bal = tab.clone();
        let tab_best = tab.clone();
        let tab_anime = tab.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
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
                            .child("Encoding Recipe"),
                    )
                    .when(recipe.is_custom, |row| {
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded_full()
                                        .bg(Palette::warn_soft())
                                        .text_color(Palette::warn())
                                        .child("Custom"),
                                )
                                .child(
                                    div()
                                        .id("btn-reset-recipe")
                                        .cursor_pointer()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_reset.clone();
                                            next.recipe = EncodeRecipe::default_for(
                                                next.recipe.family,
                                                next.recipe.variant,
                                                next.recipe.codec,
                                                next.recipe.container,
                                            );
                                            let max_c =
                                                next.recipe.codec.crf_range().1 as f32;
                                            let crf_v = next.recipe.crf as f32;
                                            this.transcode.crf_slider.update(cx, |st, cx| {
                                                st.set_range_and_value(
                                                    0.0, max_c, crf_v, cx,
                                                );
                                            });
                                            this.update_active_tab_async(next, cx);
                                        }))
                                        .child("Reset"),
                                ),
                        )
                    }),
            )
            // Mode: Archive | Remux
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(div().text_xs().text_color(Palette::muted()).child("Mode"))
                    .child(
                        div()
                            .flex()
                            .gap(px(3.0))
                            .p(px(2.0))
                            .rounded(px(7.0))
                            .bg(Palette::seg_track())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .id("seg-mode-archive")
                                    .flex_1()
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if !is_remux {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if !is_remux {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if !is_remux {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(is_remux, |d| {
                                        d.hover(|s| {
                                            s.bg(Palette::hover_bg())
                                                .text_color(Palette::text())
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = tab_arch.clone();
                                        next.recipe = EncodeRecipe::default_for(
                                            PresetFamily::Archive,
                                            next.recipe.variant,
                                            next.recipe.codec,
                                            next.recipe.container,
                                        );
                                        let max_c =
                                            next.recipe.codec.crf_range().1 as f32;
                                        let crf_v = next.recipe.crf as f32;
                                        this.transcode.crf_slider.update(cx, |st, cx| {
                                            st.set_range_and_value(
                                                0.0, max_c, crf_v, cx,
                                            );
                                        });
                                        this.update_active_tab_async(next, cx);
                                    }))
                                    .child("Archive"),
                            )
                            .child(
                                div()
                                    .id("seg-mode-remux")
                                    .flex_1()
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if is_remux {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if is_remux {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if is_remux {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(!is_remux, |d| {
                                        d.hover(|s| {
                                            s.bg(Palette::hover_bg())
                                                .text_color(Palette::text())
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = tab_remux.clone();
                                        next.recipe = EncodeRecipe::default_for(
                                            PresetFamily::Remux,
                                            next.recipe.variant,
                                            next.recipe.codec,
                                            next.recipe.container,
                                        );
                                        this.update_active_tab_async(next, cx);
                                    }))
                                    .child("Remux"),
                            ),
                    ),
            )
            // Encode-only controls (hidden when Mode == Remux, matching Tauri QueueSetup)
            .when(!is_remux, |card| {
                let tune_opts: [(Option<&str>, &str); 4] = [
                    (None, "Default"),
                    (Some("animation"), "Anime"),
                    (Some("grain"), "Film / Grain"),
                    (Some("fastdecode"), "Fast Decode"),
                ];
                let aq_opts: [(Option<u8>, &str); 3] = [
                    (None, "AQ: Default"),
                    (Some(3), "AQ 3: Dark/Flat"),
                    (Some(1), "AQ 1: Uniform"),
                ];

                card
                    // Codec + Container side-by-side
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Codec"),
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
                                            .child(
                                                div()
                                                    .id("seg-hevc")
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if !is_av1 {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if !is_av1 {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .when(is_av1, |d| {
                                                        d.hover(|s| {
                                                            s.bg(Palette::hover_bg())
                                                                .text_color(Palette::text())
                                                        })
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let mut next = tab_hevc.clone();
                                                            next.recipe =
                                                                EncodeRecipe::default_for(
                                                                    next.recipe.family,
                                                                    next.recipe.variant,
                                                                    VideoCodec::Hevc,
                                                                    next.recipe.container,
                                                                );
                                                            let crf_v =
                                                                next.recipe.crf as f32;
                                                            this.transcode.crf_slider.update(
                                                                cx,
                                                                |st, cx| {
                                                                    st.set_range_and_value(
                                                                        0.0, 51.0,
                                                                        crf_v, cx,
                                                                    );
                                                                },
                                                            );
                                                            this.update_active_tab_async(next, cx);
                                                        },
                                                    ))
                                                    .child("HEVC"),
                                            )
                                            .child(
                                                div()
                                                    .id("seg-av1")
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if is_av1 {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if is_av1 {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .when(!is_av1, |d| {
                                                        d.hover(|s| {
                                                            s.bg(Palette::hover_bg())
                                                                .text_color(Palette::text())
                                                        })
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let mut next = tab_av1.clone();
                                                            next.recipe =
                                                                EncodeRecipe::default_for(
                                                                    next.recipe.family,
                                                                    next.recipe.variant,
                                                                    VideoCodec::Av1,
                                                                    next.recipe.container,
                                                                );
                                                            let crf_v =
                                                                next.recipe.crf as f32;
                                                            this.transcode.crf_slider.update(
                                                                cx,
                                                                |st, cx| {
                                                                    st.set_range_and_value(
                                                                        0.0, 63.0,
                                                                        crf_v, cx,
                                                                    );
                                                                },
                                                            );
                                                            this.update_active_tab_async(next, cx);
                                                        },
                                                    ))
                                                    .child("AV1"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Container"),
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
                                            .child(
                                                div()
                                                    .id("seg-mkv")
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(
                                                        if recipe.container
                                                            == ContainerFormat::Mkv
                                                        {
                                                            Palette::seg_active()
                                                        } else {
                                                            rgba(0x00000000)
                                                        },
                                                    )
                                                    .text_color(
                                                        if recipe.container
                                                            == ContainerFormat::Mkv
                                                        {
                                                            Palette::text()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let mut next = tab_mkv.clone();
                                                            next.recipe.container =
                                                                ContainerFormat::Mkv;
                                                            this.update_active_tab_async(next, cx);
                                                        },
                                                    ))
                                                    .child("MKV"),
                                            )
                                            .child(
                                                div()
                                                    .id("seg-mp4")
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(
                                                        if recipe.container
                                                            == ContainerFormat::Mp4
                                                        {
                                                            Palette::seg_active()
                                                        } else {
                                                            rgba(0x00000000)
                                                        },
                                                    )
                                                    .text_color(
                                                        if recipe.container
                                                            == ContainerFormat::Mp4
                                                        {
                                                            Palette::text()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let mut next = tab_mp4.clone();
                                                            next.recipe.container =
                                                                ContainerFormat::Mp4;
                                                            this.update_active_tab_async(next, cx);
                                                        },
                                                    ))
                                                    .child("MP4"),
                                            ),
                                    ),
                            ),
                    )
                    // Preset Tier: Balanced | Best
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Preset Tier"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(3.0))
                                    .p(px(2.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::seg_track())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .id("seg-tier-balanced")
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(
                                                if recipe.variant == PresetVariant::Balanced
                                                {
                                                    Palette::seg_active()
                                                } else {
                                                    rgba(0x00000000)
                                                },
                                            )
                                            .text_color(
                                                if recipe.variant == PresetVariant::Balanced
                                                {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_bal.clone();
                                                next.recipe = EncodeRecipe::default_for(
                                                    next.recipe.family,
                                                    PresetVariant::Balanced,
                                                    next.recipe.codec,
                                                    next.recipe.container,
                                                );
                                                let max_c =
                                                    next.recipe.codec.crf_range().1 as f32;
                                                let crf_v = next.recipe.crf as f32;
                                                this.transcode.crf_slider.update(cx, |st, cx| {
                                                    st.set_range_and_value(
                                                        0.0, max_c, crf_v, cx,
                                                    );
                                                });
                                                this.update_active_tab_async(next, cx);
                                            }))
                                            .child("Balanced"),
                                    )
                                    .child(
                                        div()
                                            .id("seg-tier-best")
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if recipe.variant == PresetVariant::Best {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(
                                                if recipe.variant == PresetVariant::Best {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_best.clone();
                                                next.recipe = EncodeRecipe::default_for(
                                                    next.recipe.family,
                                                    PresetVariant::Best,
                                                    next.recipe.codec,
                                                    next.recipe.container,
                                                );
                                                let max_c =
                                                    next.recipe.codec.crf_range().1 as f32;
                                                let crf_v = next.recipe.crf as f32;
                                                this.transcode.crf_slider.update(cx, |st, cx| {
                                                    st.set_range_and_value(
                                                        0.0, max_c, crf_v, cx,
                                                    );
                                                });
                                                this.update_active_tab_async(next, cx);
                                            }))
                                            .child("Best"),
                                    ),
                            ),
                    )
                    // Constant Quality (CRF 0–51 / 0–63)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_color(Palette::muted())
                                            .child(format!(
                                                "Constant Quality (CRF 0–{crf_max})"
                                            ))
                                            .child(help_btn(
                                                "help-btn-crf",
                                                "crf",
                                                help_crf,
                                                cx,
                                            )),
                                    )
                                    .child({
                                        let cur_crf = recipe.crf;
                                        let at_min = cur_crf == 0;
                                        let at_max = cur_crf >= crf_max;
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .id("btn-crf-dec")
                                                    .w(px(20.0))
                                                    .h(px(20.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .bg(Palette::canvas())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if at_min {
                                                        Palette::muted()
                                                    } else {
                                                        Palette::text()
                                                    })
                                                    .when(at_min, |d| d.opacity(0.45))
                                                    .when(!at_min, |d| {
                                                        d.cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(Palette::hover_bg())
                                                                    .border_color(Palette::accent_border())
                                                            })
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.set_active_tab_crf(
                                                                    cur_crf.saturating_sub(1),
                                                                    true,
                                                                    false,
                                                                    cx,
                                                                );
                                                            }))
                                                    })
                                                    .child("−"),
                                            )
                                            .child(
                                                div()
                                                    .min_w(px(30.0))
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(px(6.0))
                                                    .flex()
                                                    .justify_center()
                                                    .bg(Palette::canvas())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(format!("{cur_crf}")),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-crf-inc")
                                                    .w(px(20.0))
                                                    .h(px(20.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .bg(Palette::canvas())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if at_max {
                                                        Palette::muted()
                                                    } else {
                                                        Palette::text()
                                                    })
                                                    .when(at_max, |d| d.opacity(0.45))
                                                    .when(!at_max, |d| {
                                                        d.cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(Palette::hover_bg())
                                                                    .border_color(Palette::accent_border())
                                                            })
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.set_active_tab_crf(
                                                                    (cur_crf + 1).min(crf_max),
                                                                    true,
                                                                    false,
                                                                    cx,
                                                                );
                                                            }))
                                                    })
                                                    .child("+"),
                                            )
                                    }),
                            )
                            .child(self.transcode.crf_slider.clone())
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Higher quality")
                                    .child("Smaller file"),
                            )
                            .child({
                                let crf_presets: [u32; 5] = if is_av1 {
                                    [20, 24, 27, 30, 34]
                                } else {
                                    [16, 18, 20, 22, 24]
                                };
                                let cur_crf = recipe.crf;
                                div()
                                    .flex()
                                    .gap(px(3.0))
                                    .p(px(2.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .children(crf_presets.into_iter().map(|val| {
                                        let on = cur_crf == val;
                                        div()
                                            .id(SharedString::from(format!("crf-opt-{val}")))
                                            .flex_1()
                                            .py(px(3.5))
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
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_active_tab_crf(val, true, false, cx);
                                            }))
                                            .child(val.to_string())
                                    }))
                            })
                            .when(help_crf, |d| {
                                if is_av1 {
                                    let rows: [(&str, &str, &str); 3] = [
                                        (
                                            "Archival",
                                            "20 – 24",
                                            "Visually transparent detail for master copies and high-detail cinema (start at 22).",
                                        ),
                                        (
                                            "Balanced (Recommended)",
                                            "25 – 29",
                                            "Best everyday trade-off: sharp detail with 40–65% smaller files (start at 27).",
                                        ),
                                        (
                                            "Compact",
                                            "30 – 34",
                                            "Maximum space savings for casual viewing, web clips, or talks (start at 32).",
                                        ),
                                    ];
                                    d.child(render_choice_rows_guide(
                                        "AV1 (SVT-AV1) CRF Guide: Lower = higher quality & larger file. Start at 27 for most libraries.",
                                        &rows,
                                        Some("Tip: Test a 10-second dark or detailed scene in Playground if unsure between two numbers."),
                                    ))
                                } else {
                                    let rows: [(&str, &str, &str); 3] = [
                                        (
                                            "Archival",
                                            "16 – 18",
                                            "Near-lossless detail for master archives and fine texture (start at 18).",
                                        ),
                                        (
                                            "Balanced (Recommended)",
                                            "19 – 21",
                                            "Sharp everyday quality with strong compression (start at 20).",
                                        ),
                                        (
                                            "Compact",
                                            "22 – 24",
                                            "Smaller files for mobile, talks, or tight storage (start at 23).",
                                        ),
                                    ];
                                    d.child(render_choice_rows_guide(
                                        "HEVC (x265) CRF Guide: Lower = higher quality & larger file. Start at 20 for most libraries.",
                                        &rows,
                                        Some("Tip: Test a 10-second dark or detailed scene in Playground if unsure between two numbers."),
                                    ))
                                }
                            }),
                    )
                    // Encoding Effort 4-segment bar (exact Tauri HEVC & AV1 keys)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Encoding Effort")
                                    .child(help_btn(
                                        "help-btn-effort",
                                        "effort",
                                        help_effort,
                                        cx,
                                    )),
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
                                    .children(efforts.into_iter().map(|(val, lbl)| {
                                        let active =
                                            recipe.effort.eq_ignore_ascii_case(val);
                                        let tab_e = tab.clone();
                                        let val_s = val.to_string();
                                        div()
                                            .id(SharedString::from(format!("eff-{val}")))
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if active {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if active {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .when(!active, |d| {
                                                d.hover(|s| {
                                                    s.bg(Palette::hover_bg())
                                                        .text_color(Palette::text())
                                                })
                                            })
                                            .on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    let mut next = tab_e.clone();
                                                    next.recipe.effort = val_s.clone();
                                                    this.update_active_tab_async(next, cx);
                                                },
                                            ))
                                            .child(lbl)
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Faster encode")
                                    .child("Smaller file (more CPU time)"),
                            )
                            .when(help_effort, |d| {
                                if is_av1 {
                                    let rows: [(&str, &str, &str); 4] = [
                                        ("Fast", "P6", "Quick previews and huge backlogs; slightly larger files."),
                                        ("Balanced (Recommended)", "P5", "Best speed-to-size ratio for everyday libraries."),
                                        ("High", "P4", "Noticeably smaller files (~2× slower than P5); great for overnight queues."),
                                        ("Max", "P3", "Maximum archival compression; diminishing returns vs. P4 (very slow)."),
                                    ];
                                    d.child(render_choice_rows_guide(
                                        "Encoding Effort: At the same CRF, higher effort spends more CPU time for a smaller file. Start at P5 (Balanced).",
                                        &rows,
                                        None,
                                    ))
                                } else {
                                    let rows: [(&str, &str, &str); 4] = [
                                        ("Fast", "Medium", "Quick encodes and testing; baseline file size."),
                                        ("Balanced (Recommended)", "Slow", "Best everyday trade-off of sharpness and file size."),
                                        ("High", "Slower", "Better dark-scene detail and smaller files (~2× slower than Slow)."),
                                        ("Max", "Veryslow", "Marginal extra savings for long overnight archival runs."),
                                    ];
                                    d.child(render_choice_rows_guide(
                                        "Encoding Effort: At the same CRF, higher effort spends more CPU time for a smaller file. Start at Slow (Balanced).",
                                        &rows,
                                        None,
                                    ))
                                }
                            }),
                    )
                    // Max Resolution (Downsampling)
                    .child({
                        let cur_max = recipe.max_height.filter(|&v| v > 0);
                        let row1: [(Option<u32>, &'static str); 3] = [
                            (None, "Original"),
                            (Some(2160), "2160p"),
                            (Some(1440), "1440p"),
                        ];
                        let row2: [(Option<u32>, &'static str); 3] = [
                            (Some(1080), "1080p"),
                            (Some(720), "720p"),
                            (Some(480), "480p"),
                        ];
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Max Resolution")
                                    .child(help_btn(
                                        "help-btn-max-res",
                                        "max_res",
                                        help_max_res,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .p(px(2.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::seg_track())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .children([row1, row2].into_iter().map(|opts| {
                                        div()
                                            .flex()
                                            .gap(px(2.0))
                                            .children(opts.into_iter().map(|(val, lbl)| {
                                                let active = cur_max == val;
                                                let tab_r = tab.clone();
                                                div()
                                                    .id(SharedString::from(format!("max-res-{lbl}")))
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if active {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if active {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .when(!active, |d| {
                                                        d.hover(|s| {
                                                            s.bg(Palette::hover_bg())
                                                                .text_color(Palette::text())
                                                        })
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let mut next = tab_r.clone();
                                                            next.recipe.max_height = val;
                                                            this.update_active_tab_async(next, cx);
                                                        },
                                                    ))
                                                    .child(lbl)
                                            }))
                                    })),
                            )
                            .when(help_max_res, |d| {
                                let rows: [(&str, &str, &str); 3] = [
                                    ("Original", "Native", "Keeps full source sharpness for archival libraries and 4K displays."),
                                    ("Full HD", "1080p", "Sweet spot for 4K phone/camera clips — cuts file size 50–70% while staying crisp."),
                                    ("Compact", "720p / 480p", "Maximum space savings for talking-head videos, lectures, or mobile viewing."),
                                ];
                                d.child(render_choice_rows_guide(
                                    "Max Resolution (Downsample only): Caps the short edge (handles portrait & landscape) via Lanczos. Never upscales.",
                                    &rows,
                                    None,
                                ))
                            })
                    })
                    // Fine-Tuning (HEVC only: Anime Preset + Content Tune + AQ Mode)
                    .when(!is_av1, |col| {
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_color(Palette::muted())
                                            .child("Fine-Tuning")
                                            .child(help_btn(
                                                "help-btn-tune",
                                                "tune",
                                                help_tune,
                                                cx,
                                            )),
                                    )
                                    .when(!is_av1, |row| {
                                        row.child(
                                            div()
                                                .id("btn-anime-preset-quick")
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded_full()
                                                .cursor_pointer()
                                                .bg(Palette::accent_soft())
                                                .border_1()
                                                .border_color(Palette::accent_border())
                                                .text_color(Palette::accent_text())
                                                .font_weight(FontWeight::MEDIUM)
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        let mut next = tab_anime.clone();
                                                        next.recipe.codec =
                                                            VideoCodec::Hevc;
                                                        next.recipe.tune =
                                                            Some("animation".to_string());
                                                        next.recipe.ten_bit = true;
                                                        next.recipe.aq_mode = Some(3);
                                                        if next.recipe.crf > 21 {
                                                            next.recipe.crf = 19;
                                                        }
                                                        let crf_v = next.recipe.crf as f32;
                                                        this.transcode.crf_slider.update(
                                                            cx,
                                                            |st, cx| {
                                                                st.set_range_and_value(
                                                                    0.0, 51.0, crf_v,
                                                                    cx,
                                                                );
                                                            },
                                                        );
                                                        this.set_status(
                                                            "Applied Anime 10-bit HEVC tuning.",
                                                        );
                                                        this.update_active_tab_async(next, cx);
                                                    },
                                                ))
                                                .child("Anime Preset"),
                                        )
                                    }),
                            )
                            .when(!is_av1, |d| {
                                let current_tune_lbl = tune_opts
                                    .iter()
                                    .find(|(v, _)| recipe.tune.as_deref() == *v)
                                    .map(|(_, l)| *l)
                                    .unwrap_or("Default");
                                let current_aq_lbl = aq_opts
                                    .iter()
                                    .find(|(v, _)| recipe.aq_mode == *v)
                                    .map(|(_, l)| *l)
                                    .unwrap_or("AQ: Default");
                                let tune_open = self.transcode.tune_menu_open;
                                let aq_open = self.transcode.aq_menu_open;
                                let tab_for_tune = tab.clone();
                                let tab_for_aq = tab.clone();
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .w_full()
                                        // Content Tune dropdown
                                        .child(
                                            div()
                                                .relative()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .id("btn-tune-dropdown")
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(6.0))
                                                        .h(px(30.0))
                                                        .w_full()
                                                        .px(px(10.0))
                                                        .rounded(px(8.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface())
                                                        .border_1()
                                                        .border_color(if tune_open {
                                                            Palette::accent_border()
                                                        } else {
                                                            Palette::border_strong()
                                                        })
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.transcode.tune_menu_open = !this.transcode.tune_menu_open;
                                                            if this.transcode.tune_menu_open {
                                                                this.transcode.aq_menu_open = false;
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(Palette::text())
                                                                .truncate()
                                                                .child(format!("Tune: {current_tune_lbl}")),
                                                        )
                                                        .child(lucide_icon(
                                                            if tune_open {
                                                                IconName::ChevronUp
                                                            } else {
                                                                IconName::ChevronDown
                                                            },
                                                            12.0,
                                                            Palette::muted(),
                                                        )),
                                                )
                                                .when(tune_open, |el| {
                                                    el.child(
                                                        deferred(
                                                            dropdown_menu_surface_base()
                                                                .absolute()
                                                                .top(px(34.0))
                                                                .left_0()
                                                                .min_w(px(172.0))
                                                                .children(tune_opts.into_iter().map(|(val, lbl)| {
                                                                    let on = recipe.tune.as_deref() == val;
                                                                    let tab_t = tab_for_tune.clone();
                                                                    let val_o = val.map(str::to_string);
                                                                    div()
                                                                        .id(SharedString::from(format!(
                                                                            "tune-opt-{}",
                                                                            val.unwrap_or("default")
                                                                        )))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap(px(10.0))
                                                                        .px(px(9.0))
                                                                        .py(px(6.0))
                                                                        .rounded(px(7.0))
                                                                        .cursor_pointer()
                                                                        .text_xs()
                                                                        .font_weight(if on {
                                                                            FontWeight::MEDIUM
                                                                        } else {
                                                                            FontWeight::NORMAL
                                                                        })
                                                                        .text_color(Palette::text())
                                                                        .bg(if on {
                                                                            Palette::hover_bg()
                                                                        } else {
                                                                            rgba(0x00000000)
                                                                        })
                                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            this.transcode.tune_menu_open = false;
                                                                            let mut next = tab_t.clone();
                                                                            next.recipe.tune = val_o.clone();
                                                                            this.update_active_tab_async(next, cx);
                                                                            cx.notify();
                                                                        }))
                                                                        .child(format!("Tune: {lbl}"))
                                                                        .when(on, |row| {
                                                                            row.child(lucide_icon(
                                                                                IconName::Check,
                                                                                13.0,
                                                                                Palette::text(),
                                                                            ))
                                                                        })
                                                                })),
                                                        )
                                                        .with_priority(1),
                                                    )
                                                }),
                                        )
                                        // AQ Mode dropdown
                                        .child(
                                            div()
                                                .relative()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .id("btn-aq-dropdown")
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(6.0))
                                                        .h(px(30.0))
                                                        .w_full()
                                                        .px(px(10.0))
                                                        .rounded(px(8.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface())
                                                        .border_1()
                                                        .border_color(if aq_open {
                                                            Palette::accent_border()
                                                        } else {
                                                            Palette::border_strong()
                                                        })
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.transcode.aq_menu_open = !this.transcode.aq_menu_open;
                                                            if this.transcode.aq_menu_open {
                                                                this.transcode.tune_menu_open = false;
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(Palette::text())
                                                                .truncate()
                                                                .child(current_aq_lbl),
                                                        )
                                                        .child(lucide_icon(
                                                            if aq_open {
                                                                IconName::ChevronUp
                                                            } else {
                                                                IconName::ChevronDown
                                                            },
                                                            12.0,
                                                            Palette::muted(),
                                                        )),
                                                )
                                                .when(aq_open, |el| {
                                                    el.child(
                                                        deferred(
                                                            dropdown_menu_surface_base()
                                                                .absolute()
                                                                .top(px(34.0))
                                                                .right_0()
                                                                .min_w(px(164.0))
                                                                .children(aq_opts.into_iter().map(|(val, lbl)| {
                                                                    let on = recipe.aq_mode == val;
                                                                    let tab_a = tab_for_aq.clone();
                                                                    div()
                                                                        .id(SharedString::from(format!(
                                                                            "aq-opt-{}",
                                                                            val.map(|v| v.to_string())
                                                                                .unwrap_or_else(|| "default".to_string())
                                                                        )))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap(px(10.0))
                                                                        .px(px(9.0))
                                                                        .py(px(6.0))
                                                                        .rounded(px(7.0))
                                                                        .cursor_pointer()
                                                                        .text_xs()
                                                                        .font_weight(if on {
                                                                            FontWeight::MEDIUM
                                                                        } else {
                                                                            FontWeight::NORMAL
                                                                        })
                                                                        .text_color(Palette::text())
                                                                        .bg(if on {
                                                                            Palette::hover_bg()
                                                                        } else {
                                                                            rgba(0x00000000)
                                                                        })
                                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            this.transcode.aq_menu_open = false;
                                                                            let mut next = tab_a.clone();
                                                                            next.recipe.aq_mode = val;
                                                                            this.update_active_tab_async(next, cx);
                                                                            cx.notify();
                                                                        }))
                                                                        .child(lbl)
                                                                        .when(on, |row| {
                                                                            row.child(lucide_icon(
                                                                                IconName::Check,
                                                                                13.0,
                                                                                Palette::text(),
                                                                            ))
                                                                        })
                                                                })),
                                                        )
                                                        .with_priority(1),
                                                    )
                                                }),
                                        ),
                                )
                            })
                            .when(help_tune, |d| {
                                let rows: [(&str, &str, &str); 5] = [
                                    ("Anime", "-tune animation", "Preserves flat cel colors, clean gradients, and crisp line art on 2D animation."),
                                    ("Film / Grain", "-tune grain", "Keeps organic 35mm film grain intact instead of smoothing it away."),
                                    ("Fast Decode", "-tune fastdecode", "Easier playback on older phones, TVs, or low-power devices (slightly larger file)."),
                                    ("AQ 3: Dark / Flat", "aq-mode=3", "Gives extra bits to dark shadows and skies to prevent banding (great for anime & night scenes)."),
                                    ("AQ 1: Uniform", "aq-mode=1", "Even bit allocation across bright and dark areas; lower bitrate bias than AQ 3."),
                                ];
                                d.child(render_choice_rows_guide(
                                    "HEVC Fine-Tuning (libx265): Leave both on Default for normal live-action video.",
                                    &rows,
                                    None,
                                ))
                            }),
                        )
                    })
                    })
                    .when(!is_remux, |card| {
                        self.append_encode_setup_recipe_advanced(card, tab, cx)
                    })
    }
}
