use super::job_recipe_help::RecipeHelp;
use crate::ui::components::buttons::question_button;
use crate::models::{
    ContainerFormat, DenoiseFilter, EncodeRecipe, PresetFamily, PresetVariant, VideoCodec,
    VideoTransform,
};
use crate::ui::app_shell::{crf_markers_for_codec, MediaShackApp};
use crate::ui::components::{
    lucide_icon, modal_backdrop, modal_btn, modal_scroll_region, render_toggle_pill,
    slider_marker_row, slider_value_pill, SliderPreset, SliderScale,
};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const QUICK_CUSTOM_FLAGS: &[(&str, &str)] = &[
    ("1080p", "-vf \"scale=-2:1080\""),
    ("Deblock", "-x265-params \"deblock=-1,-1\""),
    ("128k AAC", "-c:a aac -b:a 128k"),
];

const COMMON_CUSTOM_FLAGS: &[(&str, &str)] = &[
    ("Scale to 1080p", "-vf \"scale=-2:1080\""),
    ("Scale to 720p", "-vf \"scale=-2:720\""),
    ("Cap FPS at 30", "-vf \"fps=30\""),
    ("Deinterlace (yadif)", "-vf \"yadif\""),
    ("Audio: 128k AAC", "-c:a aac -b:a 128k"),
    ("Audio: 192k AAC", "-c:a aac -b:a 192k"),
    ("Audio: 128k Opus", "-c:a libopus -b:a 128k"),
    ("Downmix Stereo", "-ac 2"),
    ("Strip Audio", "-an"),
    ("Strip Subtitles", "-sn"),
    ("Strip Metadata", "-map_metadata -1"),
    ("HEVC Deblock (-1,-1)", "-x265-params \"deblock=-1,-1\""),
    ("Keyframes every 2s (60f)", "-g 60"),
    ("Limit CPU Threads (4)", "-threads 4"),
];

fn apply_recipe_codec_or_variant_defaults(recipe: &mut EncodeRecipe) {
    let mut base =
        EncodeRecipe::default_for(recipe.family, recipe.variant, recipe.codec, recipe.container);
    base.max_height = recipe.max_height;
    base.denoise_filter = recipe.denoise_filter;
    base.video_transform = recipe.video_transform;
    base.tolerant_decode = recipe.tolerant_decode;
    base.custom_flags = recipe.custom_flags.clone();
    base.compat_overrides = recipe.compat_overrides.clone();
    base.is_custom = !base.matches_builtin_defaults();
    *recipe = base;
}

fn je_crf_tier(crf: u32, is_av1: bool) -> &'static str {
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

fn je_fgs_tier(val: u8) -> &'static str {
    match val {
        0 => "Off",
        1..=8 => "Subtle",
        9..=18 => "Film",
        19..=35 => "Heavy",
        _ => "Extreme",
    }
}

impl MediaShackApp {
    pub(in crate::ui) fn sync_job_edit_sliders(&mut self, cx: &mut Context<Self>) {
        let r = self.transcode.job_edit_recipe.clone();
        let is_av1 = r.codec == VideoCodec::Av1;
        let max_c = r.codec.crf_range().1 as f32;
        let cur_crf = r.crf as f32;
        let cur_fgs = r.film_grain.unwrap_or(0) as f32;
        self.transcode.syncing_setup_controls = true;
        self.transcode.job_edit_crf_slider.update(cx, |st, cx| {
            st.set_scale_and_markers(SliderScale::Piecewise, crf_markers_for_codec(is_av1), cx);
            st.set_range_and_value(0.0, max_c, cur_crf, cx);
        });
        self.transcode.job_edit_fgs_slider.update(cx, |st, cx| {
            st.set_range_and_value(0.0, 50.0, cur_fgs, cx);
        });
        self.transcode.syncing_setup_controls = false;
    }

    fn sync_job_edit_auto_dest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transcode.job_edit_confirm_dup_requeue = false;
        if !self.transcode.job_edit_auto_dest || self.transcode.job_edit_source_path.is_empty() {
            return;
        }
        let current_val = self.transcode.job_edit_dest_input.read(cx).value().trim().to_string();
        if current_val != self.transcode.job_edit_orig_dest.trim() {
            self.transcode.job_edit_auto_dest = false;
            return;
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let src_path = std::path::Path::new(&self.transcode.job_edit_source_path);
        let dest_root = tab
            .destination_root
            .as_deref()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                let derived = media_shack_core::planner::derive_destination_root_from_job(
                    std::path::Path::new(&self.transcode.job_edit_orig_dest),
                    std::path::Path::new(&self.transcode.job_edit_source_rel_path),
                );
                if derived.as_os_str().is_empty() {
                    src_path
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("."))
                        .to_path_buf()
                } else {
                    derived
                }
            });
        let mut reserved = std::collections::HashSet::new();
        if let Ok(next_path) = media_shack_core::planner::resolve_destination_path_with_config(
            src_path,
            std::path::Path::new(&self.transcode.job_edit_source_rel_path),
            &dest_root,
            &self.transcode.job_edit_recipe,
            &tab.output_config,
            &mut reserved,
        ) {
            let next_str = next_path.to_string_lossy().to_string();
            self.transcode.job_edit_orig_dest = next_str.clone();
            self.transcode.job_edit_dest_input.update(cx, |s, cx| {
                s.set_value(next_str, window, cx);
            });
        }
    }

    fn job_edit_has_duplicate_in_queue(&self, recipe: &EncodeRecipe) -> bool {
        let qid = self.active_queue_id();
        if qid.is_empty() || self.transcode.job_edit_source_path.is_empty() {
            return false;
        }
        let Ok(jobs) = self.backend.scheduler.db.list_jobs_for_queue(&qid) else {
            return false;
        };
        jobs.iter().any(|j| {
            j.status != crate::models::JobStatus::Listed
                && j.source_path == self.transcode.job_edit_source_path
                && j.recipe.matches_settings(recipe)
        })
    }

    fn toggle_job_edit_custom_flag(
        &mut self,
        flag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.transcode.job_edit_confirm_dup_requeue = false;
        let cur = self
            .transcode
            .job_edit_custom_flags_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let next = if cur.contains(flag) {
            cur.replace(flag, "")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        } else if cur.is_empty() {
            flag.to_string()
        } else {
            format!("{cur} {flag}")
        };
        self.transcode.job_edit_custom_flags_input.update(cx, |s, cx| {
            s.set_value(next, window, cx);
        });
        cx.notify();
    }

    pub(super) fn render_job_edit_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(job_id) = self.transcode.job_edit_id.clone() else {
            return div().into_any_element();
        };
        let r = self.transcode.job_edit_recipe.clone();
        let ov = self.transcode.job_edit_compat_overrides.clone();
        let is_listed = self.transcode.job_edit_is_listed;
        let can_apply = self.transcode.job_edit_can_apply;
        let can_requeue = self.transcode.job_edit_can_requeue;
        let confirm_dup_requeue = self.transcode.job_edit_confirm_dup_requeue;
        let preset_editor_open = self.transcode.job_edit_preset_editor_open;
        let confirm_delete_preset_id = self.transcode.job_edit_confirm_delete_preset_id.clone();
        let custom_flags_menu_open = self.transcode.job_edit_custom_flags_menu_open;
        let file_name = self.transcode.job_edit_file_name.clone();
        let status_label = self.transcode.job_edit_status_label.clone();
        let orig_dest = self.transcode.job_edit_orig_dest.clone();
        let requeue_block_reason = self.transcode.job_edit_requeue_block_reason.clone();
        let collapsed_set = &self.transcode.job_edit_collapsed_sections;
        let is_av1 = r.codec == VideoCodec::Av1;
        let show_encode = r.family != PresetFamily::Remux;
        let show_mp4_compat = r.container == ContainerFormat::Mp4;
        let show_advanced = show_encode || show_mp4_compat;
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
        let has_presets = true;

        let mut cmp_recipe = r.clone();
        cmp_recipe.compat_overrides = ov.clone();
        let matched_preset = crate::ui::app_shell::encode_setup::find_matching_preset(
            &cmp_recipe,
            &named_presets,
        );
        let has_matched_preset = matched_preset.is_some();
        let matched_preset_id = matched_preset.map(|pr| pr.id.clone());
        let matched_preset_name = matched_preset.map(|pr| pr.name.clone());
        let preset_badge: (String, bool) = if let Some(pr) = matched_preset {
            (format!("Matches saved preset \"{}\"", pr.name), true)
        } else if let Some(ref name) = r.preset_name {
            (format!("Preset: {name} (modified)"), false)
        } else if r.matches_builtin_defaults() {
            (
                format!(
                    "Built-in {}",
                    if r.variant == PresetVariant::Best {
                        "Best"
                    } else {
                        "Balanced"
                    }
                ),
                false,
            )
        } else {
            ("Custom".to_string(), false)
        };

        let effort_opts: &[(&str, &str)] = if is_av1 {
            &[("6", "P6"), ("5", "P5"), ("4", "P4"), ("3", "P3")]
        } else {
            &[
                ("medium", "Medium"),
                ("slow", "Slow"),
                ("slower", "Slower"),
                ("veryslow", "Veryslow"),
            ]
        };

        // Concise collapsed header summaries matching Tauri
        let presets_summary = if let Some(pr) = matched_preset {
            pr.name.clone()
        } else if let Some(ref name) = r.preset_name {
            format!("{name} (modified)")
        } else {
            "Custom".to_string()
        };
        let effort_label = effort_opts
            .iter()
            .find(|(k, _)| *k == r.effort.as_str())
            .map(|(_, l)| *l)
            .unwrap_or(r.effort.as_str());
        let cont_label = match r.container {
            ContainerFormat::Mkv => "MKV",
            ContainerFormat::Mp4 => "MP4",
        };
        let format_summary = if show_encode {
            format!(
                "{} · {cont_label} · CRF {} · {effort_label}",
                if is_av1 { "AV1" } else { "HEVC" },
                r.crf
            )
        } else {
            format!("Remux · {cont_label}")
        };
        let processing_summary = {
            let mut parts: Vec<String> = Vec::new();
            parts.push(match r.max_height {
                Some(h) if h > 0 => format!("{h}p"),
                _ => "Original".to_string(),
            });
            match r.video_transform {
                VideoTransform::None => {}
                VideoTransform::Rotate90Cw => parts.push("90° CW".to_string()),
                VideoTransform::Rotate180 => parts.push("180°".to_string()),
                VideoTransform::Rotate90Ccw => parts.push("90° CCW".to_string()),
                VideoTransform::FlipHorizontal => parts.push("Flip H".to_string()),
                VideoTransform::FlipVertical => parts.push("Flip V".to_string()),
            }
            if is_av1 {
                if let Some(fg) = r.film_grain.filter(|v| *v > 0) {
                    parts.push(format!("FGS {fg}"));
                }
            } else {
                if let Some(ref t) = r.tune {
                    parts.push(format!("Tune: {t}"));
                }
                if let Some(nr) = r.hevc_denoise.filter(|v| *v > 0) {
                    parts.push(format!("NR {nr}"));
                }
            }
            match r.denoise_filter {
                DenoiseFilter::Off => {}
                DenoiseFilter::Temporal => parts.push("Denoise: Temporal".to_string()),
                DenoiseFilter::ChromaSpeckles => parts.push("Denoise: Chroma".to_string()),
                DenoiseFilter::General => parts.push("Denoise: General".to_string()),
            }
            parts.join(" · ")
        };
        let advanced_summary = {
            let mut parts: Vec<String> = Vec::new();
            if show_encode {
                parts.push(if r.ten_bit { "10-bit" } else { "8-bit" }.to_string());
                if r.tolerant_decode {
                    parts.push("Tolerant".to_string());
                }
                if !self
                    .transcode
                    .job_edit_custom_flags_input
                    .read(cx)
                    .value()
                    .trim()
                    .is_empty()
                {
                    parts.push("Flags".to_string());
                }
            }
            if ov.force_override_gates {
                parts.push("Override All Gates".to_string());
            } else {
                let mut g: Vec<&'static str> = Vec::new();
                if show_encode {
                    if ov.allow_deinterlace {
                        g.push("Deint");
                    }
                    if ov.allow_pix_fmt_convert {
                        g.push("4:2:0");
                    }
                    if ov.tonemap_hdr_to_sdr {
                        g.push("HDR→SDR");
                    } else if ov.allow_hdr_encode {
                        g.push("Allow HDR");
                    }
                }
                if show_mp4_compat {
                    if ov.allow_mp4_audio_aac_fallback {
                        g.push("AAC");
                    }
                    if ov.allow_mp4_sub_mov_text_fallback {
                        g.push("Subs");
                    }
                    if ov.omit_incompatible_tracks {
                        g.push("Omit");
                    }
                }
                if g.is_empty() {
                    parts.push("Default gates".to_string());
                } else {
                    parts.push(g.join(", "));
                }
            }
            parts.join(" · ")
        };
        let dest_summary = {
            let raw = self.transcode.job_edit_dest_input.read(cx).value();
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                "Auto-generate".to_string()
            } else {
                std::path::Path::new(trimmed)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| trimmed.to_string())
            }
        };

        // Ordered visible jump sections (indices match direct children of job-edit-scroll 1:1)
        let mut jump_sections: Vec<(&'static str, &'static str)> = Vec::with_capacity(5);
        if has_presets {
            jump_sections.push(("presets", "Presets"));
        }
        jump_sections.push(("format", "Format & Quality"));
        if show_encode {
            jump_sections.push(("processing", "Video Processing"));
        }
        if show_advanced {
            jump_sections.push(("advanced", "Advanced & Compat"));
        }
        jump_sections.push(("destination", "Destination"));

        let seg_btn = |id: SharedString, label: &'static str, active: bool| {
            div()
                .id(id)
                .flex_1()
                .py(px(4.0))
                .px(px(6.0))
                .rounded(px(5.0))
                .flex()
                .justify_center()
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
                .child(label)
        };

        let seg_bar = || {
            div()
                .flex()
                .gap(px(3.0))
                .p(px(2.0))
                .rounded(px(7.0))
                .bg(Palette::canvas())
                .border_1()
                .border_color(Palette::border())
        };

        let help_owner = cx.weak_entity();
        let active_help = self.transcode.job_edit_help.as_ref().map(|(id, ..)| *id);
        let setting_row = |title: String, desc: &'static str, first: bool, ctrl: AnyElement| {
            let help = RecipeHelp::for_setting(&title);
            let active = help.is_some_and(|help| Some(help.button) == active_help);
            div()
                .flex().flex_col().py(px(8.0))
                .when(!first, |row| row.border_t_1().border_color(Palette::border()))
                .child(
                    div().flex().items_center().justify_between().gap(px(14.0))
                        .child(
                            div().flex_1().min_w_0().flex().flex_col().gap(px(1.5))
                                .child(
                                    div().flex().items_center().gap(px(4.0))
                                        .child(div().min_w_0().text_xs().font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::text()).child(title))
                                        .when_some(help, |title, help| {
                                            let owner = help_owner.clone();
                                            let focus = &self.transcode.job_edit_help_focus[help.slot];
                                            let capture = focus.clone();
                                            title.child(question_button(help.button, help.label, active, focus,
                                                move |_, window, cx| {
                                                    cx.stop_propagation();
                                                    window.focus(&capture, cx);
                                                    let _ = owner.update(cx, |this, cx| {
                                                        this.transcode.job_edit_help = if active { None } else {
                                                            Some((help.button, help.section, capture.clone()))
                                                        };
                                                        cx.notify();
                                                    });
                                                }))
                                        }),
                                )
                                .child(div().text_size(px(10.5)).text_color(Palette::muted()).child(desc)),
                        )
                        .child(ctrl),
                )
                .when_some(help.filter(|_| active), |row, help| {
                    row.child(div().pt(px(6.)).child(help.render()))
                })
        };

        let card_header = |key: &'static str,
                           title: &'static str,
                           summary: String,
                           is_ok: bool,
                           is_collapsed: bool,
                           cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("je-card-hdr-{key}")))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(8.0))
                .hover(|s| s.bg(Palette::surface()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.transcode.job_edit_help.as_ref().is_some_and(|(_, section, _)| *section == key) {
                        this.transcode.job_edit_help = None;
                    }
                    if !this.transcode.job_edit_collapsed_sections.remove(key) {
                        this.transcode.job_edit_collapsed_sections.insert(key);
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(lucide_icon(
                            if is_collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            },
                            13.0,
                            Palette::muted(),
                        ))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.0))
                        .text_color(if is_ok {
                            Palette::ok()
                        } else {
                            Palette::muted()
                        })
                        .child(summary),
                )
        };

        let presets_collapsed = collapsed_set.contains("presets");
        let format_collapsed = collapsed_set.contains("format");
        let processing_collapsed = collapsed_set.contains("processing");
        let advanced_collapsed = collapsed_set.contains("advanced");
        let dest_collapsed = collapsed_set.contains("destination");

        let (crf_min, crf_max) = r.codec.crf_range();
        let fg_val = r.film_grain.unwrap_or(0);
        let nr_val = r.hevc_denoise.unwrap_or(0);
        let max_h = r.max_height.unwrap_or(0);

        modal_backdrop(
            "job-edit-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.job_edit_id = None;
                cx.notify();
            }),
            div()
                .debug_selector(|| "recipe-panel".into())
                .w(relative(0.94))
                .max_w(px(680.0))
                .h(relative(0.94))
                .max_h(px(720.0))
                .min_h_0()
                .overflow_hidden()
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Header
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .child(if is_listed {
                                            "Enqueue with Recipe"
                                        } else if can_apply {
                                            "Edit Job Recipe & Destination"
                                        } else {
                                            "Job Recipe Details & Re-queue"
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(if preset_badge.1 {
                                            Palette::ok_soft()
                                        } else {
                                            Palette::surface_elevated()
                                        })
                                        .border_1()
                                        .border_color(if preset_badge.1 {
                                            Palette::ok()
                                        } else {
                                            Palette::border()
                                        })
                                        .text_size(px(10.5))
                                        .text_color(if preset_badge.1 {
                                            Palette::ok()
                                        } else {
                                            Palette::muted()
                                        })
                                        .when(preset_badge.1, |b| {
                                            b.child(lucide_icon(IconName::Check, 10.5, Palette::ok()))
                                        })
                                        .min_w_0()
                                        .child(div().min_w_0().truncate().child(preset_badge.0)),
                                ),
                        )
                )
                // Keep cards as direct, uncompressed scroll items for Jump to.
                .child(modal_scroll_region(
                    &self.transcode.job_edit_scroll_handle,
                    div()
                        .id("job-edit-scroll")
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        // The variable-height notices and jump strip are item 0.
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .when(!file_name.is_empty(), |hdr| {
                                    hdr.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .text_xs()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child(file_name),
                                            )
                                            .when(!status_label.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(7.0))
                                                        .py(px(1.5))
                                                        .rounded_full()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_size(px(10.5))
                                                        .text_color(Palette::muted())
                                                        .child(status_label),
                                                )
                                            }),
                                    )
                                })
                                .when(!can_apply && !is_listed && can_requeue, |hdr| {
                                    hdr.child(
                                        div()
                                            .px(px(9.0))
                                            .py(px(6.0))
                                            .rounded(px(7.0))
                                            .bg(Palette::accent_soft())
                                            .border_1()
                                            .border_color(Palette::accent_border())
                                            .text_xs()
                                            .text_color(Palette::accent_text())
                                            .child("Editing recipe settings here will not modify this job. Click \"Re-queue with Recipe\" to queue a new copy with your changes."),
                                    )
                                })
                                .when(confirm_dup_requeue, |hdr| {
                                    hdr.child(
                                        div()
                                            .px(px(9.0))
                                            .py(px(6.0))
                                            .rounded(px(7.0))
                                            .bg(Palette::warn_soft())
                                            .border_1()
                                            .border_color(Palette::warn())
                                            .text_xs()
                                            .text_color(Palette::warn())
                                            .child(if is_listed || can_apply {
                                                "This video is already queued with the same recipe. Click \"Confirm Enqueue\" below to queue another copy, or \"Cancel\"."
                                            } else {
                                                "This video is already queued with the same recipe. Click \"Confirm Re-queue\" below to queue another copy, or \"Cancel\"."
                                            }),
                                    )
                                })
                                .when_some(requeue_block_reason, |hdr, reason| {
                                    hdr.child(
                                        div()
                                            .px(px(9.0))
                                            .py(px(6.0))
                                            .rounded(px(7.0))
                                            .bg(Palette::warn_soft())
                                            .border_1()
                                            .border_color(Palette::warn())
                                            .text_xs()
                                            .text_color(Palette::warn())
                                            .child(reason),
                                    )
                                })
                                // Jump Helper strip
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(8.0))
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::muted())
                                                .child("Jump to"),
                                        )
                                        .children(jump_sections.into_iter().enumerate().map(
                                            |(idx, (key, label))| {
                                                let is_folded = collapsed_set.contains(key);
                                                div()
                                                    .id(SharedString::from(format!("je-jump-{key}")))
                                                    .px(px(8.0))
                                                    .py(px(2.5))
                                                    .rounded_full()
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .bg(Palette::surface())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_color(if is_folded {
                                                        Palette::muted()
                                                    } else {
                                                        Palette::text()
                                                    })
                                                    .hover(|s| {
                                                        s.bg(Palette::accent_soft())
                                                            .border_color(Palette::accent_border())
                                                            .text_color(Palette::accent_text())
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.transcode
                                                            .job_edit_collapsed_sections
                                                            .remove(key);
                                                        this.transcode
                                                            .job_edit_scroll_handle
                                                            .scroll_to_item(idx + 1);
                                                        cx.notify();
                                                    }))
                                                    .child(label)
                                            },
                                        )),
                                ),
                        )
                        // Card 1: Saved Presets (always visible so users can save/update/delete presets inline)
                        .when(has_presets, |body| {
                            let matched_name_for_update = matched_preset_name.clone();
                            let matched_id_for_update = matched_preset_id.clone();
                            let matched_id_for_delete = matched_preset_id.clone();
                            let confirm_del_name = confirm_delete_preset_id.as_deref().and_then(|cid| {
                                named_presets
                                    .iter()
                                    .find(|p| p.id == cid)
                                    .map(|p| p.name.clone())
                            });
                            let has_any_presets = !named_presets.is_empty();
                            body.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_shrink_0()
                                    .rounded(px(9.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .overflow_hidden()
                                    .child(card_header(
                                        "presets",
                                        "Saved Presets",
                                        presets_summary,
                                        has_matched_preset,
                                        presets_collapsed,
                                        cx,
                                    ))
                                    .when(!presets_collapsed, |card| {
                                        card.child(
                                            div()
                                                .px(px(12.0))
                                                .py(px(10.0))
                                                .border_t_1()
                                                .border_color(Palette::border())
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap(px(5.0))
                                                        .when(!has_any_presets, |row| {
                                                            row.child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(Palette::muted())
                                                                    .child("No saved presets yet."),
                                                            )
                                                        })
                                                        .children(named_presets.into_iter().map(|pr| {
                                                            let on = matched_preset_id.as_deref()
                                                                == Some(pr.id.as_str());
                                                            let pr_recipe = pr.recipe.clone();
                                                            let pr_name = pr.name.clone();
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "je-preset-{}",
                                                                    pr.id
                                                                )))
                                                                .debug_selector(|| format!("je-preset-{}", pr.id))
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(4.0))
                                                                .px(px(8.0))
                                                                .py(px(3.5))
                                                                .rounded(px(6.0))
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
                                                                    move |this, _, window, cx| {
                                                                        let mut next = pr_recipe.clone();
                                                                        next.preset_name =
                                                                            Some(pr_name.clone());
                                                                        let next_ov =
                                                                            next.compat_overrides.clone();
                                                                        let flags = next
                                                                            .custom_flags
                                                                            .clone()
                                                                            .unwrap_or_default();
                                                                        this.transcode.job_edit_recipe =
                                                                            next;
                                                                        this.transcode
                                                                            .job_edit_compat_overrides =
                                                                            next_ov;
                                                                        this.transcode
                                                                            .job_edit_confirm_delete_preset_id =
                                                                            None;
                                                                        this.transcode
                                                                            .job_edit_custom_flags_input
                                                                            .update(cx, |s, cx| {
                                                                                s.set_value(
                                                                                    flags, window, cx,
                                                                                );
                                                                            });
                                                                        this.sync_job_edit_sliders(cx);
                                                                        this.sync_job_edit_auto_dest(
                                                                            window, cx,
                                                                        );
                                                                        cx.notify();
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
                                                        }))
                                                        .child(
                                                            div()
                                                                .id("je-preset-save-new")
                                                                .px(px(8.0))
                                                                .py(px(3.5))
                                                                .rounded(px(6.0))
                                                                .text_xs()
                                                                .bg(Palette::surface())
                                                                .border_1()
                                                                .border_color(Palette::accent_border())
                                                                .text_color(Palette::accent_text())
                                                                .on_click(cx.listener(|this, _, window, cx| {
                                                                    this.transcode.job_edit_confirm_delete_preset_id = None;
                                                                    this.transcode.job_edit_preset_overwrite_id = None;
                                                                    this.transcode.job_edit_preset_editor_open = true;
                                                                    let default_name = this
                                                                        .transcode
                                                                        .job_edit_recipe
                                                                        .preset_name
                                                                        .clone()
                                                                        .unwrap_or_default();
                                                                    this.transcode.job_edit_preset_name_input.update(
                                                                        cx,
                                                                        |s, cx| s.set_value(default_name, window, cx),
                                                                    );
                                                                    cx.notify();
                                                                }))
                                                                .child("+ Save New"),
                                                        )
                                                        .when_some(matched_id_for_update, |row, pid| {
                                                            let pname = matched_name_for_update.unwrap_or_default();
                                                            row.child(
                                                                div()
                                                                    .id("je-preset-update")
                                                                    .px(px(8.0))
                                                                    .py(px(3.5))
                                                                    .rounded(px(6.0))
                                                                    .text_xs()
                                                                    .bg(Palette::surface())
                                                                    .border_1()
                                                                    .border_color(Palette::border())
                                                                    .text_color(Palette::text())
                                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                                        this.transcode.job_edit_confirm_delete_preset_id = None;
                                                                        this.transcode.job_edit_preset_overwrite_id = Some(pid.clone());
                                                                        this.transcode.job_edit_preset_editor_open = true;
                                                                        this.transcode.job_edit_preset_name_input.update(
                                                                            cx,
                                                                            |s, cx| s.set_value(pname.clone(), window, cx),
                                                                        );
                                                                        cx.notify();
                                                                    }))
                                                                    .child("Update"),
                                                            )
                                                        })
                                                        .when_some(matched_id_for_delete, |row, pid| {
                                                            row.child(
                                                                div()
                                                                    .id("je-preset-delete")
                                                                    .px(px(8.0))
                                                                    .py(px(3.5))
                                                                    .rounded(px(6.0))
                                                                    .text_xs()
                                                                    .bg(Palette::surface())
                                                                    .border_1()
                                                                    .border_color(Palette::border())
                                                                    .text_color(Palette::danger())
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.transcode.job_edit_preset_editor_open = false;
                                                                        this.transcode.job_edit_confirm_delete_preset_id = Some(pid.clone());
                                                                        cx.notify();
                                                                    }))
                                                                    .child("Delete"),
                                                            )
                                                        }),
                                                )
                                                .when(preset_editor_open, |box_el| {
                                                    let is_updating = self
                                                        .transcode
                                                        .job_edit_preset_overwrite_id
                                                        .is_some();
                                                    box_el.child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .p(px(7.0))
                                                            .rounded(px(7.0))
                                                            .bg(Palette::surface())
                                                            .border_1()
                                                            .border_color(Palette::accent_border())
                                                            .child(
                                                                div().flex_1().min_w_0().child(
                                                                    Input::new(&self.transcode.job_edit_preset_name_input)
                                                                        .with_size(ComponentSize::Small),
                                                                ),
                                                            )
                                                            .child(modal_btn(
                                                                "je-preset-save-confirm",
                                                                if is_updating { "Update" } else { "Save" },
                                                                true,
                                                                cx.listener(|this, _, _, cx| {
                                                                    let name = this
                                                                        .transcode
                                                                        .job_edit_preset_name_input
                                                                        .read(cx)
                                                                        .value()
                                                                        .trim()
                                                                        .to_string();
                                                                    if name.is_empty() {
                                                                        this.set_error("Enter a preset name.");
                                                                        cx.notify();
                                                                        return;
                                                                    }
                                                                    let flags_txt = this
                                                                        .transcode
                                                                        .job_edit_custom_flags_input
                                                                        .read(cx)
                                                                        .value()
                                                                        .trim()
                                                                        .to_string();
                                                                    let mut recipe = this.transcode.job_edit_recipe.clone();
                                                                    recipe.custom_flags = if flags_txt.is_empty() {
                                                                        None
                                                                    } else {
                                                                        Some(flags_txt)
                                                                    };
                                                                    recipe.compat_overrides =
                                                                        this.transcode.job_edit_compat_overrides.clone();
                                                                    let overwrite_id =
                                                                        this.transcode.job_edit_preset_overwrite_id.clone();
                                                                    match this.backend.save_named_preset_with_options(
                                                                        overwrite_id.as_deref(),
                                                                        &name,
                                                                        &recipe,
                                                                        false,
                                                                    ) {
                                                                        Ok(saved) => {
                                                                            this.transcode.job_edit_recipe.preset_name =
                                                                                Some(saved.name.clone());
                                                                            this.transcode.job_edit_preset_editor_open = false;
                                                                            this.transcode.job_edit_preset_overwrite_id = None;
                                                                            this.set_status(format!(
                                                                                "Saved preset \"{}\".",
                                                                                saved.name
                                                                            ));
                                                                            this.reload_meta_only(cx);
                                                                        }
                                                                        Err(err) => this.set_error(err),
                                                                    }
                                                                    cx.notify();
                                                                }),
                                                            ))
                                                            .child(modal_btn(
                                                                "je-preset-save-cancel",
                                                                "Cancel",
                                                                false,
                                                                cx.listener(|this, _, _, cx| {
                                                                    this.transcode.job_edit_preset_editor_open = false;
                                                                    this.transcode.job_edit_preset_overwrite_id = None;
                                                                    cx.notify();
                                                                }),
                                                            )),
                                                    )
                                                })
                                                .when_some(confirm_delete_preset_id.clone(), |box_el, pid| {
                                                    let label = confirm_del_name
                                                        .map(|n| format!("Delete preset \"{n}\"?"))
                                                        .unwrap_or_else(|| "Delete this preset?".to_string());
                                                    box_el.child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(8.0))
                                                            .px(px(8.0))
                                                            .py(px(6.0))
                                                            .rounded(px(7.0))
                                                            .bg(Palette::warn_soft())
                                                            .border_1()
                                                            .border_color(Palette::warn())
                                                            .text_xs()
                                                            .child(
                                                                div()
                                                                    .text_color(Palette::warn())
                                                                    .child(label),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(6.0))
                                                                    .child(modal_btn(
                                                                        "je-preset-del-confirm",
                                                                        "Confirm Delete",
                                                                        true,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            match this.backend.delete_named_preset(&pid) {
                                                                                Ok(()) => {
                                                                                    this.transcode.job_edit_confirm_delete_preset_id = None;
                                                                                    this.set_status("Deleted saved preset.");
                                                                                    this.reload_meta_only(cx);
                                                                                }
                                                                                Err(err) => this.set_error(err),
                                                                            }
                                                                            cx.notify();
                                                                        }),
                                                                    ))
                                                                    .child(modal_btn(
                                                                        "je-preset-del-cancel",
                                                                        "Cancel",
                                                                        false,
                                                                        cx.listener(|this, _, _, cx| {
                                                                            this.transcode.job_edit_confirm_delete_preset_id = None;
                                                                            cx.notify();
                                                                        }),
                                                                    )),
                                                            ),
                                                    )
                                                }),
                                        )
                                    }),
                            )
                        })
                        // Card 2: Format & Quality
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_shrink_0()
                                .rounded(px(9.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .overflow_hidden()
                                .child(card_header(
                                    "format",
                                    "Format & Quality",
                                    format_summary,
                                    false,
                                    format_collapsed,
                                    cx,
                                ))
                                .when(!format_collapsed, |card| {
                                    card.child(
                                        div()
                                            .px(px(12.0))
                                            .py(px(2.0))
                                            .border_t_1()
                                            .border_color(Palette::border())
                                            .flex()
                                            .flex_col()
                                            .child(setting_row(
                                                "Mode".to_string(),
                                                "Re-encode for smaller archive size or stream-copy into a new container",
                                                true,
                                                div()
                                                    .w(px(200.0))
                                                    .flex_shrink_0()
                                                    .child(
                                                        seg_bar()
                                                            .child(
                                                                seg_btn(
                                                                    SharedString::from("je-mode-archive"),
                                                                    "Archive",
                                                                    r.family == PresetFamily::Archive,
                                                                )
                                                                .on_click(cx.listener(|this, _, window, cx| {
                                                                    this.transcode.job_edit_recipe.family =
                                                                        PresetFamily::Archive;
                                                                    apply_recipe_codec_or_variant_defaults(
                                                                        &mut this.transcode.job_edit_recipe,
                                                                    );
                                                                    this.sync_job_edit_sliders(cx);
                                                                    this.sync_job_edit_auto_dest(window, cx);
                                                                    cx.notify();
                                                                })),
                                                            )
                                                            .child(
                                                                seg_btn(
                                                                    SharedString::from("je-mode-remux"),
                                                                    "Remux",
                                                                    r.family == PresetFamily::Remux,
                                                                )
                                                                .on_click(cx.listener(|this, _, window, cx| {
                                                                    this.transcode.job_edit_recipe.family =
                                                                        PresetFamily::Remux;
                                                                    this.sync_job_edit_auto_dest(window, cx);
                                                                    cx.notify();
                                                                })),
                                                            ),
                                                    )
                                                    .into_any_element(),
                                            ))
                                            .when(show_encode, |rows| {
                                                rows.child(setting_row(
                                                    "Codec".to_string(),
                                                    "HEVC for broad hardware playback; AV1 for highest compression",
                                                    false,
                                                    div()
                                                        .w(px(200.0))
                                                        .flex_shrink_0()
                                                        .child(
                                                            seg_bar()
                                                                .child(
                                                                    seg_btn(
                                                                        SharedString::from("je-codec-HEVC"),
                                                                        "HEVC",
                                                                        r.codec == VideoCodec::Hevc,
                                                                    )
                                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                                        this.transcode.job_edit_recipe.codec =
                                                                            VideoCodec::Hevc;
                                                                        apply_recipe_codec_or_variant_defaults(
                                                                            &mut this.transcode.job_edit_recipe,
                                                                        );
                                                                        this.sync_job_edit_sliders(cx);
                                                                        this.sync_job_edit_auto_dest(window, cx);
                                                                        cx.notify();
                                                                    })),
                                                                )
                                                                .child(
                                                                    seg_btn(
                                                                        SharedString::from("je-codec-AV1"),
                                                                        "AV1",
                                                                        r.codec == VideoCodec::Av1,
                                                                    )
                                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                                        this.transcode.job_edit_recipe.codec =
                                                                            VideoCodec::Av1;
                                                                        apply_recipe_codec_or_variant_defaults(
                                                                            &mut this.transcode.job_edit_recipe,
                                                                        );
                                                                        this.sync_job_edit_sliders(cx);
                                                                        this.sync_job_edit_auto_dest(window, cx);
                                                                        cx.notify();
                                                                    })),
                                                                ),
                                                        )
                                                        .into_any_element(),
                                                ))
                                            })
                                            .child(setting_row(
                                                "Container".to_string(),
                                                "MKV preserves all tracks & subtitles; MP4 maximizes player compatibility",
                                                false,
                                                div()
                                                    .w(px(200.0))
                                                    .flex_shrink_0()
                                                    .child(
                                                        seg_bar()
                                                            .child(
                                                                seg_btn(
                                                                    SharedString::from("je-cont-MKV"),
                                                                    "MKV",
                                                                    r.container == ContainerFormat::Mkv,
                                                                )
                                                                .on_click(cx.listener(|this, _, window, cx| {
                                                                    this.transcode.job_edit_recipe.container =
                                                                        ContainerFormat::Mkv;
                                                                    this.sync_job_edit_auto_dest(window, cx);
                                                                    cx.notify();
                                                                })),
                                                            )
                                                            .child(
                                                                seg_btn(
                                                                    SharedString::from("je-cont-MP4"),
                                                                    "MP4",
                                                                    r.container == ContainerFormat::Mp4,
                                                                )
                                                                .on_click(cx.listener(|this, _, window, cx| {
                                                                    this.transcode.job_edit_recipe.container =
                                                                        ContainerFormat::Mp4;
                                                                    this.sync_job_edit_auto_dest(window, cx);
                                                                    cx.notify();
                                                                })),
                                                            ),
                                                    )
                                                    .into_any_element(),
                                            ))
                                            .when(show_encode, |rows| {
                                                rows.child(setting_row(
                                                    "Preset Tier".to_string(),
                                                    "Quick default pair for CRF and encoding effort",
                                                    false,
                                                    div()
                                                        .w(px(200.0))
                                                        .flex_shrink_0()
                                                        .child(
                                                            seg_bar()
                                                                .child(
                                                                    seg_btn(
                                                                        SharedString::from("je-var-bal"),
                                                                        "Balanced",
                                                                        r.variant == PresetVariant::Balanced,
                                                                    )
                                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                                        this.transcode.job_edit_recipe.variant =
                                                                            PresetVariant::Balanced;
                                                                        apply_recipe_codec_or_variant_defaults(
                                                                            &mut this.transcode.job_edit_recipe,
                                                                        );
                                                                        this.sync_job_edit_sliders(cx);
                                                                        this.sync_job_edit_auto_dest(window, cx);
                                                                        cx.notify();
                                                                    })),
                                                                )
                                                                .child(
                                                                    seg_btn(
                                                                        SharedString::from("je-var-best"),
                                                                        "Best",
                                                                        r.variant == PresetVariant::Best,
                                                                    )
                                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                                        this.transcode.job_edit_recipe.variant =
                                                                            PresetVariant::Best;
                                                                        apply_recipe_codec_or_variant_defaults(
                                                                            &mut this.transcode.job_edit_recipe,
                                                                        );
                                                                        this.sync_job_edit_sliders(cx);
                                                                        this.sync_job_edit_auto_dest(window, cx);
                                                                        cx.notify();
                                                                    })),
                                                                ),
                                                        )
                                                        .into_any_element(),
                                                ))
                                                .child(setting_row(
                                                    format!("Constant Quality (CRF {crf_min}–{crf_max})"),
                                                    if is_av1 {
                                                        "Lower = higher quality & larger file · Start at 27"
                                                    } else {
                                                        "Lower = higher quality & larger file · Start at 20"
                                                    },
                                                    false,
                                                    {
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
                                                        div()
                                                            .w(px(330.0))
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(5.0))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_end()
                                                                    .gap(px(5.0))
                                                                    .child(
                                                                        div()
                                                                            .mr(px(2.0))
                                                                            .text_size(px(11.0))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(Palette::muted())
                                                                            .child(je_crf_tier(r.crf, is_av1)),
                                                                    )
                                                                    .child(modal_btn(
                                                                        "je-crf-dec",
                                                                        "−",
                                                                        false,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            this.transcode.job_edit_confirm_dup_requeue = false;
                                                                            let next_crf = this
                                                                                .transcode
                                                                                .job_edit_recipe
                                                                                .crf
                                                                                .saturating_sub(1)
                                                                                .max(crf_min);
                                                                            this.transcode.job_edit_recipe.crf = next_crf;
                                                                            this.transcode.job_edit_recipe.preset_name = None;
                                                                            this.sync_job_edit_sliders(cx);
                                                                            cx.notify();
                                                                        }),
                                                                    ))
                                                                    .child(slider_value_pill(
                                                                        None::<&str>,
                                                                        r.crf.to_string(),
                                                                    ))
                                                                    .child(modal_btn(
                                                                        "je-crf-inc",
                                                                        "+",
                                                                        false,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            this.transcode.job_edit_confirm_dup_requeue = false;
                                                                            let next_crf = (this.transcode.job_edit_recipe.crf + 1)
                                                                                .min(crf_max);
                                                                            this.transcode.job_edit_recipe.crf = next_crf;
                                                                            this.transcode.job_edit_recipe.preset_name = None;
                                                                            this.sync_job_edit_sliders(cx);
                                                                            cx.notify();
                                                                        }),
                                                                    )),
                                                            )
                                                            .child(self.transcode.job_edit_crf_slider.clone())
                                                            .child(slider_marker_row(
                                                                "je-crf",
                                                                SliderScale::Piecewise,
                                                                0.0,
                                                                crf_max as f32,
                                                                r.crf as f32,
                                                                crf_presets,
                                                                Some(if is_av1 { "63" } else { "51" }),
                                                                move |val, _, cx| {
                                                                    let _ = app_weak.update(cx, |this, cx| {
                                                                        this.transcode.job_edit_confirm_dup_requeue = false;
                                                                        this.transcode.job_edit_recipe.crf =
                                                                            (val.round() as u32).clamp(crf_min, crf_max);
                                                                        this.transcode.job_edit_recipe.preset_name = None;
                                                                        this.sync_job_edit_sliders(cx);
                                                                        cx.notify();
                                                                    });
                                                                },
                                                            ))
                                                            .into_any_element()
                                                    },
                                                ))
                                                .child(setting_row(
                                                    "Encoding Effort".to_string(),
                                                    "Higher effort spends more CPU time for smaller files",
                                                    false,
                                                    div()
                                                        .w(px(290.0))
                                                        .flex_shrink_0()
                                                        .child(seg_bar().children(
                                                            effort_opts.iter().map(|&(key, lbl)| {
                                                                let on = r.effort == key;
                                                                seg_btn(
                                                                    SharedString::from(format!("je-eff-{key}")),
                                                                    lbl,
                                                                    on,
                                                                )
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.transcode.job_edit_confirm_dup_requeue = false;
                                                                    this.transcode.job_edit_recipe.effort =
                                                                        key.to_string();
                                                                    cx.notify();
                                                                }))
                                                            }),
                                                        ))
                                                        .into_any_element(),
                                                ))
                                            }),
                                    )
                                }),
                        )
                        // Card 3: Video Processing (Encode only)
                        .when(show_encode, |body| {
                            body.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_shrink_0()
                                    .rounded(px(9.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .overflow_hidden()
                                    .child(card_header(
                                        "processing",
                                        "Video Processing",
                                        processing_summary,
                                        false,
                                        processing_collapsed,
                                        cx,
                                    ))
                                    .when(!processing_collapsed, |card| {
                                        card.child(
                                            div()
                                                .px(px(12.0))
                                                .py(px(2.0))
                                                .border_t_1()
                                                .border_color(Palette::border())
                                                .flex()
                                                .flex_col()
                                                .child(setting_row(
                                                    "Max Resolution".to_string(),
                                                    "Downsamples short edge via Lanczos; never upscales",
                                                    true,
                                                    div()
                                                        .w(px(330.0))
                                                        .flex_shrink_0()
                                                        .child(seg_bar().children(
                                                            [
                                                                (0u32, "Original"),
                                                                (2160, "2160p"),
                                                                (1440, "1440p"),
                                                                (1080, "1080p"),
                                                                (720, "720p"),
                                                                (480, "480p"),
                                                            ]
                                                            .into_iter()
                                                            .map(|(h, lbl)| {
                                                                seg_btn(
                                                                    SharedString::from(format!("je-res-{h}")),
                                                                    lbl,
                                                                    max_h == h,
                                                                )
                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                    this.transcode.job_edit_recipe.max_height =
                                                                        if h == 0 { None } else { Some(h) };
                                                                    this.sync_job_edit_auto_dest(window, cx);
                                                                    cx.notify();
                                                                }))
                                                            }),
                                                        ))
                                                        .into_any_element(),
                                                ))
                                                .child(setting_row(
                                                    "Rotate / Flip".to_string(),
                                                    "Bakes orientation into pixels and clears rotation tags",
                                                    false,
                                                    div()
                                                        .w(px(330.0))
                                                        .flex_shrink_0()
                                                        .child(seg_bar().children(
                                                            [
                                                                (VideoTransform::None, "none", "Off"),
                                                                (VideoTransform::Rotate90Cw, "cw90", "90° CW"),
                                                                (VideoTransform::Rotate180, "r180", "180°"),
                                                                (VideoTransform::Rotate90Ccw, "ccw90", "90° CCW"),
                                                                (VideoTransform::FlipHorizontal, "fh", "Flip H"),
                                                                (VideoTransform::FlipVertical, "fv", "Flip V"),
                                                            ]
                                                            .into_iter()
                                                            .map(|(tr, key, lbl)| {
                                                                seg_btn(
                                                                    SharedString::from(format!("je-tr-{key}")),
                                                                    lbl,
                                                                    r.video_transform == tr,
                                                                )
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.transcode.job_edit_confirm_dup_requeue = false;
                                                                    this.transcode.job_edit_recipe.video_transform = tr;
                                                                    cx.notify();
                                                                }))
                                                            }),
                                                        ))
                                                        .into_any_element(),
                                                ))
                                                .when(!is_av1, |rows| {
                                                    rows.child(setting_row(
                                                        "HEVC Fine-Tuning".to_string(),
                                                        "Content tune and adaptive quantization for libx265",
                                                        false,
                                                        div()
                                                            .w(px(330.0))
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(4.0))
                                                            .child(seg_bar().children(
                                                                [
                                                                    (None, "def", "Default"),
                                                                    (Some("animation"), "ani", "Anime"),
                                                                    (Some("grain"), "grn", "Grain"),
                                                                    (Some("fastdecode"), "fast", "Fast Decode"),
                                                                ]
                                                                .into_iter()
                                                                .map(|(val, key, lbl)| {
                                                                    seg_btn(
                                                                        SharedString::from(format!("je-tune-{key}")),
                                                                        lbl,
                                                                        r.tune.as_deref() == val,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.transcode.job_edit_confirm_dup_requeue = false;
                                                                        this.transcode.job_edit_recipe.tune =
                                                                            val.map(str::to_string);
                                                                        cx.notify();
                                                                    }))
                                                                }),
                                                            ))
                                                            .child(seg_bar().children(
                                                                [
                                                                    (None, "def", "AQ: Default"),
                                                                    (Some(3u8), "3", "AQ 3: Dark"),
                                                                    (Some(1u8), "1", "AQ 1: Uniform"),
                                                                ]
                                                                .into_iter()
                                                                .map(|(val, key, lbl)| {
                                                                    seg_btn(
                                                                        SharedString::from(format!("je-aq-{key}")),
                                                                        lbl,
                                                                        r.aq_mode == val,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.transcode.job_edit_confirm_dup_requeue = false;
                                                                        this.transcode.job_edit_recipe.aq_mode = val;
                                                                        cx.notify();
                                                                    }))
                                                                }),
                                                            ))
                                                            .into_any_element(),
                                                    ))
                                                    .child(setting_row(
                                                        "Noise Reduction".to_string(),
                                                        "Fast built-in libx265 DCT denoiser",
                                                        false,
                                                        div()
                                                            .w(px(290.0))
                                                            .flex_shrink_0()
                                                            .child(seg_bar().children(
                                                                [
                                                                    (0u16, "Off"),
                                                                    (150, "Light"),
                                                                    (300, "Medium"),
                                                                    (600, "Strong"),
                                                                ]
                                                                .into_iter()
                                                                .map(|(val, lbl)| {
                                                                    seg_btn(
                                                                        SharedString::from(format!("je-nr-{val}")),
                                                                        lbl,
                                                                        nr_val == val,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.transcode.job_edit_confirm_dup_requeue = false;
                                                                        this.transcode.job_edit_recipe.hevc_denoise =
                                                                            if val > 0 { Some(val) } else { None };
                                                                        cx.notify();
                                                                    }))
                                                                }),
                                                            ))
                                                            .into_any_element(),
                                                    ))
                                                })
                                                .when(is_av1, |rows| {
                                                    let pre_on = r.denoise_filter.is_active();
                                                    rows.child(setting_row(
                                                        if fg_val > 0 {
                                                            format!("Film Grain Synthesis (Lv {fg_val})")
                                                        } else {
                                                            "Film Grain Synthesis (FGS)".to_string()
                                                        },
                                                        "Models film grain separately to save bitrate on grainy footage",
                                                        false,
                                                        {
                                                            const FGS_PRESETS: &[SliderPreset] = &[
                                                                SliderPreset { label: "Off", value: 0.0 },
                                                                SliderPreset { label: "4", value: 4.0 },
                                                                SliderPreset { label: "8", value: 8.0 },
                                                                SliderPreset { label: "15", value: 15.0 },
                                                                SliderPreset { label: "25", value: 25.0 },
                                                                SliderPreset { label: "40", value: 40.0 },
                                                            ];
                                                            let app_weak = cx.entity().downgrade();
                                                            div()
                                                                .w(px(330.0))
                                                                .flex_shrink_0()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(5.0))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_end()
                                                                        .child(slider_value_pill(
                                                                            Some(je_fgs_tier(fg_val)),
                                                                            fg_val.to_string(),
                                                                        )),
                                                                )
                                                                .child(self.transcode.job_edit_fgs_slider.clone())
                                                                .child(slider_marker_row(
                                                                    "je-fgs",
                                                                    SliderScale::Piecewise,
                                                                    0.0,
                                                                    50.0,
                                                                    fg_val as f32,
                                                                    FGS_PRESETS,
                                                                    Some("50"),
                                                                    move |val, _, cx| {
                                                                        let _ = app_weak.update(cx, |this, cx| {
                                                                            let v = (val.round() as u8).clamp(0, 50);
                                                                            this.transcode.job_edit_confirm_dup_requeue = false;
                                                                            this.transcode.job_edit_recipe.film_grain =
                                                                                if v > 0 { Some(v) } else { None };
                                                                            this.transcode.job_edit_recipe.preset_name = None;
                                                                            this.sync_job_edit_sliders(cx);
                                                                            cx.notify();
                                                                        });
                                                                    },
                                                                ))
                                                            .when(fg_val > 0, |fg_box| {
                                                                fg_box.child(
                                                                    div()
                                                                        .id("je-fgs-denoise")
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap(px(8.0))
                                                                        .px(px(6.0))
                                                                        .py(px(4.0))
                                                                        .rounded(px(6.0))
                                                                        .bg(Palette::canvas())
                                                                        .border_1()
                                                                        .border_color(Palette::border())
                                                                        .when(pre_on, |el| el.opacity(0.65))
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            if !pre_on {
                                                                                this.transcode.job_edit_confirm_dup_requeue = false;
                                                                                this.transcode.job_edit_recipe.film_grain_denoise =
                                                                                    !this.transcode.job_edit_recipe.film_grain_denoise;
                                                                                cx.notify();
                                                                            }
                                                                        }))
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(11.0))
                                                                                .text_color(Palette::text())
                                                                                .child(if pre_on {
                                                                                    "FGS Denoise (auto-off with Pre-Encode)"
                                                                                } else {
                                                                                    "FGS Denoise before encoding"
                                                                                }),
                                                                        )
                                                                        .child(render_toggle_pill(!pre_on && r.film_grain_denoise)),
                                                                )
                                                            })
                                                                .into_any_element()
                                                        },
                                                    ))
                                                })
                                                .child(setting_row(
                                                    "Pre-Encode Video Denoise".to_string(),
                                                    "Cleans shimmer, chroma speckles, or snow before encoding",
                                                    false,
                                                    div()
                                                        .w(px(330.0))
                                                        .flex_shrink_0()
                                                        .child(seg_bar().children(
                                                            [
                                                                (DenoiseFilter::Off, "off", "Off"),
                                                                (DenoiseFilter::Temporal, "temp", "Temporal"),
                                                                (DenoiseFilter::ChromaSpeckles, "chroma", "Chroma"),
                                                                (DenoiseFilter::General, "gen", "General"),
                                                            ]
                                                            .into_iter()
                                                            .map(|(val, key, lbl)| {
                                                                seg_btn(
                                                                    SharedString::from(format!("je-den-{key}")),
                                                                    lbl,
                                                                    r.denoise_filter == val,
                                                                )
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.transcode.job_edit_confirm_dup_requeue = false;
                                                                    this.transcode.job_edit_recipe.denoise_filter = val;
                                                                    cx.notify();
                                                                }))
                                                            }),
                                                        ))
                                                        .into_any_element(),
                                                )),
                                        )
                                    }),
                            )
                        })
                        // Card 4: Advanced & Compatibility
                        .when(show_advanced, |body| {
                            body.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_shrink_0()
                                    .rounded(px(9.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .overflow_hidden()
                                    .child(card_header(
                                        "advanced",
                                        "Advanced & Compatibility",
                                        advanced_summary,
                                        false,
                                        advanced_collapsed,
                                        cx,
                                    ))
                                    .when(!advanced_collapsed, |card| {
                                        let hdr_mode = if ov.tonemap_hdr_to_sdr {
                                            "sdr"
                                        } else if ov.allow_hdr_encode {
                                            "hdr"
                                        } else {
                                            "gate"
                                        };
                                        let cur_flags = self
                                            .transcode
                                            .job_edit_custom_flags_input
                                            .read(cx)
                                            .value()
                                            .to_string();
                                        let has_custom_flags = !cur_flags.trim().is_empty();
                                        card.child(
                                            div()
                                                .px(px(12.0))
                                                .py(px(2.0))
                                                .border_t_1()
                                                .border_color(Palette::border())
                                                .flex()
                                                .flex_col()
                                                .when(show_encode, |rows| {
                                                    rows.child(setting_row(
                                                        "10-bit Color Depth".to_string(),
                                                        "Smoother gradients and less banding (HEVC Main 10 & AV1)",
                                                        true,
                                                        div()
                                                            .id("je-tenbit")
                                                            .flex()
                                                            .items_center()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.transcode.job_edit_confirm_dup_requeue = false;
                                                                this.transcode.job_edit_recipe.ten_bit =
                                                                    !this.transcode.job_edit_recipe.ten_bit;
                                                                cx.notify();
                                                            }))
                                                            .child(render_toggle_pill(r.ten_bit))
                                                            .into_any_element(),
                                                    ))
                                                    .child(setting_row(
                                                        "Tolerant Decode".to_string(),
                                                        "Skip corrupt input frames instead of aborting on damaged files",
                                                        false,
                                                        div()
                                                            .id("je-tolerant")
                                                            .flex()
                                                            .items_center()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.transcode.job_edit_confirm_dup_requeue = false;
                                                                this.transcode.job_edit_recipe.tolerant_decode =
                                                                    !this.transcode.job_edit_recipe.tolerant_decode;
                                                                cx.notify();
                                                            }))
                                                            .child(render_toggle_pill(r.tolerant_decode))
                                                            .into_any_element(),
                                                    ))
                                                })
                                                .child(setting_row(
                                                    "Allow compatibility fallbacks".to_string(),
                                                    "May use the first angle, convert or omit tracks. Safety checks still apply.",
                                                    !show_encode,
                                                    div()
                                                        .id("je-ov-force-override")
                                                        .flex()
                                                        .items_center()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.transcode.job_edit_confirm_dup_requeue = false;
                                                            this.transcode
                                                                .job_edit_compat_overrides
                                                                .force_override_gates = !this
                                                                .transcode
                                                                .job_edit_compat_overrides
                                                                .force_override_gates;
                                                            cx.notify();
                                                        }))
                                                        .child(render_toggle_pill(ov.force_override_gates))
                                                        .into_any_element(),
                                                ))
                                                .when(show_encode, |rows| {
                                                    rows.child(setting_row(
                                                        "Allow Deinterlace (bwdif)".to_string(),
                                                        "Deinterlace interlaced sources first before scaling & denoise",
                                                        false,
                                                        div()
                                                            .id("je-ov-deint")
                                                            .flex()
                                                            .items_center()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.transcode.job_edit_confirm_dup_requeue = false;
                                                                this.transcode
                                                                    .job_edit_compat_overrides
                                                                    .allow_deinterlace = !this
                                                                    .transcode
                                                                    .job_edit_compat_overrides
                                                                    .allow_deinterlace;
                                                                cx.notify();
                                                            }))
                                                            .child(render_toggle_pill(ov.allow_deinterlace))
                                                            .into_any_element(),
                                                    ))
                                                    .child(setting_row(
                                                        "Convert Pixel Format → 4:2:0".to_string(),
                                                        "Allow 4:2:2 / 4:4:4 / legacy pixel formats",
                                                        false,
                                                        div()
                                                            .id("je-ov-pixfmt")
                                                            .flex()
                                                            .items_center()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.transcode.job_edit_confirm_dup_requeue = false;
                                                                this.transcode
                                                                    .job_edit_compat_overrides
                                                                    .allow_pix_fmt_convert = !this
                                                                    .transcode
                                                                    .job_edit_compat_overrides
                                                                    .allow_pix_fmt_convert;
                                                                cx.notify();
                                                            }))
                                                            .child(render_toggle_pill(ov.allow_pix_fmt_convert))
                                                            .into_any_element(),
                                                    ))
                                                    .child(setting_row(
                                                        "HDR Handling".to_string(),
                                                        "Pause for review, tonemap to Rec.709 SDR, or encode 10-bit HDR",
                                                        false,
                                                        div()
                                                            .w(px(290.0))
                                                            .flex_shrink_0()
                                                            .child(seg_bar().children(
                                                                [
                                                                    ("gate", "Gate (Ask)"),
                                                                    ("sdr", "HDR → SDR"),
                                                                    ("hdr", "Allow HDR"),
                                                                ]
                                                                .into_iter()
                                                                .map(|(val, lbl)| {
                                                                    seg_btn(
                                                                        SharedString::from(format!("je-ov-hdr-{val}")),
                                                                        lbl,
                                                                        hdr_mode == val,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.transcode.job_edit_confirm_dup_requeue = false;
                                                                        this.transcode
                                                                            .job_edit_compat_overrides
                                                                            .tonemap_hdr_to_sdr = val == "sdr";
                                                                        this.transcode
                                                                            .job_edit_compat_overrides
                                                                            .allow_hdr_encode = val == "hdr";
                                                                        cx.notify();
                                                                    }))
                                                                }),
                                                            ))
                                                            .into_any_element(),
                                                    ))
                                                })
                                                .when(show_mp4_compat, |rows| {
                                                    rows.child(setting_row(
                                                        "MP4 Audio → AAC".to_string(),
                                                        "Transcode MP4-incompatible audio tracks to AAC",
                                                        false,
                                                        div()
                                                            .id("je-ov-aac")
                                                            .flex()
                                                            .items_center()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.transcode.job_edit_confirm_dup_requeue = false;
                                                                this.transcode
                                                                    .job_edit_compat_overrides
                                                                    .allow_mp4_audio_aac_fallback = !this
                                                                    .transcode
                                                                    .job_edit_compat_overrides
                                                                    .allow_mp4_audio_aac_fallback;
                                                                cx.notify();
                                                            }))
                                                            .child(render_toggle_pill(ov.allow_mp4_audio_aac_fallback))
                                                            .into_any_element(),
                                                    ))
                                                    .child(setting_row(
                                                        "MP4 Subs → mov_text".to_string(),
                                                        "Convert text subtitles to MP4 mov_text",
                                                        false,
                                                        div()
                                                            .id("je-ov-sub")
                                                            .flex()
                                                            .items_center()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.transcode.job_edit_confirm_dup_requeue = false;
                                                                this.transcode
                                                                    .job_edit_compat_overrides
                                                                    .allow_mp4_sub_mov_text_fallback = !this
                                                                    .transcode
                                                                    .job_edit_compat_overrides
                                                                    .allow_mp4_sub_mov_text_fallback;
                                                                cx.notify();
                                                            }))
                                                            .child(render_toggle_pill(ov.allow_mp4_sub_mov_text_fallback))
                                                            .into_any_element(),
                                                    ))
                                                    .child(setting_row(
                                                        "Omit Incompatible MP4 Tracks".to_string(),
                                                        "Drop tracks that cannot be muxed into MP4",
                                                        false,
                                                        div()
                                                            .id("je-ov-omit")
                                                            .flex()
                                                            .items_center()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.transcode.job_edit_confirm_dup_requeue = false;
                                                                this.transcode
                                                                    .job_edit_compat_overrides
                                                                    .omit_incompatible_tracks = !this
                                                                    .transcode
                                                                    .job_edit_compat_overrides
                                                                    .omit_incompatible_tracks;
                                                                cx.notify();
                                                            }))
                                                            .child(render_toggle_pill(ov.omit_incompatible_tracks))
                                                            .into_any_element(),
                                                    ))
                                                })
                                                .when(show_encode, |rows| {
                                                    let flags_for_quick = cur_flags.clone();
                                                    let flags_for_menu = cur_flags.clone();
                                                    rows.child(setting_row(
                                                        "Custom FFmpeg Flags".to_string(),
                                                        "Extra output arguments appended to FFmpeg",
                                                        false,
                                                        div()
                                                            .w(px(330.0))
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(5.0))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.0))
                                                                    .child(
                                                                        div().flex_1().min_w_0().child(
                                                                            Input::new(&self.transcode.job_edit_custom_flags_input)
                                                                                .with_size(ComponentSize::Small),
                                                                        ),
                                                                    )
                                                                    .when(has_custom_flags, |row| {
                                                                        row.child(
                                                                            div()
                                                                                .id("je-flags-clear")
                                                                                .px(px(6.0))
                                                                                .py(px(3.0))
                                                                                .rounded(px(5.0))
                                                                                .text_size(px(10.5))
                                                                                .text_color(Palette::muted())
                                                                                .hover(|s| s.text_color(Palette::text()))
                                                                                .on_click(cx.listener(|this, _, window, cx| {
                                                                                    this.transcode.job_edit_confirm_dup_requeue = false;
                                                                                    this.transcode.job_edit_custom_flags_input.update(
                                                                                        cx,
                                                                                        |s, cx| s.set_value(String::new(), window, cx),
                                                                                    );
                                                                                    cx.notify();
                                                                                }))
                                                                                .child("Clear"),
                                                                        )
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .flex_wrap()
                                                                    .items_center()
                                                                    .gap(px(4.0))
                                                                    .children(QUICK_CUSTOM_FLAGS.iter().enumerate().map(|(idx, &(lbl, flg))| {
                                                                        let active = flags_for_quick.contains(flg);
                                                                        div()
                                                                            .id(SharedString::from(format!("je-qflag-{idx}")))
                                                                            .px(px(6.0))
                                                                            .py(px(2.0))
                                                                            .rounded(px(5.0))
                                                                            .text_size(px(10.5))
                                                                            .bg(if active {
                                                                                Palette::accent_soft()
                                                                            } else {
                                                                                Palette::surface()
                                                                            })
                                                                            .border_1()
                                                                            .border_color(if active {
                                                                                Palette::accent_border()
                                                                            } else {
                                                                                Palette::border()
                                                                            })
                                                                            .text_color(if active {
                                                                                Palette::accent_text()
                                                                            } else {
                                                                                Palette::muted()
                                                                            })
                                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                                this.toggle_job_edit_custom_flag(flg, window, cx);
                                                                            }))
                                                                            .child(format!("{} {lbl}", if active { "✓" } else { "+" }))
                                                                    }))
                                                                    .child(
                                                                        div()
                                                                            .id("je-common-flags-toggle")
                                                                            .px(px(7.0))
                                                                            .py(px(2.0))
                                                                            .rounded(px(5.0))
                                                                            .text_size(px(10.5))
                                                                            .bg(Palette::surface())
                                                                            .border_1()
                                                                            .border_color(Palette::border())
                                                                            .text_color(Palette::text())
                                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                                this.transcode.job_edit_custom_flags_menu_open =
                                                                                    !this.transcode.job_edit_custom_flags_menu_open;
                                                                                cx.notify();
                                                                            }))
                                                                            .child(if custom_flags_menu_open {
                                                                                "Hide common flags ▴"
                                                                            } else {
                                                                                "Add common flag… ▾"
                                                                            }),
                                                                    ),
                                                            )
                                                            .when(custom_flags_menu_open, |col| {
                                                                col.child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap(px(2.0))
                                                                        .p(px(5.0))
                                                                        .rounded(px(6.0))
                                                                        .bg(Palette::canvas())
                                                                        .border_1()
                                                                        .border_color(Palette::border())
                                                                        .children(COMMON_CUSTOM_FLAGS.iter().enumerate().map(|(idx, &(lbl, flg))| {
                                                                            let active = flags_for_menu.contains(flg);
                                                                            div()
                                                                                .id(SharedString::from(format!("je-cflag-{idx}")))
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_between()
                                                                                .gap(px(6.0))
                                                                                .px(px(6.0))
                                                                                .py(px(3.0))
                                                                                .rounded(px(4.0))
                                                                                .text_size(px(10.5))
                                                                                .bg(if active {
                                                                                    Palette::accent_soft()
                                                                                } else {
                                                                                    rgba(0x00000000)
                                                                                })
                                                                                .hover(|s| s.bg(Palette::surface()))
                                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                                    this.toggle_job_edit_custom_flag(flg, window, cx);
                                                                                }))
                                                                                .child(
                                                                                    div()
                                                                                        .text_color(if active {
                                                                                            Palette::accent_text()
                                                                                        } else {
                                                                                            Palette::text()
                                                                                        })
                                                                                        .child(format!("{} {lbl}", if active { "✓" } else { "+" })),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(px(9.5))
                                                                                        .text_color(Palette::muted())
                                                                                        .truncate()
                                                                                        .child(flg),
                                                                                )
                                                                        })),
                                                                )
                                                            })
                                                            .into_any_element(),
                                                    ))
                                                }),
                                        )
                                    }),
                            )
                        })
                        // Card 5: Destination
                        .child(
                            div()
                                .debug_selector(|| "recipe-destination".into())
                                .flex()
                                .flex_col()
                                .flex_shrink_0()
                                .rounded(px(9.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .overflow_hidden()
                                .child(card_header(
                                    "destination",
                                    "Destination",
                                    dest_summary,
                                    false,
                                    dest_collapsed,
                                    cx,
                                ))
                                .when(!dest_collapsed, |card| {
                                    card.child(
                                        div()
                                            .px(px(12.0))
                                            .py(px(10.0))
                                            .border_t_1()
                                            .border_color(Palette::border())
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::muted())
                                                    .child(if is_listed || can_apply {
                                                        "Destination Path"
                                                    } else {
                                                        "Destination Path (optional — leave unchanged to auto-generate)"
                                                    }),
                                            )
                                            .child(
                                                Input::new(&self.transcode.job_edit_dest_input)
                                                    .with_size(ComponentSize::Small),
                                            ),
                                    )
                                }),
                        ),
                ))
                // Fixed footer
                .child(
                    div()
                        .debug_selector(|| "recipe-footer".into())
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .child(modal_btn(
                            "je-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if this.transcode.job_edit_confirm_dup_requeue {
                                    this.transcode.job_edit_confirm_dup_requeue = false;
                                } else {
                                    this.transcode.job_edit_id = None;
                                }
                                cx.notify();
                            }),
                        ))
                        .when(can_requeue, |footer| {
                            let jid_req = job_id.clone();
                            let orig_d = orig_dest.clone();
                            let req_label = if confirm_dup_requeue {
                                if is_listed || can_apply {
                                    "Confirm Enqueue"
                                } else {
                                    "Confirm Re-queue"
                                }
                            } else if is_listed || can_apply {
                                "Enqueue with Recipe"
                            } else {
                                "Re-queue with Recipe"
                            };
                            let on_requeue = cx.listener(move |this, _, _, cx| {
                                let dest_txt = this
                                    .transcode
                                    .job_edit_dest_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_string();
                                let flags_txt = this
                                    .transcode
                                    .job_edit_custom_flags_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_string();
                                let mut recipe = this.transcode.job_edit_recipe.clone();
                                recipe.custom_flags = if flags_txt.is_empty() {
                                    None
                                } else {
                                    Some(flags_txt)
                                };
                                recipe.compat_overrides =
                                    this.transcode.job_edit_compat_overrides.clone();
                                recipe.is_custom = !recipe.matches_builtin_defaults();
                                if !this.transcode.job_edit_confirm_dup_requeue
                                    && this.job_edit_has_duplicate_in_queue(&recipe)
                                {
                                    this.transcode.job_edit_confirm_dup_requeue = true;
                                    cx.notify();
                                    return;
                                }
                                let dest_opt = (!dest_txt.is_empty() && dest_txt != orig_d)
                                    .then_some(dest_txt);
                                match this.backend.requeue_job_with_recipe(
                                    &jid_req,
                                    recipe,
                                    Some(this.transcode.job_edit_compat_overrides.clone()),
                                    dest_opt,
                                ) {
                                    Ok(_) => {
                                        this.transcode.job_edit_confirm_dup_requeue = false;
                                        this.transcode.job_edit_id = None;
                                        this.reload_meta_only(cx);
                                        let qid = this.active_queue_id();
                                        if !qid.is_empty() {
                                            this.ensure_tab_rows_loaded(&qid, true, cx);
                                            this.ensure_queue_jobs_loaded(&qid, true, cx);
                                        }
                                        this.set_status(
                                            "Queued a new copy with updated recipe.",
                                        );
                                    }
                                    Err(err) => this.set_error(err),
                                }
                                cx.notify();
                            });
                            if confirm_dup_requeue {
                                footer.child(
                                    div()
                                        .id("je-requeue")
                                        .px(px(12.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .bg(Palette::warn())
                                        .text_color(rgb(0x111111))
                                        .hover(|s| s.opacity(0.9))
                                        .on_click(on_requeue)
                                        .child(req_label),
                                )
                            } else {
                                footer.child(modal_btn(
                                    "je-requeue",
                                    req_label,
                                    is_listed || !can_apply,
                                    on_requeue,
                                ))
                            }
                        })
                        .when(can_apply, |footer| {
                            let jid_save = job_id.clone();
                            footer.child(modal_btn(
                                "je-save",
                                "Apply Job Changes",
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    let dest_txt = this
                                        .transcode
                                        .job_edit_dest_input
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_string();
                                    let flags_txt = this
                                        .transcode
                                        .job_edit_custom_flags_input
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_string();
                                    let mut recipe = this.transcode.job_edit_recipe.clone();
                                    recipe.custom_flags = if flags_txt.is_empty() {
                                        None
                                    } else {
                                        Some(flags_txt)
                                    };
                                    recipe.compat_overrides =
                                        this.transcode.job_edit_compat_overrides.clone();
                                    recipe.is_custom = !recipe.matches_builtin_defaults();
                                    let patch = crate::queue_ops::PendingJobPatch {
                                        recipe: Some(recipe),
                                        compat_overrides: Some(
                                            this.transcode.job_edit_compat_overrides.clone(),
                                        ),
                                        destination_path: if dest_txt.is_empty() {
                                            None
                                        } else {
                                            Some(dest_txt)
                                        },
                                    };
                                    match this.backend.update_pending_job(&jid_save, patch) {
                                        Ok(updated) => {
                                            this.transcode.job_edit_id = None;
                                            if this.transcode.detail_job_id.as_deref()
                                                == Some(updated.id.as_str())
                                            {
                                                this.transcode.detail_job_record = Some(updated);
                                            }
                                            this.reload_meta_only(cx);
                                            let qid = this.active_queue_id();
                                            if !qid.is_empty() {
                                                this.ensure_tab_rows_loaded(&qid, true, cx);
                                                this.ensure_queue_jobs_loaded(&qid, true, cx);
                                            }
                                        }
                                        Err(err) => this.set_error(err),
                                    }
                                    cx.notify();
                                }),
                            ))
                        }),
                ),
        )
        .into_any_element()
    }

    pub(super) fn render_batch_resolve_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.transcode.batch_resolve_job_ids.len();
        let ids_pub = self.transcode.batch_resolve_job_ids.clone();
        let ids_rep = self.transcode.batch_resolve_job_ids.clone();
        let ids_rev = self.transcode.batch_resolve_job_ids.clone();
        let ids_tr = self.transcode.batch_resolve_job_ids.clone();
        let ids_tr_perm = self.transcode.batch_resolve_job_ids.clone();
        let candidates = &self.transcode.batch_resolve_candidates;
        let eligible_count = candidates.iter().filter(|c| c.eligible).count();
        let reclaim_bytes: u64 = candidates
            .iter()
            .filter(|c| c.eligible)
            .map(|c| c.input_bytes)
            .sum();
        let any_trash_unsupported = candidates.iter().any(|c| c.eligible && !c.trash_supported);

        modal_backdrop(
            "batch-res-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.batch_resolve_open = false;
                this.transcode.batch_resolve_confirm_perm_delete = false;
                this.transcode.batch_resolve_gen = this.transcode.batch_resolve_gen.wrapping_add(1);
                cx.notify();
            }),
            div()
                .debug_selector(|| "review-panel".into())
                .w(relative(0.94))
                .max_w(px(560.0))
                .h(relative(0.94))
                .max_h(px(620.0))
                .min_h_0()
                .overflow_hidden()
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .flex_shrink_0()
                        .child(format!("Review & Resolve Outputs ({count} selected)")),
                )
                .child(modal_scroll_region(
                    &self.transcode.batch_resolve_scroll_handle,
                    div().id("batch-resolve-scroll").child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .when(self.transcode.batch_resolve_loading, |d| {
                                d.child(
                                    div()
                                        .p(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Loading cleanup eligibility & volume trash support…"),
                                )
                            })
                            .when_some(self.transcode.batch_resolve_error.as_ref(), |d, err| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .p(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .text_xs()
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_color(Palette::danger())
                                                .child(format!("Failed to load cleanup candidates: {err}")),
                                        )
                                        .child(modal_btn(
                                            "br-retry-cands",
                                            "Retry",
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.refresh_batch_resolve_candidates(cx);
                                                cx.notify();
                                            }),
                                        )),
                                )
                            })
                            .when(!self.transcode.batch_resolve_loading && self.transcode.batch_resolve_error.is_none() && !candidates.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .p(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(if any_trash_unsupported {
                                            Palette::warn()
                                        } else {
                                            Palette::border()
                                        })
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child(format!(
                                                    "Original Cleanup Candidates: {eligible_count} / {} eligible · Reclaim {}",
                                                    candidates.len(),
                                                    crate::ui::app_shell::format_bytes_pub(reclaim_bytes)
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("br-cleanup-list")
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.0))
                                                .children(candidates.iter().enumerate().map(|(i, c)| {
                                                    let saved = c.input_bytes.saturating_sub(c.output_bytes);
                                                    div()
                                                        .id(SharedString::from(format!("br-cand-{i}")))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.0))
                                                        .px(px(8.0))
                                                        .py(px(4.0))
                                                        .rounded(px(6.0))
                                                        .bg(Palette::canvas())
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(6.0))
                                                                .child(
                                                                    div()
                                                                        .text_color(Palette::text())
                                                                        .truncate()
                                                                        .child(c.source_path.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .text_color(if c.eligible {
                                                                            if c.trash_supported {
                                                                                Palette::ok()
                                                                            } else {
                                                                                Palette::warn()
                                                                            }
                                                                        } else {
                                                                            Palette::muted()
                                                                        })
                                                                        .child(if !c.eligible {
                                                                            "Ineligible".to_string()
                                                                        } else if !c.trash_supported {
                                                                            format!(
                                                                                "No OS Trash · −{}",
                                                                                crate::ui::app_shell::format_bytes_pub(saved)
                                                                            )
                                                                        } else {
                                                                            format!(
                                                                                "Eligible · −{}",
                                                                                crate::ui::app_shell::format_bytes_pub(saved)
                                                                            )
                                                                        }),
                                                                ),
                                                        )
                                                        .when_some(c.ineligibility_reason.as_ref(), |b, reason| {
                                                            b.child(div().text_color(Palette::muted()).child(reason.clone()))
                                                        })
                                                        .when_some(c.trash_note.as_ref().filter(|_| !c.trash_supported), |b, note| {
                                                            b.child(div().text_color(Palette::warn()).child(note.clone()))
                                                        })
                                                })),
                                        ),
                                )
                            })
                            .when(self.transcode.batch_resolve_confirm_perm_delete, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .p(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::danger())
                                                .child("OS Trash Unsupported on One or More Volumes"),
                                        )
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .child("Confirming will permanently delete originals where OS Trash is unavailable. Declining keeps all originals untouched."),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap(px(6.0))
                                                .child(modal_btn(
                                                    "br-perm-confirm",
                                                    "Permanently Delete Originals",
                                                    true,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.run_batch_reviewable_op(
                                                            super::BatchReviewAction::TrashOriginals {
                                                                allow_permanent_delete: true,
                                                            },
                                                            ids_tr_perm.clone(),
                                                            true,
                                                            false,
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                                .child(modal_btn(
                                                    "br-perm-decline",
                                                    "Keep All Originals",
                                                    false,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.transcode.batch_resolve_confirm_perm_delete = false;
                                                        this.set_status("Kept all originals untouched.");
                                                        cx.notify();
                                                    }),
                                                )),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(div().text_xs().text_color(Palette::muted()).child("Optional Target Folder Override"))
                                    .child(Input::new(&self.transcode.batch_resolve_dest_input).with_size(ComponentSize::Small)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .debug_selector(|| "review-actions".into())
                                    .gap(px(6.0))
                                    .child(modal_btn(
                                        "br-publish",
                                        "Publish Staged (No Replace)",
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            let dir = this.transcode.batch_resolve_dest_input.read(cx).value().to_string();
                                            let dir_opt = if dir.trim().is_empty() { None } else { Some(dir.as_str()) };
                                            match this.backend.batch_resolve_staged_publish(
                                                &ids_pub, "publish_no_replace", dir_opt, None, None, None, false,
                                            ) {
                                                Ok(res) => {
                                                    this.transcode.batch_resolve_open = false;
                                                    this.set_status(format!("Published {} / {} job(s).", res.succeeded, res.total));
                                                    this.reload_meta_only(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "br-replace",
                                        "Fault-Tolerant Replace",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.release_inline_preview_handles();
                                            match this.backend.batch_resolve_staged_publish(
                                                &ids_rep, "fault_tolerant_replace", None, None, None, None, false,
                                            ) {
                                                Ok(res) => {
                                                    this.transcode.batch_resolve_open = false;
                                                    this.set_status(format!("Replaced {} / {} job(s).", res.succeeded, res.total));
                                                    this.reload_meta_only(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "br-trash-orig",
                                        "Trash Completed Originals",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            if any_trash_unsupported {
                                                this.transcode.batch_resolve_confirm_perm_delete = true;
                                                cx.notify();
                                                return;
                                            }
                                            this.run_batch_reviewable_op(
                                                super::BatchReviewAction::TrashOriginals {
                                                    allow_permanent_delete: false,
                                                },
                                                ids_tr.clone(),
                                                true,
                                                false,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "br-revert",
                                        "Revert to Originals",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.run_batch_reviewable_op(
                                                super::BatchReviewAction::RevertToOriginal,
                                                ids_rev.clone(),
                                                true,
                                                false,
                                                cx,
                                            );
                                        }),
                                    )),
                            )
                    ),
                ))
                .child(
                    div()
                        .flex()
                        .debug_selector(|| "review-footer".into())
                        .flex_shrink_0()
                        .justify_end()
                        .child(modal_btn(
                            "br-close",
                            "Close",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.transcode.batch_resolve_open = false;
                                this.transcode.batch_resolve_confirm_perm_delete = false;
                                cx.notify();
                            }),
                        )),
                ),
        )
        .into_any_element()
    }
}
