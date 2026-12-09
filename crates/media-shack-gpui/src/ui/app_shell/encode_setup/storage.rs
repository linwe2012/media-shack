use super::setup_help_btn as help_btn;
use super::super::helpers::*;
use super::super::MediaShackApp;
use crate::models::{OutputMode, QueueTab, ReplaceBehavior};
use crate::ui::theme::Palette;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(super) fn render_encode_setup_storage_card(
        &self,
        tab: &QueueTab,
        replacing: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let output = tab.output_config.clone();
        let volume = self.meta.as_ref().and_then(|m| m.volumes.first().cloned());
        let disk_ratio = volume
            .as_ref()
            .filter(|v| v.total_bytes > 0)
            .map(|v| {
                let used = v.total_bytes.saturating_sub(v.free_bytes) as f32;
                (used / v.total_bytes as f32).clamp(0.04, 1.0)
            })
            .unwrap_or(0.0);
        let help_tmpl = self.transcode.setup_help_open.contains("tmpl");

        let tab_out_folder = tab.clone();
        let tab_out_replace = tab.clone();
        let tab_reset_dest = tab.clone();
        let tab_choose_dest = tab.clone();
        let tab_rep_cmp = tab.clone();
        let tab_rep_auto = tab.clone();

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
            )
    }
}
