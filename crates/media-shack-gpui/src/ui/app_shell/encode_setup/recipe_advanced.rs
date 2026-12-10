use super::setup_help_btn as help_btn;
use super::super::MediaShackApp;
use crate::models::{ContainerFormat, EncodeRecipe, NamedPreset, QueueTab, VideoCodec};
use crate::ui::components::*;
use crate::ui::palette::SaveNameKind;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(in crate::ui) fn find_matching_preset<'a>(
    recipe: &EncodeRecipe,
    named_presets: &'a [NamedPreset],
) -> Option<&'a NamedPreset> {
    named_presets
        .iter()
        .filter(|pr| recipe.matches_settings(&pr.recipe))
        .find(|pr| recipe.preset_name.as_deref() == Some(pr.name.as_str()))
        .or_else(|| {
            named_presets
                .iter()
                .find(|pr| recipe.matches_settings(&pr.recipe))
        })
}

impl MediaShackApp {
    pub(super) fn append_encode_setup_recipe_advanced(
        &self,
        card: Div,
        tab: &QueueTab,
        cx: &mut Context<Self>,
    ) -> Div {
        let recipe = tab.recipe.clone();
        let is_av1 = recipe.codec == VideoCodec::Av1;
        let named_presets = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.clone())
            .unwrap_or_default();

        let help_tenbit = self.transcode.setup_help_open.contains("tenbit");
        let help_tolerant = self.transcode.setup_help_open.contains("tolerant");
        let help_fgs = self.transcode.setup_help_open.contains("fgs");
        let help_hevc_nr = self.transcode.setup_help_open.contains("hevc_nr");
        let help_vf_denoise = self.transcode.setup_help_open.contains("vf_denoise");
        let help_transform = self.transcode.setup_help_open.contains("video_transform");
        let help_flags = self.transcode.setup_help_open.contains("flags");
        let help_compat = self.transcode.setup_help_open.contains("compat");
        let is_mp4 = recipe.container == ContainerFormat::Mp4;

        let tab_10bit = tab.clone();
        let tab_tolerant = tab.clone();
        let tab_fgs = tab.clone();
        let tab_hevc_nr = tab.clone();
        let tab_clr_flags = tab.clone();

        let flag_presets: [(&str, &str); 3] = [
            ("1080p", r#"-vf "scale=-2:1080""#),
            ("Deblock", r#"-x265-params "deblock=-1,-1""#),
            ("128k AAC", "-c:a aac -b:a 128k"),
        ];
        let common_flag_options: [(&str, &str); 14] = [
            ("Scale to 1080p", r#"-vf "scale=-2:1080""#),
            ("Scale to 720p", r#"-vf "scale=-2:720""#),
            ("Cap FPS at 30", r#"-vf "fps=30""#),
            ("Deinterlace (yadif)", r#"-vf "yadif""#),
            ("Audio: 128k AAC", "-c:a aac -b:a 128k"),
            ("Audio: 192k AAC", "-c:a aac -b:a 192k"),
            ("Audio: 128k Opus", "-c:a libopus -b:a 128k"),
            ("Downmix Stereo", "-ac 2"),
            ("Strip Audio", "-an"),
            ("Strip Subtitles", "-sn"),
            ("Strip Metadata", "-map_metadata -1"),
            ("HEVC Deblock (-1,-1)", r#"-x265-params "deblock=-1,-1""#),
            ("Keyframes every 2s (60f)", "-g 60"),
            ("Limit CPU Threads (4)", "-threads 4"),
        ];
        let toggle_flag_snippet = |current: Option<&str>, snippet: &str| -> Option<String> {
            let cur = current.unwrap_or("").trim();
            let next = if cur.contains(snippet) {
                cur.replacen(snippet, "", 1)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            } else if cur.is_empty() {
                snippet.to_string()
            } else {
                format!("{cur} {snippet}")
            };
            if next.is_empty() { None } else { Some(next) }
        };
        let custom_flags_open = self.transcode.custom_flags_menu_open;

        card
            // AV1 Film Grain Synthesis (FGS)
            .when(is_av1, |d| {
                let fg_val = recipe.film_grain.unwrap_or(0);
                let fg_denoise = recipe.film_grain_denoise;
                let fgs_presets: [(u8, &str); 6] = [
                    (0, "Off"),
                    (4, "4"),
                    (8, "8"),
                    (15, "15"),
                    (25, "25"),
                    (40, "40"),
                ];
                let fgs_step_btn = |id: &'static str, delta: i16, label: &'static str, tab_s: QueueTab, cx: &mut Context<Self>| {
                    let target_val = (fg_val as i16 + delta).clamp(0, 50) as u8;
                    let disabled = target_val == fg_val;
                    div()
                        .id(id)
                        .px(px(5.0))
                        .py(px(1.5))
                        .rounded(px(4.0))
                        .bg(Palette::canvas())
                        .border_1()
                        .border_color(Palette::border())
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if disabled {
                            Palette::muted().opacity(0.45)
                        } else {
                            Palette::text()
                        })
                        .when(!disabled, |el| {
                            el.cursor_pointer()
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_s.clone();
                                    next.recipe.film_grain = if target_val > 0 {
                                        Some(target_val)
                                    } else {
                                        None
                                    };
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                        })
                        .child(label)
                };
                let tab_fgs_toggle = tab_fgs.clone();
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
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
                                        .gap(px(5.0))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::muted())
                                        .child("Film Grain Synthesis (FGS)")
                                        .child(help_btn(
                                            "help-btn-fgs",
                                            "fgs",
                                            help_fgs,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .child(fgs_step_btn("fgs-dec-5", -5, "-5", tab_fgs.clone(), cx))
                                        .child(fgs_step_btn("fgs-dec-1", -1, "-", tab_fgs.clone(), cx))
                                        .child(
                                            div()
                                                .min_w(px(46.0))
                                                .flex()
                                                .justify_center()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if fg_val > 0 {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .child(if fg_val > 0 {
                                                    format!("Lv {fg_val}")
                                                } else {
                                                    "Off".to_string()
                                                }),
                                        )
                                        .child(fgs_step_btn("fgs-inc-1", 1, "+", tab_fgs.clone(), cx))
                                        .child(fgs_step_btn("fgs-inc-5", 5, "+5", tab_fgs.clone(), cx)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(3.0))
                                .p(px(2.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .children(fgs_presets.into_iter().map(|(val, lbl)| {
                                    let on = fg_val == val;
                                    let tab_fg = tab_fgs.clone();
                                    div()
                                        .id(SharedString::from(format!("fgs-opt-{val}")))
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
                                                let mut next = tab_fg.clone();
                                                next.recipe.film_grain = if val > 0 {
                                                    Some(val)
                                                } else {
                                                    None
                                                };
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
                        )
                        .when(fg_val > 0, |d| {
                            let pre_denoise_active = recipe.denoise_filter.is_active();
                            d.child(
                                div()
                                    .id("toggle-fgs-denoise")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .pt(px(2.0))
                                    .when(pre_denoise_active, |el| el.opacity(0.65))
                                    .when(!pre_denoise_active, |el| {
                                        el.cursor_pointer().on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                let mut next = tab_fgs_toggle.clone();
                                                next.recipe.film_grain_denoise =
                                                    !next.recipe.film_grain_denoise;
                                                if this
                                                    .backend
                                                    .update_queue_tab(&next)
                                                    .is_ok()
                                                {
                                                    this.reload_meta_only(cx);
                                                }
                                            },
                                        ))
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Denoise before encoding"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(if pre_denoise_active {
                                                        "Auto-off (film-grain-denoise=0) while Pre-Encode Denoise is active"
                                                    } else {
                                                        "MCTF denoise + re-synthesize grain on decode"
                                                    }),
                                            ),
                                    )
                                    .child(render_toggle_pill(!pre_denoise_active && fg_denoise)),
                            )
                        })
                        .when(help_fgs, |d| {
                            let rows: [(&str, &str, &str, &str, &str); 4] = [
                                (
                                    "Off (0)",
                                    "Clean digital image, flat anime cel colors, or crisp text",
                                    "Smooth, stable surfaces with no film texture",
                                    "Modern digital shoots, anime/animation, screen recordings, CGI",
                                    "None (keeps original image as-is)",
                                ),
                                (
                                    "4 – 8",
                                    "Very fine, subtle texture in shadows and skies",
                                    "Light, organic shimmer without looking noisy",
                                    "Modern cinema, DSLR/mirrorless clips, light digital ISO grain",
                                    "Slight smoothing of ultra-fine micro-texture if Denoise is ON",
                                ),
                                (
                                    "12 – 18",
                                    "Noticeable fine film grain across faces, walls, and shadows",
                                    "Classic movie/TV grain that eats bitrate if encoded raw",
                                    "35mm film, Blu-ray movies, older DVD/TV captures",
                                    "Higher CPU time; can look slightly synthetic on very clean scenes",
                                ),
                                (
                                    "25 – 40",
                                    "Coarse, prominent vintage grain or heavy analog speckle",
                                    "Thick, constantly dancing grain across the whole frame",
                                    "16mm/vintage film, gritty 80s–90s movies, very grainy archives",
                                    "Looks overly gritty or washes out detail if set higher than source",
                                ),
                            ];
                            d.child(render_visual_choice_guide(
                                "AV1 Film Grain Synthesis (-svtav1-params): Removes random grain before encoding for smaller files, then re-applies matching synthetic grain on playback.",
                                &rows,
                                Some("Denoise before encoding: Leave ON (film-grain-denoise=1) for max bitrate savings when Pre-Encode Video Denoise is Off. Auto-forces film-grain-denoise=0 when Pre-Encode Video Denoise is active."),
                            ))
                        }),
                )
            })
            // H.265 Noise Reduction (HEVC equivalent for noisy/older video)
            .when(!is_av1, |d| {
                let nr_val = recipe.hevc_denoise.unwrap_or(0);
                let nr_presets: [(u16, &str); 4] = [
                    (0, "Off"),
                    (150, "Light"),
                    (300, "Medium"),
                    (600, "Strong"),
                ];
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::muted())
                                        .child("Noise Reduction (Denoise)")
                                        .child(help_btn(
                                            "help-btn-hevc-nr",
                                            "hevc_nr",
                                            help_hevc_nr,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if nr_val > 0 {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .child(if nr_val > 0 {
                                            format!("NR {nr_val}")
                                        } else {
                                            "Off".to_string()
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(3.0))
                                .p(px(2.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .children(nr_presets.into_iter().map(|(val, lbl)| {
                                    let on = nr_val == val;
                                    let tab_nr = tab_hevc_nr.clone();
                                    div()
                                        .id(SharedString::from(format!("hevc-nr-opt-{val}")))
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
                                                let mut next = tab_nr.clone();
                                                next.recipe.hevc_denoise = if val > 0 {
                                                    Some(val)
                                                } else {
                                                    None
                                                };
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
                        )
                        .when(help_hevc_nr, |d| {
                            d.child(
                                div()
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("H.265 Noise Reduction (-x265-params nr-inter/nr-intra): built-in libx265 DCT denoiser for noisy or older footage (Light=150, Medium=300, Strong=600)."),
                            )
                        }),
                )
            })
            // Pre-Encode Video Denoise (-vf atadenoise / hqdn3d) — codec-agnostic
            .child({
                use media_shack_core::models::DenoiseFilter;
                let tab_vf = tab.clone();
                let cur_vf = recipe.denoise_filter;
                let row1: [(DenoiseFilter, &str, &str); 2] = [
                    (DenoiseFilter::Off, "off", "Off"),
                    (DenoiseFilter::Temporal, "temporal", "Temporal"),
                ];
                let row2: [(DenoiseFilter, &str, &str); 2] = [
                    (DenoiseFilter::ChromaSpeckles, "chroma_speckles", "Chroma Speckles"),
                    (DenoiseFilter::General, "general", "General"),
                ];
                let render_row = |opts: [(DenoiseFilter, &'static str, &'static str); 2], cx: &mut Context<Self>| {
                    div()
                        .flex()
                        .gap(px(3.0))
                        .p(px(2.0))
                        .rounded(px(7.0))
                        .bg(Palette::canvas())
                        .border_1()
                        .border_color(Palette::border())
                        .children(opts.into_iter().map(|(val, key, lbl)| {
                            let on = cur_vf == val;
                            let tab_btn = tab_vf.clone();
                            div()
                                .id(SharedString::from(format!("vf-denoise-opt-{key}")))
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
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_btn.clone();
                                    next.recipe.denoise_filter = val;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(lbl)
                        }))
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::muted())
                                    .child("Pre-Encode Video Denoise")
                                    .child(help_btn(
                                        "help-btn-vf-denoise",
                                        "vf_denoise",
                                        help_vf_denoise,
                                        cx,
                                    )),
                            ),
                    )
                    .child(render_row(row1, cx))
                    .child(render_row(row2, cx))
                    .when(help_vf_denoise, |d| {
                        let rows: [(&str, &str, &str, &str, &str); 4] = [
                            (
                                "Off",
                                "Clean, sharp",
                                "Stable textures",
                                "Modern crisp footage, VR videos, or movies whose film grain you want to keep",
                                "None",
                            ),
                            (
                                "Temporal",
                                "Clean and sharp (no obvious snow or color dots)",
                                "Surfaces crawl, shimmer, boil, or pulse frame-to-frame",
                                "Older digital videos, early H.264/WMV/DivX rips, and \"jumping\" textures",
                                "Slight ghosting or trailing on very fast motion if pushed too hard",
                            ),
                            (
                                "Chroma Speckles",
                                "Red, green, or blue color blotches in shadows and flat walls",
                                "Moving colored confetti/static in dark scenes",
                                "High-ISO night/indoor clips, older phone or camera sensors",
                                "Very slight color softening across small colored details",
                            ),
                            (
                                "General",
                                "Visibly snowy, fuzzy, or messy across both brightness and color",
                                "Heavy all-over static and flicker",
                                "Old camcorders, VHS transfers, very rough low-light archives",
                                "Softens fine skin, hair, and fabric detail the most",
                            ),
                        ];
                        d.child(render_visual_choice_guide(
                            "Pre-Encode Video Denoise (-vf): Runs before encoding (works with HEVC & AV1, and automatically forces AV1 film-grain-denoise=0 to prevent double denoising).",
                            &rows,
                            None,
                        ))
                    })
            })
            // Rotate / Flip (-vf transpose / hflip / vflip)
            .child({
                use media_shack_core::models::VideoTransform;
                let tab_tr = tab.clone();
                let cur_tr = recipe.video_transform;
                let row1: [(VideoTransform, &str, &str); 3] = [
                    (VideoTransform::None, "none", "Off"),
                    (VideoTransform::Rotate90Cw, "rotate_90_cw", "90° CW"),
                    (VideoTransform::Rotate180, "rotate_180", "180°"),
                ];
                let row2: [(VideoTransform, &str, &str); 3] = [
                    (VideoTransform::Rotate90Ccw, "rotate_90_ccw", "90° CCW"),
                    (VideoTransform::FlipHorizontal, "flip_h", "Flip H"),
                    (VideoTransform::FlipVertical, "flip_v", "Flip V"),
                ];
                let render_row = |opts: [(VideoTransform, &'static str, &'static str); 3], cx: &mut Context<Self>| {
                    div()
                        .flex()
                        .gap(px(3.0))
                        .p(px(2.0))
                        .rounded(px(7.0))
                        .bg(Palette::canvas())
                        .border_1()
                        .border_color(Palette::border())
                        .children(opts.into_iter().map(|(val, key, lbl)| {
                            let on = cur_tr == val;
                            let tab_btn = tab_tr.clone();
                            div()
                                .id(SharedString::from(format!("vf-transform-opt-{key}")))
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
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_btn.clone();
                                    next.recipe.video_transform = val;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(lbl)
                        }))
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::muted())
                                    .child("Rotate / Flip")
                                    .child(help_btn(
                                        "help-btn-video-transform",
                                        "video_transform",
                                        help_transform,
                                        cx,
                                    )),
                            ),
                    )
                    .child(render_row(row1, cx))
                    .child(render_row(row2, cx))
                    .when(help_transform, |d| {
                        d.child(
                            div()
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Rotate / Flip (-vf): Bakes orientation into the encoded video and clears input rotation metadata. 90° CW (transpose=1), 180° (hflip,vflip), 90° CCW (transpose=2), Flip H (hflip), Flip V (vflip)."),
                        )
                    })
            })
            // 10-bit Color Depth toggle
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .id("toggle-10bit")
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt(px(2.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = tab_10bit.clone();
                                next.recipe.ten_bit = !next.recipe.ten_bit;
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
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::text())
                                            .child("10-bit Color Depth")
                                            .child(help_btn(
                                                "help-btn-tenbit",
                                                "tenbit",
                                                help_tenbit,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("On by default (HEVC Main 10 & AV1)"),
                                    ),
                            )
                            .child(render_toggle_pill(recipe.ten_bit)),
                    )
                    .when(help_tenbit, |d| {
                        d.child(
                            div()
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("On: 10-bit (yuv420p10le) gives smoother gradients and less banding (~15-25% slower). Off: 8-bit (yuv420p) for faster encodes and legacy players."),
                        )
                    }),
            )
            // Tolerant Decode toggle
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .id("toggle-tolerant-decode")
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt(px(2.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = tab_tolerant.clone();
                                next.recipe.tolerant_decode = !next.recipe.tolerant_decode;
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
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::text())
                                            .child("Tolerant Decode")
                                            .child(help_btn(
                                                "help-btn-tolerant",
                                                "tolerant",
                                                help_tolerant,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Skip corrupt input frames instead of aborting"),
                                    ),
                            )
                            .child(render_toggle_pill(recipe.tolerant_decode)),
                    )
                    .when(help_tolerant, |d| {
                        d.child(
                            div()
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Off (default): Strict mode (-xerror) aborts on corrupt packets. On: Omits -xerror and adds -err_detect ignore_err -fflags +discardcorrupt+genpts to conceal/skip damaged frames and finish encoding."),
                        )
                    }),
            )
            // Custom FFmpeg Flags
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
                                    .child("Custom FFmpeg Flags")
                                    .child(help_btn(
                                        "help-btn-flags",
                                        "flags",
                                        help_flags,
                                        cx,
                                    )),
                            )
                            .when(
                                recipe
                                    .custom_flags
                                    .as_deref()
                                    .map(|s| !s.trim().is_empty())
                                    .unwrap_or(false),
                                |row| {
                                    row.child(
                                        div()
                                            .id("btn-clr-custom-flags")
                                            .cursor_pointer()
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(
                                                move |this, _, window, cx| {
                                                    let mut next =
                                                        tab_clr_flags.clone();
                                                    next.recipe.custom_flags = None;
                                                    this.transcode.custom_flags_input.update(cx, |s, cx| {
                                                        s.set_value(String::new(), window, cx);
                                                    });
                                                    if this
                                                        .backend
                                                        .update_queue_tab(&next)
                                                        .is_ok()
                                                    {
                                                        this.reload_meta_only(cx);
                                                    }
                                                },
                                            ))
                                            .child("Clear"),
                                    )
                                },
                            ),
                    )
                    .child(Input::new(&self.transcode.custom_flags_input).with_size(ComponentSize::XSmall))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.0))
                            .children(flag_presets.into_iter().map(
                                |(lbl, flg)| {
                                    let on = recipe
                                        .custom_flags
                                        .as_deref()
                                        .map(|s| s.contains(flg))
                                        .unwrap_or(false);
                                    let tab_f = tab.clone();
                                    let flg_s = flg.to_string();
                                    div()
                                        .id(SharedString::from(format!(
                                            "cflg-{lbl}"
                                        )))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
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
                                        .on_click(cx.listener(
                                            move |this, _, window, cx| {
                                                let mut next = tab_f.clone();
                                                let cur = this.transcode.custom_flags_input.read(cx).value().to_string();
                                                let updated = toggle_flag_snippet(Some(&cur), &flg_s);
                                                this.transcode.custom_flags_input.update(cx, |s, cx| {
                                                    s.set_value(updated.clone().unwrap_or_default(), window, cx);
                                                });
                                                next.recipe.custom_flags = updated;
                                                if this
                                                    .backend
                                                    .update_queue_tab(&next)
                                                    .is_ok()
                                                {
                                                    this.reload_meta_only(cx);
                                                }
                                            },
                                        ))
                                        .child(format!("{} {lbl}", if on { "✓" } else { "+" }))
                                },
                            )),
                    )
                    .child({
                        let tab_for_cflg = tab.clone();
                        let current_flags_str = recipe.custom_flags.clone().unwrap_or_default();
                        div()
                            .relative()
                            .w_full()
                            .child(
                                div()
                                    .id("btn-common-flags-dropdown")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .h(px(28.0))
                                    .w_full()
                                    .px(px(9.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(if custom_flags_open {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border_strong()
                                    })
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transcode.custom_flags_menu_open = !this.transcode.custom_flags_menu_open;
                                        if this.transcode.custom_flags_menu_open {
                                            this.transcode.tune_menu_open = false;
                                            this.transcode.aq_menu_open = false;
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child("Add common flag…"),
                                    )
                                    .child(lucide_icon(
                                        if custom_flags_open {
                                            IconName::ChevronUp
                                        } else {
                                            IconName::ChevronDown
                                        },
                                        12.0,
                                        Palette::muted(),
                                    )),
                            )
                            .when(custom_flags_open, |el| {
                                el.child(deferred(
                                    dropdown_menu_surface_base()
                                        .id("common-flags-popover")
                                        .absolute()
                                        .top(px(32.0))
                                        .left_0()
                                        .right_0()
                                        .max_h(px(260.0))
                                        .overflow_y_scroll()
                                        .gap(px(2.0))
                                        .children(common_flag_options.into_iter().enumerate().map(|(idx, (lbl, flg))| {
                                            let on = current_flags_str.contains(flg);
                                            let tab_opt = tab_for_cflg.clone();
                                            let flg_s = flg.to_string();
                                            div()
                                                .id(SharedString::from(format!("cflg-opt-{idx}")))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .px(px(8.0))
                                                .py(px(5.0))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .text_xs()
                                                .bg(if on { Palette::hover_bg() } else { rgba(0x00000000) })
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.transcode.custom_flags_menu_open = false;
                                                    let mut next = tab_opt.clone();
                                                    let cur = this.transcode.custom_flags_input.read(cx).value().to_string();
                                                    let updated = toggle_flag_snippet(Some(&cur), &flg_s);
                                                    this.transcode.custom_flags_input.update(cx, |s, cx| {
                                                        s.set_value(updated.clone().unwrap_or_default(), window, cx);
                                                    });
                                                    next.recipe.custom_flags = updated;
                                                    if this.backend.update_queue_tab(&next).is_ok() {
                                                        this.reload_meta_only(cx);
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .text_color(Palette::text())
                                                                .font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                                                                .truncate()
                                                                .child(lbl),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(Palette::muted())
                                                                .truncate()
                                                                .child(flg),
                                                        ),
                                                )
                                                .when(on, |r| {
                                                    r.child(lucide_icon(IconName::Check, 12.0, Palette::accent_text()))
                                                })
                                        })),
                                ))
                            })
                    })
                    .when(help_flags, |d| {
                        d.child(
                            div()
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Type any FFmpeg output flags above, toggle a quick chip, or pick from the common flags dropdown (saved with queue profiles and presets)."),
                        )
                    }),
            )
            // Gated Video & Compatibility (applies to all queued jobs & saved presets)
            .child({
                let ov = recipe.compat_overrides.clone();
                let tab_force = tab.clone();
                let tab_deint = tab.clone();
                let tab_pix = tab.clone();
                let tab_hdr = tab.clone();
                let tab_aac = tab.clone();
                let tab_sub = tab.clone();
                let tab_omit = tab.clone();
                let hdr_mode: &str = if ov.tonemap_hdr_to_sdr {
                    "sdr"
                } else if ov.allow_hdr_encode {
                    "hdr"
                } else {
                    "gate"
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::muted())
                            .child("Gated Video & Compatibility")
                            .child(help_btn("help-btn-compat", "compat", help_compat, cx)),
                    )
                    .child(
                        div()
                            .id("toggle-compat-force-override")
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt(px(2.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = tab_force.clone();
                                next.recipe.compat_overrides.force_override_gates =
                                    !next.recipe.compat_overrides.force_override_gates;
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
                                            .child("Force Override All Gates (Never Block)"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Bypass all gated video & MP4 compatibility blocks"),
                                    ),
                            )
                            .child(render_toggle_pill(ov.force_override_gates)),
                    )
                    .child(
                        div()
                            .id("toggle-compat-deinterlace")
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt(px(2.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = tab_deint.clone();
                                next.recipe.compat_overrides.allow_deinterlace =
                                    !next.recipe.compat_overrides.allow_deinterlace;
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
                                            .child("Allow Deinterlace (bwdif)"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Deinterlace first (before scale & denoise)"),
                                    ),
                            )
                            .child(render_toggle_pill(ov.allow_deinterlace)),
                    )
                    .child(
                        div()
                            .id("toggle-compat-pixfmt")
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt(px(2.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = tab_pix.clone();
                                next.recipe.compat_overrides.allow_pix_fmt_convert =
                                    !next.recipe.compat_overrides.allow_pix_fmt_convert;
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
                                            .child("Convert Pixel Format → 4:2:0"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Allow 4:2:2 / 4:4:4 / legacy pixel formats"),
                                    ),
                            )
                            .child(render_toggle_pill(ov.allow_pix_fmt_convert)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("HDR Handling"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(3.0))
                                    .p(px(2.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .children(
                                        [
                                            ("gate", "Gate (Ask)"),
                                            ("sdr", "HDR → SDR"),
                                            ("hdr", "Allow HDR"),
                                        ]
                                        .into_iter()
                                        .map(|(key, lbl)| {
                                            let on = hdr_mode == key;
                                            let tab_h = tab_hdr.clone();
                                            div()
                                                .id(SharedString::from(format!("compat-hdr-{key}")))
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
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = tab_h.clone();
                                                    next.recipe.compat_overrides.tonemap_hdr_to_sdr =
                                                        key == "sdr";
                                                    next.recipe.compat_overrides.allow_hdr_encode =
                                                        key == "hdr";
                                                    if this.backend.update_queue_tab(&next).is_ok() {
                                                        this.reload_meta_only(cx);
                                                    }
                                                }))
                                                .child(lbl)
                                        }),
                                    ),
                            ),
                    )
                    .when(is_mp4, |d| {
                        d.child(
                            div()
                                .id("toggle-compat-mp4-aac")
                                .flex()
                                .items_center()
                                .justify_between()
                                .pt(px(2.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_aac.clone();
                                    next.recipe.compat_overrides.allow_mp4_audio_aac_fallback =
                                        !next.recipe.compat_overrides.allow_mp4_audio_aac_fallback;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::text())
                                        .child("MP4 Audio → AAC"),
                                )
                                .child(render_toggle_pill(ov.allow_mp4_audio_aac_fallback)),
                        )
                        .child(
                            div()
                                .id("toggle-compat-mp4-sub")
                                .flex()
                                .items_center()
                                .justify_between()
                                .pt(px(2.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_sub.clone();
                                    next.recipe.compat_overrides.allow_mp4_sub_mov_text_fallback =
                                        !next.recipe.compat_overrides.allow_mp4_sub_mov_text_fallback;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::text())
                                        .child("MP4 Subs → mov_text"),
                                )
                                .child(render_toggle_pill(ov.allow_mp4_sub_mov_text_fallback)),
                        )
                        .child(
                            div()
                                .id("toggle-compat-mp4-omit")
                                .flex()
                                .items_center()
                                .justify_between()
                                .pt(px(2.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = tab_omit.clone();
                                    next.recipe.compat_overrides.omit_incompatible_tracks =
                                        !next.recipe.compat_overrides.omit_incompatible_tracks;
                                    if this.backend.update_queue_tab(&next).is_ok() {
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::text())
                                        .child("Omit Incompatible MP4 Tracks"),
                                )
                                .child(render_toggle_pill(ov.omit_incompatible_tracks)),
                        )
                    })
                    .when(help_compat, |d| {
                        d.child(
                            div()
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Applies to all queued jobs and saves with presets. Filter order: bwdif deinterlace always runs first, before max-resolution scale, HDR→SDR tonemap, pre-encode denoise, and rotate/flip."),
                        )
                    })
            })
            // Saved Presets (+ Save Preset & Delete)
            .child({
                let qid_pr = tab.id.clone();
                let matched_preset = find_matching_preset(&recipe, &named_presets);
                let matched_preset_id = matched_preset.map(|pr| pr.id.clone());
                let matched_preset_name = matched_preset.map(|pr| pr.name.clone());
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
                                    .child("Saved Presets"),
                            )
                            .child(
                                div()
                                    .id("btn-save-named-preset")
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_save_name_modal(SaveNameKind::Preset, window, cx);
                                    }))
                                    .child("+ Save Preset"),
                            ),
                    )
                    .when(!named_presets.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(4.0))
                                .children(named_presets.into_iter().map(|pr| {
                                    let on = matched_preset_id.as_deref()
                                        == Some(pr.id.as_str());
                                    let qid_p = qid_pr.clone();
                                    let pid = pr.id.clone();
                                    let pid_del = pr.id.clone();
                                    div()
                                        .id(SharedString::from(format!(
                                            "preset-{}",
                                            pr.id
                                        )))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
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
                                            Palette::text()
                                        })
                                        .on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                if let Ok(updated) = this
                                                    .backend
                                                    .apply_named_preset_to_queue(
                                                        &qid_p, &pid,
                                                    )
                                                {
                                                    let max_c = updated
                                                        .recipe
                                                        .codec
                                                        .crf_range()
                                                        .1
                                                        as f32;
                                                    this.transcode.crf_slider.update(
                                                        cx,
                                                        |st, cx| {
                                                            st.set_range_and_value(
                                                                0.0,
                                                                max_c,
                                                                updated.recipe.crf
                                                                    as f32,
                                                                cx,
                                                            );
                                                        },
                                                    );
                                                    this.reload_meta_only(cx);
                                                }
                                            },
                                        ))
                                        .when(on, |b| {
                                            b.child(lucide_icon(
                                                IconName::Check,
                                                10.5,
                                                Palette::accent_text(),
                                            ))
                                        })
                                        .child(pr.name)
                                        .child({
                                            let confirming = self.transcode.confirm_delete_preset_id.as_deref() == Some(pid_del.as_str());
                                            if confirming {
                                                let pid_confirm = pid_del.clone();
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(3.0))
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!("del-pr-ok-{pid_confirm}")))
                                                            .px(px(5.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(Palette::danger())
                                                            .text_color(Palette::accent_fg())
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.transcode.confirm_delete_preset_id = None;
                                                                match this.backend.delete_named_preset(&pid_confirm) {
                                                                    Ok(()) => {
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                    Err(e) => {
                                                                        this.settings.settings_banner = Some(format!("Failed to delete preset: {e}"));
                                                                        this.settings.settings_banner_is_error = true;
                                                                        cx.notify();
                                                                    }
                                                                }
                                                            }))
                                                            .child("Delete?"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!("del-pr-cancel-{pid_del}")))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.transcode.confirm_delete_preset_id = None;
                                                                cx.notify();
                                                            }))
                                                            .child(lucide_icon(IconName::X, 10.0, Palette::muted())),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .id(SharedString::from(format!("del-pr-{pid_del}")))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.transcode.confirm_delete_preset_id = Some(pid_del.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(IconName::X, 10.0, Palette::muted()))
                                                    .into_any_element()
                                            }
                                        })
                                })),
                        )
                    })
                    .when_some(matched_preset_name, |d, name| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .pt(px(2.0))
                                .text_size(px(11.0))
                                .text_color(Palette::ok())
                                .child(lucide_icon(IconName::Check, 11.0, Palette::ok()))
                                .child(format!("Matches saved preset \"{name}\"")),
                        )
                    })
            })
    }
}

fn render_visual_choice_guide(
    intro: &str,
    rows: &[(&str, &str, &str, &str, &str)],
    footer_note: Option<&str>,
) -> Div {
    let field_row = |label: &'static str, value: &str| {
        div()
            .flex()
            .gap(px(4.0))
            .text_size(px(10.5))
            .child(
                div()
                    .w(px(58.0))
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(Palette::text())
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(Palette::muted())
                    .child(value.to_string()),
            )
    };

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(8.0))
        .rounded(px(7.0))
        .bg(Palette::canvas())
        .border_1()
        .border_color(Palette::border())
        .child(
            div()
                .text_xs()
                .text_color(Palette::muted())
                .child(intro.to_string()),
        )
        .children(rows.iter().map(|(mode, paused, playing, best_for, tradeoff)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.5))
                .p(px(6.0))
                .rounded(px(6.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::accent_text())
                        .child((*mode).to_string()),
                )
                .child(field_row("Paused:", paused))
                .child(field_row("Playing:", playing))
                .child(field_row("Best for:", best_for))
                .child(field_row("Watch for:", tradeoff))
        }))
        .when_some(footer_note, |d, note| {
            d.child(
                div()
                    .pt(px(2.0))
                    .text_size(px(10.5))
                    .text_color(Palette::muted())
                    .child(note.to_string()),
            )
        })
}
