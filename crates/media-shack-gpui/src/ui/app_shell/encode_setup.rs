use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::Sizable;
use super::helpers::*;
use super::MediaShackApp;
use crate::models::{CleanupPolicy, ContainerFormat, EncodeRecipe, ErrorPolicy, OutputMode, PresetFamily, PresetVariant, ProcessPriority, QueueTab, ReplaceBehavior, VideoCodec};
use crate::ui::components::*;
use crate::ui::palette::SaveNameKind;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::Size as ComponentSize;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(in crate::ui) fn render_encode_setup_panel(
        &self,
        el: Stateful<Div>,
        active_tab: Option<QueueTab>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(tab) = active_tab else {
            return el.child(
                div()
                    .text_xs()
                    .text_color(Palette::muted())
                    .child("Loading workspace configuration…"),
            );
        };

        let recipe = tab.recipe.clone();
        let output = tab.output_config.clone();
        let is_remux = recipe.family == PresetFamily::Remux;
        let is_av1 = recipe.codec == VideoCodec::Av1;
        let crf_max = if is_av1 { 63u32 } else { 51u32 };
        let replacing = output.mode == OutputMode::ReplaceOriginal;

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

        let profiles = self
            .meta
            .as_ref()
            .map(|m| m.profiles.clone())
            .unwrap_or_default();
        let named_presets = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.clone())
            .unwrap_or_default();
        let volume = self.meta.as_ref().and_then(|m| m.volumes.first().cloned());
        let disk_ratio = volume
            .as_ref()
            .filter(|v| v.total_bytes > 0)
            .map(|v| {
                let used = v.total_bytes.saturating_sub(v.free_bytes) as f32;
                (used / v.total_bytes as f32).clamp(0.04, 1.0)
            })
            .unwrap_or(0.0);
        let waiting_count = self.filter.cached_ready_count;

        let cleanup_hint = match tab.cleanup_policy {
            CleanupPolicy::TrashAfterEachFile => {
                "Auto-moves verified originals to OS Trash after each encode"
            }
            CleanupPolicy::ReviewAfterCompletion => {
                "Keeps source files and prompts you to compare & clean up later"
            }
            CleanupPolicy::KeepOriginals => "Keeps source files untouched on disk",
        };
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

        let help_crf = self.transcode.setup_help_open.contains("crf");
        let help_effort = self.transcode.setup_help_open.contains("effort");
        let help_max_res = self.transcode.setup_help_open.contains("max_res");
        let help_tune = self.transcode.setup_help_open.contains("tune");
        let help_tenbit = self.transcode.setup_help_open.contains("tenbit");
        let help_tolerant = self.transcode.setup_help_open.contains("tolerant");
        let help_fgs = self.transcode.setup_help_open.contains("fgs");
        let help_hevc_nr = self.transcode.setup_help_open.contains("hevc_nr");
        let help_vf_denoise = self.transcode.setup_help_open.contains("vf_denoise");
        let help_flags = self.transcode.setup_help_open.contains("flags");
        let help_tmpl = self.transcode.setup_help_open.contains("tmpl");

        let help_btn = |id: &'static str, key: &'static str, open: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .w(px(15.0))
                .h(px(15.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_xs()
                .bg(if open {
                    Palette::accent_soft()
                } else {
                    Palette::surface()
                })
                .border_1()
                .border_color(if open {
                    Palette::accent_border()
                } else {
                    Palette::border()
                })
                .text_color(if open {
                    Palette::accent_text()
                } else {
                    Palette::muted()
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !this.transcode.setup_help_open.remove(key) {
                        this.transcode.setup_help_open.insert(key);
                    }
                    cx.notify();
                }))
                .child("?")
        };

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
        let tab_10bit = tab.clone();
        let tab_tolerant = tab.clone();
        let tab_fgs = tab.clone();
        let tab_hevc_nr = tab.clone();
        let tab_clr_flags = tab.clone();
        let tab_out_folder = tab.clone();
        let tab_out_replace = tab.clone();
        let tab_reset_dest = tab.clone();
        let tab_choose_dest = tab.clone();
        let tab_rep_cmp = tab.clone();
        let tab_rep_auto = tab.clone();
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
        let tab_rec = tab.clone();
        let tab_awake = tab.clone();
        let tab_decode = tab.clone();
        let qid_apply_waiting = tab.id.clone();
        let qid_cycle_profile = tab.id.clone();
        let current_pid = tab.profile_id.clone();
        let profiles_cycle = profiles.clone();

        el
            // 1. Workflow Profile Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(7.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .min_w_0()
                            .gap(px(6.0))
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .whitespace_nowrap()
                                    .child("Workflow Profile"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .when(waiting_count > 0, |row| {
                                        row.child(
                                            div()
                                                .id("btn-apply-waiting")
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded_full()
                                                .cursor_pointer()
                                                .whitespace_nowrap()
                                                .bg(Palette::accent_soft())
                                                .border_1()
                                                .border_color(Palette::accent_border())
                                                .text_color(Palette::accent_text())
                                                .font_weight(FontWeight::MEDIUM)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    match this
                                                        .backend
                                                        .apply_recipe_to_waiting_jobs(&qid_apply_waiting)
                                                    {
                                                        Ok(n) => {
                                                            this.status_message = Some(format!(
                                                                "Applied queue settings to {n} waiting item(s)."
                                                            ));
                                                            this.reload_meta_only(cx);
                                                        }
                                                        Err(e) => {
                                                            this.status_message = Some(e);
                                                            cx.notify();
                                                        }
                                                    }
                                                }))
                                                .child(format!("Apply to Waiting ({waiting_count})")),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("btn-save-profile")
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .whitespace_nowrap()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_save_name_modal(SaveNameKind::Profile, window, cx);
                                            }))
                                            .child("+ Save Profile"),
                                    )
                                    .when_some(tab.profile_id.clone(), |d, pid_del| {
                                        d.child(
                                            div()
                                                .id("btn-del-profile")
                                                .p(px(3.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let _ = this.backend.delete_profile(&pid_del);
                                                    this.set_status("Deleted workflow profile.");
                                                    this.reload_meta_only(cx);
                                                }))
                                                .child(lucide_icon(IconName::Trash, 11.0, Palette::danger())),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("sel-workflow-profile")
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(Palette::canvas())
                            .border_1()
                            .border_color(Palette::border())
                            .hover(|s| s.border_color(Palette::accent_border()))
                            .text_xs()
                            .text_color(Palette::text())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if profiles_cycle.is_empty() {
                                    this.status_message = Some(
                                        "No saved Workflow Profiles yet — using Custom / Queue Settings."
                                            .to_string(),
                                    );
                                    cx.notify();
                                    return;
                                }
                                let next_pid: Option<&str> = match current_pid.as_deref() {
                                    None => profiles_cycle.first().map(|p| p.id.as_str()),
                                    Some(cur) => {
                                        let idx = profiles_cycle.iter().position(|p| p.id == cur);
                                        idx.and_then(|i| profiles_cycle.get(i + 1))
                                            .map(|p| p.id.as_str())
                                    }
                                };
                                if let Ok(updated) = this
                                    .backend
                                    .apply_profile_to_queue(&qid_cycle_profile, next_pid)
                                {
                                    let max_c = updated.recipe.codec.crf_range().1 as f32;
                                    this.transcode.crf_slider.update(cx, |st, cx| {
                                        st.set_range_and_value(
                                            0.0,
                                            max_c,
                                            updated.recipe.crf as f32,
                                            cx,
                                        );
                                    });
                                    this.reload_meta_only(cx);
                                }
                            }))
                            .child(
                                tab.profile_name
                                    .clone()
                                    .unwrap_or_else(|| "Custom / Queue Settings".to_string()),
                            )
                            .child(lucide_icon(IconName::ChevronDown, 12.5, Palette::muted())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child(if waiting_count > 0 {
                                "Updates already-queued waiting items"
                            } else {
                                "Used automatically when adding to Queue"
                            }),
                    ),
            )
            // 2. Encoding Recipe Card
            .child(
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
                                                    if this.backend.update_queue_tab(&next).is_ok() {
                                                        this.transcode.crf_slider.update(cx, |st, cx| {
                                                            st.set_range_and_value(
                                                                0.0, max_c, crf_v, cx,
                                                            );
                                                        });
                                                        this.reload_meta_only(cx);
                                                    }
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
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.transcode.crf_slider.update(cx, |st, cx| {
                                                        st.set_range_and_value(
                                                            0.0, max_c, crf_v, cx,
                                                        );
                                                    });
                                                    this.reload_meta_only(cx);
                                                }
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
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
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
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.transcode.crf_slider.update(
                                                                            cx,
                                                                            |st, cx| {
                                                                                st.set_range_and_value(
                                                                                    0.0, 51.0,
                                                                                    crf_v, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                        this.reload_meta_only(cx);
                                                                    }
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
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.transcode.crf_slider.update(
                                                                            cx,
                                                                            |st, cx| {
                                                                                st.set_range_and_value(
                                                                                    0.0, 63.0,
                                                                                    crf_v, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                        this.reload_meta_only(cx);
                                                                    }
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
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.reload_meta_only(cx);
                                                                    }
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
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.reload_meta_only(cx);
                                                                    }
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
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.transcode.crf_slider.update(cx, |st, cx| {
                                                                st.set_range_and_value(
                                                                    0.0, max_c, crf_v, cx,
                                                                );
                                                            });
                                                            this.reload_meta_only(cx);
                                                        }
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
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.transcode.crf_slider.update(cx, |st, cx| {
                                                                st.set_range_and_value(
                                                                    0.0, max_c, crf_v, cx,
                                                                );
                                                            });
                                                            this.reload_meta_only(cx);
                                                        }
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
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded(px(6.0))
                                                    .bg(Palette::canvas())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(format!("{}", recipe.crf)),
                                            ),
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
                                    .when(help_crf, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child(if is_av1 {
                                                    "AV1 (SVT-AV1) CRF guide: 20–24 Archival · 25–29 Balanced · 30–34 Compact"
                                                } else {
                                                    "HEVC (x265) CRF guide: 16–18 Archival · 19–21 Balanced · 22–24 Compact"
                                                }),
                                        )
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
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child(if is_av1 {
                                                    "At the same CRF, lower P-presets spend more CPU time for smaller files (P6 fastest → P3 maximum savings)."
                                                } else {
                                                    "At the same CRF, slower presets spend more CPU time for smaller files (Medium fastest → Veryslow maximum savings)."
                                                }),
                                        )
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
                                                    }))
                                            })),
                                    )
                                    .when(help_max_res, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Caps the video's short edge (e.g. 4K 3840×2160 → 1920×1080, or portrait 2160×3840 → 1080×1920) using Lanczos scaling. Smaller videos are never upscaled."),
                                        )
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
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.transcode.crf_slider.update(
                                                                        cx,
                                                                        |st, cx| {
                                                                            st.set_range_and_value(
                                                                                0.0, 51.0, crf_v,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    this.status_message = Some(
                                                                        "Applied Anime 10-bit HEVC tuning."
                                                                            .to_string(),
                                                                    );
                                                                    this.reload_meta_only(cx);
                                                                }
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
                                                                                    if this.backend.update_queue_tab(&next).is_ok() {
                                                                                        this.reload_meta_only(cx);
                                                                                    }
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
                                                                                    if this.backend.update_queue_tab(&next).is_ok() {
                                                                                        this.reload_meta_only(cx);
                                                                                    }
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
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("HEVC Fine-Tuning: Animation (-tune animation) preserves flat cel art & crisp lines; AQ 3 (aq-mode=3) allocates extra bits to dark shadows to prevent banding; Film/Grain keeps organic grain."),
                                        )
                                    }),
                                )
                            })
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
                                            d.child(
                                                div()
                                                    .id("toggle-fgs-denoise")
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .pt(px(2.0))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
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
                                                                    .child("Denoise before encoding"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(Palette::muted())
                                                                    .child("MCTF denoise + re-synthesize grain on decode"),
                                                            ),
                                                    )
                                                    .child(render_toggle_pill(fg_denoise)),
                                            )
                                        })
                                        .when(help_fgs, |d| {
                                            d.child(
                                                div()
                                                    .p(px(8.0))
                                                    .rounded(px(7.0))
                                                    .bg(Palette::canvas())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("AV1 Film Grain Synthesis (-svtav1-params film-grain=N:film-grain-denoise=1): denoises older/noisy video before encoding and re-synthesizes natural grain on playback."),
                                            )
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
                            // Pre-Encode Video Denoise (-vf hqdn3d) — codec-agnostic
                            .child({
                                let tab_vf = tab.clone();
                                let cur_vf = recipe.denoise_filter;
                                let vf_presets: [(media_shack_core::models::DenoiseFilter, &str, &str); 3] = [
                                    (media_shack_core::models::DenoiseFilter::Off, "off", "Off"),
                                    (media_shack_core::models::DenoiseFilter::ChromaSpeckles, "chroma_speckles", "Chroma Speckles"),
                                    (media_shack_core::models::DenoiseFilter::General, "general", "General"),
                                ];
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
                                                    .child("Pre-Encode Video Denoise")
                                                    .child(help_btn(
                                                        "help-btn-vf-denoise",
                                                        "vf_denoise",
                                                        help_vf_denoise,
                                                        cx,
                                                    )),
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
                                            .children(vf_presets.into_iter().map(|(val, key, lbl)| {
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
                                            })),
                                    )
                                    .when(help_vf_denoise, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Pre-Encode Video Denoise (-vf hqdn3d): Chroma Speckles (1.5:6:3:8) targets random moving RGB speckles from high-ISO / older sensors using temporal + chroma-heavy denoising while keeping luma detail sharp; General (2.5:4:4:6) cleans general noisy footage."),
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
                            // Saved Presets (+ Save Preset & Delete)
                            .child({
                                let qid_pr = tab.id.clone();
                                let matched_preset = named_presets
                                    .iter()
                                    .filter(|pr| recipe.matches_settings(&pr.recipe))
                                    .find(|pr| recipe.preset_name.as_deref() == Some(pr.name.as_str()))
                                    .or_else(|| {
                                        named_presets
                                            .iter()
                                            .find(|pr| recipe.matches_settings(&pr.recipe))
                                    });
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
                    }),
            )
            // 3. Encoded File Location & Storage Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(9.0))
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
                            .child("Encoded File Location & Storage"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Where to Put Encoded Files"),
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
                                            .id("seg-out-folder")
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if !replacing {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if !replacing {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_out_folder.clone();
                                                next.output_config.mode =
                                                    OutputMode::TemplateFolder;
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child("Save to Folder"),
                                    )
                                    .child(
                                        div()
                                            .id("seg-out-replace")
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if replacing {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if replacing {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_out_replace.clone();
                                                next.output_config.mode =
                                                    OutputMode::ReplaceOriginal;
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child("Replace Original"),
                                    ),
                            ),
                    )
                    .when(!replacing, |card| {
                        let tmpl_presets: [(Option<&str>, &str); 3] = [
                            (None, "Default"),
                            (
                                Some("$sourceFolder/encoded/$sourceFileName"),
                                "$sourceFolder/encoded",
                            ),
                            (
                                Some("$sourceFilePath/../${sourceFileNameStem}.encoded.${ext}"),
                                "../*.encoded",
                            ),
                        ];
                        card
                            // Base Folder + Change + Reset
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .text_xs()
                                                    .child(
                                                        div()
                                                            .text_color(Palette::muted())
                                                            .child("Base Folder"),
                                                    )
                                                    .when(tab.destination_root.is_some(), |row| {
                                                        row.child(
                                                            div()
                                                                .id("btn-reset-dest-root")
                                                                .cursor_pointer()
                                                                .text_color(Palette::accent_text())
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let mut next =
                                                                            tab_reset_dest.clone();
                                                                        next.destination_root =
                                                                            None;
                                                                        if this
                                                                            .backend
                                                                            .update_queue_tab(&next)
                                                                            .is_ok()
                                                                        {
                                                                            this.reload_meta_only(
                                                                                cx,
                                                                            );
                                                                        }
                                                                    },
                                                                ))
                                                                .child("Reset"),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(
                                                        tab.destination_root
                                                            .clone()
                                                            .unwrap_or_else(|| {
                                                                "Same folder as source".to_string()
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("btn-choose-dest-folder")
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |_this, _, _, cx| {
                                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                                    files: false,
                                                    directories: true,
                                                    multiple: false,
                                                    prompt: Some(
                                                        "Choose Encoded Output Folder".into(),
                                                    ),
                                                });
                                                let tab_bg = tab_choose_dest.clone();
                                                cx.spawn(async move |this, cx| {
                                                    let Ok(Ok(Some(paths))) = rx.await else {
                                                        return;
                                                    };
                                                    let Some(first) = paths.first() else {
                                                        return;
                                                    };
                                                    let chosen =
                                                        first.to_string_lossy().to_string();
                                                    let _ = this.update(cx, |app, cx| {
                                                        let mut next = tab_bg.clone();
                                                        next.destination_root = Some(chosen);
                                                        if app
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            app.reload_meta_only(cx);
                                                        }
                                                    });
                                                })
                                                .detach();
                                            }))
                                            .child("Change"),
                                    ),
                            )
                            // Path & Name Template
                            .child(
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
                                            .text_color(Palette::muted())
                                            .child("Path & Name Template")
                                            .child(help_btn(
                                                "help-btn-tmpl",
                                                "tmpl",
                                                help_tmpl,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(4.0))
                                            .children(tmpl_presets.into_iter().map(
                                                |(val, lbl)| {
                                                    let on = output.path_template.as_deref() == val;
                                                    let tab_tm = tab.clone();
                                                    let val_o = val.map(str::to_string);
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "tmpl-{lbl}"
                                                        )))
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
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_tm.clone();
                                                                next.output_config.path_template =
                                                                    val_o.clone();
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
                                    )
                                    .child(Input::new(&self.transcode.output_tmpl_input).with_size(ComponentSize::XSmall))
                                    .when(output.path_template.is_none(), |d| {
                                        let default_tag = tab.recipe.filename_tag();
                                        let default_ext = tab.recipe.container.ext();
                                        let default_dir = if tab.destination_root.is_some() {
                                            "$destRoot/$relDir"
                                        } else {
                                            "$sourceFolder"
                                        };
                                        d.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .font_family(if cfg!(target_os = "macos") {
                                                    "Menlo"
                                                } else {
                                                    "Consolas"
                                                })
                                                .truncate()
                                                .child(format!(
                                                    "Default → {default_dir}/video.{default_tag}.{default_ext}"
                                                )),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(div().flex_1().child(Input::new(&self.transcode.regex_find_input).with_size(ComponentSize::XSmall)))
                                            .child(div().flex_1().child(Input::new(&self.transcode.regex_replace_input).with_size(ComponentSize::XSmall))),
                                    )
                                    .child({
                                        let tab_sv = tab.clone();
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .id("btn-apply-tmpl-regex")
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let tmpl = this.transcode.output_tmpl_input.read(cx).value().trim().to_string();
                                                        let rxf = this.transcode.regex_find_input.read(cx).value().trim().to_string();
                                                        let rxr = this.transcode.regex_replace_input.read(cx).value().to_string();
                                                        let mut next = tab_sv.clone();
                                                        next.output_config.path_template =
                                                            if tmpl.is_empty() { None } else { Some(tmpl) };
                                                        next.output_config.regex_find =
                                                            if rxf.is_empty() { None } else { Some(rxf) };
                                                        next.output_config.regex_replace =
                                                            if rxr.is_empty() { None } else { Some(rxr) };
                                                        if this.backend.update_queue_tab(&next).is_ok() {
                                                            this.set_status("Saved output template & regex rule.");
                                                            this.reload_meta_only(cx);
                                                        }
                                                    }))
                                                    .child("Apply Template / Regex"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-check-preflight")
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::accent_soft())
                                                    .border_1()
                                                    .border_color(Palette::accent_border())
                                                    .text_xs()
                                                    .text_color(Palette::accent_text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.run_active_preflight_check(cx);
                                                    }))
                                                    .child("Check Preflight"),
                                            )
                                    })
                                    .when_some(self.transcode.preflight_report.as_ref(), |d, rep| {
                                        d.child(
                                            div()
                                                .id("preflight-report-scroll")
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.0))
                                                .p(px(8.0))
                                                .max_h(px(220.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(if rep.ok { Palette::ok() } else { Palette::danger() })
                                                .text_xs()
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if rep.ok { Palette::ok() } else { Palette::danger() })
                                                        .child(if rep.ok {
                                                            format!(
                                                                "Preflight OK · {} preview(s) · {} warning(s)",
                                                                rep.previews.len(),
                                                                rep.warnings.len()
                                                            )
                                                        } else {
                                                            format!(
                                                                "{} blocking issue(s) · {} warning(s)",
                                                                rep.blocking_errors.len(),
                                                                rep.warnings.len()
                                                            )
                                                        }),
                                                )
                                                .children(rep.blocking_errors.iter().map(|e| {
                                                    div().text_color(Palette::danger()).child(e.clone())
                                                }))
                                                .children(rep.warnings.iter().map(|w| {
                                                    div().text_color(Palette::warn()).child(w.clone())
                                                }))
                                                .children(rep.previews.iter().enumerate().map(|(pi, pv)| {
                                                    div()
                                                        .id(SharedString::from(format!("pf-pv-{pi}")))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.0))
                                                        .px(px(6.0))
                                                        .py(px(3.0))
                                                        .rounded(px(5.0))
                                                        .bg(Palette::surface())
                                                        .child(
                                                            div()
                                                                .text_color(Palette::text())
                                                                .truncate()
                                                                .child(format!("{} → {}", pv.source_path, pv.destination_path)),
                                                        )
                                                        .when(
                                                            pv.collides_with_source
                                                                || pv.target_exists
                                                                || pv.trash_supported == Some(false)
                                                                || pv.error.is_some(),
                                                            |b| {
                                                                b.child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_wrap()
                                                                        .gap(px(4.0))
                                                                        .when(pv.collides_with_source, |b2| {
                                                                            b2.child(div().text_color(Palette::danger()).child("Collides w/ source"))
                                                                        })
                                                                        .when(pv.target_exists, |b2| {
                                                                            b2.child(div().text_color(Palette::warn()).child("Target exists"))
                                                                        })
                                                                        .when(pv.trash_supported == Some(false), |b2| {
                                                                            b2.child(div().text_color(Palette::warn()).child("OS Trash unsupported"))
                                                                        })
                                                                        .when_some(pv.error.as_ref(), |b2, err| {
                                                                            b2.child(div().text_color(Palette::danger()).child(err.clone()))
                                                                        }),
                                                                )
                                                            },
                                                        )
                                                }))
                                                .overflow_y_scrollbar(),
                                        )
                                    })
                                    .when(help_tmpl, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Default: $sourceFolder/${stem}.${tag}.${ext} (or $destRoot/$relDir/… when Base Folder is set). Variables: $sourceFolder · $sourceFilePath · $sourceFileName · $sourceFileNameStem · $sourceExt · $ext · $tag · $codec · $crf · $destRoot · $relDir"),
                                        )
                                    }),
                            )
                    })
                    .when(replacing, |card| {
                        let keep_cmp =
                            output.replace_behavior == ReplaceBehavior::KeepForComparison;
                        card.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Original File Handling"),
                                )
                                .child(
                                    div()
                                        .id("rep-keep-cmp")
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if keep_cmp {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface()
                                        })
                                        .border_1()
                                        .border_color(if keep_cmp {
                                            Palette::accent_border()
                                        } else {
                                            Palette::border()
                                        })
                                        .text_color(if keep_cmp {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_rep_cmp.clone();
                                            next.output_config.replace_behavior =
                                                ReplaceBehavior::KeepForComparison;
                                            if this.backend.update_queue_tab(&next).is_ok() {
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child("Compare before deleting original (safest)"),
                                )
                                .child(
                                    div()
                                        .id("rep-auto-del")
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if !keep_cmp {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface()
                                        })
                                        .border_1()
                                        .border_color(if !keep_cmp {
                                            Palette::accent_border()
                                        } else {
                                            Palette::border()
                                        })
                                        .text_color(if !keep_cmp {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_rep_auto.clone();
                                            next.output_config.replace_behavior =
                                                ReplaceBehavior::AutoDeleteOriginal;
                                            if this.backend.update_queue_tab(&next).is_ok() {
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child("Replace & remove original after verify"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Uses fault-tolerant staged replacement: verifies new output first, backs up original before swap, and preserves staged output if anything fails."),
                                ),
                        )
                    })
                    // Free Space bar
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
                                    .child(div().text_color(Palette::muted()).child("Free Space"))
                                    .child(div().text_color(Palette::text()).child(
                                        match volume.as_ref() {
                                            Some(v) => format!(
                                                "{} free ({})",
                                                format_bytes(v.free_bytes),
                                                v.mount_point
                                            ),
                                            None => "Auto".to_string(),
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .h(px(5.0))
                                    .w_full()
                                    .rounded_full()
                                    .bg(Palette::canvas())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(disk_ratio))
                                            .rounded_full()
                                            .bg(Palette::accent()),
                                    ),
                            ),
                    ),
            )
            // 4. Originals & Decide Later Card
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
                    ),
            )
            // 5. Overnight & System Rules (Collapsible Accordion Card)
            .child(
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
                    }),
            )
    }
}
