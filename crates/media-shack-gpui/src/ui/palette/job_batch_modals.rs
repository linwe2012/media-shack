use crate::models::{ContainerFormat, PresetFamily, VideoCodec};
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{modal_backdrop, modal_btn, toggle_chip};
use crate::ui::theme::Palette;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(super) fn render_job_edit_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(job_id) = self.transcode.job_edit_id.clone() else {
            return div().into_any_element();
        };
        let r = self.transcode.job_edit_recipe.clone();
        let ov = self.transcode.job_edit_compat_overrides.clone();
        let show_encode_compat = r.family != PresetFamily::Remux;
        let show_mp4_compat = r.container == ContainerFormat::Mp4;
        modal_backdrop(
            "job-edit-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.job_edit_id = None;
                cx.notify();
            }),
            div()
                .w(px(460.0))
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
                        .child("Edit Pending Job Recipe & Destination"),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .children(
                            [(VideoCodec::Hevc, "HEVC"), (VideoCodec::Av1, "AV1")]
                                .into_iter()
                                .map(|(codec, lbl)| {
                                    let on = r.codec == codec;
                                    div()
                                        .id(SharedString::from(format!("je-codec-{lbl}")))
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if on {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface_elevated()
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
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.transcode.job_edit_recipe.codec = codec;
                                            let (mn, mx) = codec.crf_range();
                                            this.transcode.job_edit_recipe.crf =
                                                this.transcode.job_edit_recipe.crf.clamp(mn, mx);
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                }),
                        )
                        .children(
                            [(ContainerFormat::Mkv, "MKV"), (ContainerFormat::Mp4, "MP4")]
                                .into_iter()
                                .map(|(cont, lbl)| {
                                    let on = r.container == cont;
                                    div()
                                        .id(SharedString::from(format!("je-cont-{lbl}")))
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if on {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface_elevated()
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
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.transcode.job_edit_recipe.container = cont;
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .text_color(Palette::muted())
                                .child(format!("Quality CRF: {}", r.crf)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(modal_btn(
                                    "je-crf-dec",
                                    "−",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        let (mn, _) = this.transcode.job_edit_recipe.codec.crf_range();
                                        this.transcode.job_edit_recipe.crf =
                                            this.transcode.job_edit_recipe.crf.saturating_sub(1).max(mn);
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "je-crf-inc",
                                    "+",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        let (_, mx) = this.transcode.job_edit_recipe.codec.crf_range();
                                        this.transcode.job_edit_recipe.crf =
                                            (this.transcode.job_edit_recipe.crf + 1).min(mx);
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "je-remux",
                                    if r.family == PresetFamily::Remux {
                                        "Mode: Remux"
                                    } else {
                                        "Mode: Archive"
                                    },
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.transcode.job_edit_recipe.family =
                                            if this.transcode.job_edit_recipe.family == PresetFamily::Remux {
                                                PresetFamily::Archive
                                            } else {
                                                PresetFamily::Remux
                                            };
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
                .when(show_encode_compat || show_mp4_compat, |card| {
                    card.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Compatibility Overrides"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .when(show_encode_compat, |row| {
                                        row.child(toggle_chip(
                                            "je-ov-pixfmt",
                                            "Convert Pixel Format → 4:2:0",
                                            ov.allow_pix_fmt_convert,
                                            cx.listener(|this, _, _, cx| {
                                                this.transcode
                                                    .job_edit_compat_overrides
                                                    .allow_pix_fmt_convert = !this
                                                    .transcode
                                                    .job_edit_compat_overrides
                                                    .allow_pix_fmt_convert;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_chip(
                                            "je-ov-deint",
                                            "Deinterlace (bwdif)",
                                            ov.allow_deinterlace,
                                            cx.listener(|this, _, _, cx| {
                                                this.transcode
                                                    .job_edit_compat_overrides
                                                    .allow_deinterlace = !this
                                                    .transcode
                                                    .job_edit_compat_overrides
                                                    .allow_deinterlace;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_chip(
                                            "je-ov-hdr-sdr",
                                            "Convert HDR → SDR",
                                            ov.tonemap_hdr_to_sdr,
                                            cx.listener(|this, _, _, cx| {
                                                let next = !this
                                                    .transcode
                                                    .job_edit_compat_overrides
                                                    .tonemap_hdr_to_sdr;
                                                this.transcode
                                                    .job_edit_compat_overrides
                                                    .tonemap_hdr_to_sdr = next;
                                                if next {
                                                    this.transcode
                                                        .job_edit_compat_overrides
                                                        .allow_hdr_encode = false;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_chip(
                                            "je-ov-hdr",
                                            "Allow HDR Output",
                                            ov.allow_hdr_encode,
                                            cx.listener(|this, _, _, cx| {
                                                let next = !this
                                                    .transcode
                                                    .job_edit_compat_overrides
                                                    .allow_hdr_encode;
                                                this.transcode
                                                    .job_edit_compat_overrides
                                                    .allow_hdr_encode = next;
                                                if next {
                                                    this.transcode
                                                        .job_edit_compat_overrides
                                                        .tonemap_hdr_to_sdr = false;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                    })
                                    .when(show_mp4_compat, |row| {
                                        row.child(toggle_chip(
                                            "je-ov-aac",
                                            "MP4 Audio → AAC",
                                            ov.allow_mp4_audio_aac_fallback,
                                            cx.listener(|this, _, _, cx| {
                                                this.transcode
                                                    .job_edit_compat_overrides
                                                    .allow_mp4_audio_aac_fallback = !this
                                                    .transcode
                                                    .job_edit_compat_overrides
                                                    .allow_mp4_audio_aac_fallback;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_chip(
                                            "je-ov-sub",
                                            "MP4 Subs → mov_text",
                                            ov.allow_mp4_sub_mov_text_fallback,
                                            cx.listener(|this, _, _, cx| {
                                                this.transcode
                                                    .job_edit_compat_overrides
                                                    .allow_mp4_sub_mov_text_fallback = !this
                                                    .transcode
                                                    .job_edit_compat_overrides
                                                    .allow_mp4_sub_mov_text_fallback;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_chip(
                                            "je-ov-omit",
                                            "Omit Incompatible Tracks",
                                            ov.omit_incompatible_tracks,
                                            cx.listener(|this, _, _, cx| {
                                                this.transcode
                                                    .job_edit_compat_overrides
                                                    .omit_incompatible_tracks = !this
                                                    .transcode
                                                    .job_edit_compat_overrides
                                                    .omit_incompatible_tracks;
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Custom Destination Path"),
                        )
                        .child(
                            Input::new(&self.transcode.job_edit_dest_input).with_size(ComponentSize::Small),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "je-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.transcode.job_edit_id = None;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "je-save",
                            "Apply Job Changes",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let dest_txt =
                                    this.transcode.job_edit_dest_input.read(cx).value().trim().to_string();
                                let patch = crate::queue_ops::PendingJobPatch {
                                    recipe: Some(this.transcode.job_edit_recipe.clone()),
                                    compat_overrides: Some(
                                        this.transcode.job_edit_compat_overrides.clone(),
                                    ),
                                    destination_path: if dest_txt.is_empty() {
                                        None
                                    } else {
                                        Some(dest_txt)
                                    },
                                };
                                match this.backend.update_pending_job(&job_id, patch) {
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
                                        this.set_status("Updated pending job settings.");
                                    }
                                    Err(err) => this.set_error(err),
                                }
                                cx.notify();
                            }),
                        )),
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
                .w(px(560.0))
                .max_h(px(620.0))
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
                        .child(format!("Review & Resolve Outputs ({count} selected)")),
                )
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
                                    .max_h(px(160.0))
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
                                    }))
                                    .overflow_y_scrollbar(),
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
                                            this.release_inline_preview_handles();
                                            match this.backend.trash_selected_originals(&ids_tr_perm, true) {
                                                Ok(res) => {
                                                    let ok = res.iter().filter(|(_, r)| r.is_ok()).count();
                                                    this.transcode.batch_resolve_confirm_perm_delete = false;
                                                    this.transcode.batch_resolve_open = false;
                                                    this.set_status(format!(
                                                        "Cleaned {ok} / {} original(s) (permanent delete approved).",
                                                        res.len()
                                                    ));
                                                    this.reload_meta_only(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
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
                                this.release_inline_preview_handles();
                                match this.backend.trash_selected_originals(&ids_tr, false) {
                                    Ok(res) => {
                                        let ok = res.iter().filter(|(_, r)| r.is_ok()).count();
                                        this.transcode.batch_resolve_open = false;
                                        this.set_status(format!("Moved {ok} / {} original(s) to Trash.", res.len()));
                                        this.reload_meta_only(cx);
                                    }
                                    Err(e) => this.set_error(e),
                                }
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "br-revert",
                            "Revert to Originals",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.release_inline_preview_handles();
                                match this.backend.revert_jobs_to_original(&ids_rev) {
                                    Ok(res) => {
                                        let ok = res.iter().filter(|(_, r)| r.is_ok()).count();
                                        this.transcode.batch_resolve_open = false;
                                        this.set_status(format!("Reverted {ok} / {} item(s) to original.", res.len()));
                                        this.reload_meta_only(cx);
                                    }
                                    Err(e) => this.set_error(e),
                                }
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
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
