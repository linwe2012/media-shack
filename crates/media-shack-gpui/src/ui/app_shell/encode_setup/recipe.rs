use super::{render_choice_rows_guide, setup_help_btn as help_btn};
use super::super::MediaShackApp;
use crate::models::{ContainerFormat, EncodeRecipe, PresetFamily, PresetVariant, QueueTab, VideoCodec};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

fn crf_tier(crf: u32, is_av1: bool) -> &'static str {
    if is_av1 {
        if crf <= 24 {
            "Archival"
        } else if crf <= 29 {
            "Balanced"
        } else if crf <= 34 {
            "Compact"
        } else {
            "Small"
        }
    } else if crf <= 18 {
        "Archival"
    } else if crf <= 21 {
        "Balanced"
    } else if crf <= 24 {
        "Compact"
    } else {
        "Small"
    }
}

fn apply_builtin_tier_preserving_rules(
    recipe: &mut EncodeRecipe,
    variant: Option<PresetVariant>,
    codec: Option<VideoCodec>,
) {
    let variant = variant.unwrap_or(recipe.variant);
    let codec = codec.unwrap_or(recipe.codec);
    let base = EncodeRecipe::default_for(PresetFamily::Archive, variant, codec, recipe.container);
    recipe.family = PresetFamily::Archive;
    recipe.variant = variant;
    recipe.codec = codec;
    recipe.crf = base.crf;
    recipe.effort = base.effort;
    recipe.ten_bit = base.ten_bit;
    recipe.tune = None;
    recipe.aq_mode = None;
    recipe.film_grain = None;
    recipe.hevc_denoise = None;
    recipe.preset_name = None;
}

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

        let named_presets = self
            .meta
            .as_ref()
            .map(|m| {
                m.named_presets
                    .iter()
                    .filter(|p| !p.playground_only)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let matched_preset = super::find_matching_preset(&recipe, &named_presets);
        let matched_preset_id = matched_preset.map(|pr| pr.id.clone());
        let matched_preset_name = matched_preset.map(|pr| pr.name.clone());
        let builtin_tier_active = !is_remux && recipe.matches_builtin_defaults();

        let help_crf = self.transcode.setup_help_open.contains("crf");
        let help_effort = self.transcode.setup_help_open.contains("effort");
        let help_max_res = self.transcode.setup_help_open.contains("max_res");
        let help_tune = self.transcode.setup_help_open.contains("tune");

        div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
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
                    .gap(px(6.0))
                    .text_xs()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child("Encoding Recipe"),
                    )
                    .when(matched_preset_name.is_some() || recipe.is_custom, |row| {
                        let preset_badge = matched_preset_name.clone();
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when_some(preset_badge, |d, pname| {
                                    d.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded_full()
                                            .bg(Palette::accent_soft())
                                            .text_color(Palette::accent_text())
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(format!("Preset: {pname}")),
                                    )
                                })
                                .when(matched_preset_name.is_none() && recipe.is_custom, |d| {
                                    d.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded_full()
                                            .bg(Palette::warn_soft())
                                            .text_color(Palette::warn())
                                            .child("Custom"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("btn-reset-recipe")
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.transcode.custom_flags_input.update(
                                                cx,
                                                |s, cx| s.set_value(String::new(), window, cx),
                                            );
                                            this.mutate_active_tab_async(true, cx, |next| {
                                                next.recipe = EncodeRecipe::default_for(
                                                    next.recipe.family,
                                                    next.recipe.variant,
                                                    next.recipe.codec,
                                                    next.recipe.container,
                                                );
                                            });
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
                    .child(sidebar_seg_pair(
                        "seg-mode-archive",
                        "Archive",
                        "seg-mode-remux",
                        "Remux",
                        !is_remux,
                        cx.listener(move |this, _, _, cx| {
                            this.mutate_active_tab_async(true, cx, |next| {
                                next.recipe.family = PresetFamily::Archive;
                                if next.recipe.crf == 0 || next.recipe.effort == "none" {
                                    apply_builtin_tier_preserving_rules(
                                        &mut next.recipe,
                                        None,
                                        None,
                                    );
                                }
                            });
                        }),
                        cx.listener(move |this, _, _, cx| {
                            this.mutate_active_tab_async(false, cx, |next| {
                                next.recipe.family = PresetFamily::Remux;
                                next.recipe.preset_name = None;
                            });
                        }),
                    )),
            )
            // Saved Presets right near the top so preset selection is always obvious
            .child(self.render_saved_presets_section(
                tab,
                named_presets,
                matched_preset_id.as_deref(),
                matched_preset_name.as_deref(),
                cx,
            ))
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
                                    .child(sidebar_seg_pair(
                                        "seg-hevc",
                                        "HEVC",
                                        "seg-av1",
                                        "AV1",
                                        !is_av1,
                                        cx.listener(move |this, _, _, cx| {
                                            this.mutate_active_tab_async(true, cx, |next| {
                                                if next.recipe.codec != VideoCodec::Hevc {
                                                    apply_builtin_tier_preserving_rules(
                                                        &mut next.recipe,
                                                        None,
                                                        Some(VideoCodec::Hevc),
                                                    );
                                                }
                                            });
                                        }),
                                        cx.listener(move |this, _, _, cx| {
                                            this.mutate_active_tab_async(true, cx, |next| {
                                                if next.recipe.codec != VideoCodec::Av1 {
                                                    apply_builtin_tier_preserving_rules(
                                                        &mut next.recipe,
                                                        None,
                                                        Some(VideoCodec::Av1),
                                                    );
                                                }
                                            });
                                        }),
                                    )),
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
                                    .child(sidebar_seg_pair(
                                        "seg-mkv",
                                        "MKV",
                                        "seg-mp4",
                                        "MP4",
                                        recipe.container == ContainerFormat::Mkv,
                                        cx.listener(move |this, _, _, cx| {
                                            this.mutate_active_tab_async(false, cx, |next| {
                                                next.recipe.container = ContainerFormat::Mkv;
                                                next.recipe.preset_name = None;
                                            });
                                        }),
                                        cx.listener(move |this, _, _, cx| {
                                            this.mutate_active_tab_async(false, cx, |next| {
                                                next.recipe.container = ContainerFormat::Mp4;
                                                next.recipe.preset_name = None;
                                            });
                                        }),
                                    )),
                            ),
                    )
                    // Built-in Tier: Balanced | Best (mutually exclusive highlight when customized or on a Saved Preset)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .text_color(Palette::muted())
                                            .child("Built-in Tier"),
                                    )
                                    .when(!builtin_tier_active, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .child(if matched_preset_name.is_some() {
                                                    "Saved preset active"
                                                } else {
                                                    "Modified"
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                seg_track()
                                    .child(seg_option(
                                        "seg-tier-balanced",
                                        "Balanced",
                                        builtin_tier_active
                                            && matched_preset_id.is_none()
                                            && recipe.variant == PresetVariant::Balanced,
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            this.mutate_active_tab_async(true, cx, |next| {
                                                apply_builtin_tier_preserving_rules(
                                                    &mut next.recipe,
                                                    Some(PresetVariant::Balanced),
                                                    None,
                                                );
                                            });
                                        }),
                                    ))
                                    .child(seg_option(
                                        "seg-tier-best",
                                        "Best",
                                        builtin_tier_active
                                            && matched_preset_id.is_none()
                                            && recipe.variant == PresetVariant::Best,
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            this.mutate_active_tab_async(true, cx, |next| {
                                                apply_builtin_tier_preserving_rules(
                                                    &mut next.recipe,
                                                    Some(PresetVariant::Best),
                                                    None,
                                                );
                                            });
                                        }),
                                    )),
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
                                                    .mr(px(2.0))
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::muted())
                                                    .child(crf_tier(cur_crf, is_av1)),
                                            )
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
                                                        d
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
                                                        d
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
                            .child({
                                const AV1_CRF_PRESETS: &[SliderPreset] = &[
                                    SliderPreset { label: "20", value: 20.0 },
                                    SliderPreset { label: "24", value: 24.0 },
                                    SliderPreset { label: "27", value: 27.0 },
                                    SliderPreset { label: "30", value: 30.0 },
                                    SliderPreset { label: "34", value: 34.0 },
                                ];
                                const HEVC_CRF_PRESETS: &[SliderPreset] = &[
                                    SliderPreset { label: "16", value: 16.0 },
                                    SliderPreset { label: "18", value: 18.0 },
                                    SliderPreset { label: "20", value: 20.0 },
                                    SliderPreset { label: "22", value: 22.0 },
                                    SliderPreset { label: "24", value: 24.0 },
                                ];
                                let crf_presets = if is_av1 {
                                    AV1_CRF_PRESETS
                                } else {
                                    HEVC_CRF_PRESETS
                                };
                                let app_weak = cx.entity().downgrade();
                                slider_marker_row(
                                    "crf-opt",
                                    SliderScale::Piecewise,
                                    0.0,
                                    crf_max as f32,
                                    recipe.crf as f32,
                                    crf_presets,
                                    Some(if is_av1 { "63" } else { "51" }),
                                    move |val, _, cx| {
                                        let _ = app_weak.update(cx, |this, cx| {
                                            this.set_active_tab_crf(
                                                val.round() as u32,
                                                true,
                                                false,
                                                cx,
                                            );
                                        });
                                    },
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Higher quality")
                                    .child("Smaller file"),
                            )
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
                    .child(seg_track().children(efforts.into_iter().map(|(val, lbl)| {
                        let active = recipe.effort.eq_ignore_ascii_case(val);
                        let val_s = val.to_string();
                        seg_option(
                            SharedString::from(format!("eff-{val}")),
                            lbl,
                            active,
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let eff = val_s.clone();
                                this.mutate_active_tab_async(false, cx, |next| {
                                    next.recipe.effort = eff;
                                    next.recipe.preset_name = None;
                                });
                            }),
                        )
                    })))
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
                                seg_track_grid().children([row1, row2].into_iter().map(|opts| {
                                    seg_grid_row().children(opts.into_iter().map(|(val, lbl)| {
                                        let active = cur_max == val;
                                        seg_option(
                                            SharedString::from(format!("max-res-{lbl}")),
                                            lbl,
                                            active,
                                            true,
                                            cx.listener(move |this, _, _, cx| {
                                                this.mutate_active_tab_async(false, cx, |next| {
                                                    next.recipe.max_height = val;
                                                    next.recipe.preset_name = None;
                                                });
                                            }),
                                        )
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
                                                .bg(Palette::accent_soft())
                                                .border_1()
                                                .border_color(Palette::accent_border())
                                                .text_color(Palette::accent_text())
                                                .font_weight(FontWeight::MEDIUM)
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        this.mutate_active_tab_async(
                                                            true,
                                                            cx,
                                                            |next| {
                                                                next.recipe.codec = VideoCodec::Hevc;
                                                                next.recipe.tune =
                                                                    Some("animation".to_string());
                                                                next.recipe.ten_bit = true;
                                                                next.recipe.aq_mode = Some(3);
                                                                next.recipe.preset_name = None;
                                                                if next.recipe.crf > 21 {
                                                                    next.recipe.crf = 19;
                                                                }
                                                            },
                                                        );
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
                                                                            let next_tune = val_o.clone();
                                                                            this.mutate_active_tab_async(false, cx, |next| {
                                                                                next.recipe.tune = next_tune;
                                                                                next.recipe.preset_name = None;
                                                                            });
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
                                                                            this.mutate_active_tab_async(false, cx, |next| {
                                                                                next.recipe.aq_mode = val;
                                                                                next.recipe.preset_name = None;
                                                                            });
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

#[cfg(test)]
mod recipe_tests {
    use super::apply_builtin_tier_preserving_rules;
    use crate::models::{
        CompatOverrides, DenoiseFilter, EncodeRecipe, PresetFamily, PresetVariant, VideoCodec,
        VideoTransform,
    };

    #[::core::prelude::v1::test]
    fn tier_and_codec_switches_preserve_user_rules_and_clear_preset_name() {
        let mut r = EncodeRecipe::archive_balanced_default();
        r.preset_name = Some("Custom Saved".to_string());
        r.max_height = Some(1080);
        r.denoise_filter = DenoiseFilter::ChromaSpeckles;
        r.video_transform = VideoTransform::Rotate90Cw;
        r.tolerant_decode = true;
        r.compat_overrides = CompatOverrides {
            allow_pix_fmt_convert: true,
            ..CompatOverrides::default()
        };
        r.custom_flags = Some("-an".to_string());
        r.tune = Some("animation".to_string());

        apply_builtin_tier_preserving_rules(&mut r, Some(PresetVariant::Best), None);
        assert_eq!(r.family, PresetFamily::Archive);
        assert_eq!(r.variant, PresetVariant::Best);
        assert_eq!(r.codec, VideoCodec::Hevc);
        assert_eq!(r.crf, 17);
        assert_eq!(r.effort, "slower");
        assert_eq!(r.preset_name, None);
        assert_eq!(r.tune, None);
        assert_eq!(r.max_height, Some(1080));
        assert_eq!(r.denoise_filter, DenoiseFilter::ChromaSpeckles);
        assert_eq!(r.video_transform, VideoTransform::Rotate90Cw);
        assert!(r.tolerant_decode);
        assert!(r.compat_overrides.allow_pix_fmt_convert);
        assert_eq!(r.custom_flags.as_deref(), Some("-an"));

        apply_builtin_tier_preserving_rules(&mut r, None, Some(VideoCodec::Av1));
        assert_eq!(r.codec, VideoCodec::Av1);
        assert_eq!(r.crf, 22);
        assert_eq!(r.effort, "3");
        assert_eq!(r.max_height, Some(1080));
        assert_eq!(r.custom_flags.as_deref(), Some("-an"));
    }
}
