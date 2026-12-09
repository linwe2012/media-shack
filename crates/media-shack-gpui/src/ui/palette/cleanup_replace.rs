use super::ReplaceLargerModalState;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{lucide_icon, modal_backdrop, modal_btn};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(super) fn render_cleanup_consent_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(pending) = self.transcode.pending_cleanup_consent.clone() else {
            return div().into_any_element();
        };
        let count = pending.response.consent_jobs.len();
        let total = crate::ui::app_shell::format_bytes_pub(pending.response.consent_total_bytes);

        modal_backdrop(
            "consent-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.pending_cleanup_consent = None;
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
                .border_color(Palette::warn())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::TriangleAlert, 16.0, Palette::warn()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Confirm Automatic Original Trash Policy"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(format!(
                            "{count} job(s) totaling {total} will automatically move each verified original file to recoverable OS Trash after its encoded output passes verification."
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "consent-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.transcode.pending_cleanup_consent = None;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "consent-confirm",
                            "Confirm & Start Encoding",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let p = pending.clone();
                                this.transcode.pending_cleanup_consent = None;
                                match p.queue_id {
                                    Some(qid) if p.job_ids.is_empty() => {
                                        this.run_start_queue_with_consent(&qid, Some(true), cx)
                                    }
                                    Some(qid) => this.run_enqueue_with_consent(&qid, &p.job_ids, Some(true), cx),
                                    None => this.run_start_all_ready_queues(Some(true), cx),
                                }
                            }),
                        )),
                ),
        )
        .into_any_element()
    }

    pub(in crate::ui) fn execute_replace_original_for_job(
        &mut self,
        job_id: &str,
        src_name: &str,
        close_detail: bool,
        cx: &mut Context<Self>,
    ) {
        self.release_inline_preview_handles();
        match self.backend.replace_original_with_completed_output(job_id) {
            Ok(updated_job) => {
                self.preview.poster_cache_paths.remove(&updated_job.source_path);
                if close_detail {
                    self.transcode.detail_job_id = None;
                }
                self.set_status(format!(
                    "Replaced original \"{src_name}\" with encoded output."
                ));
                self.reload_active_queue_data(cx);
            }
            Err(e) => self.set_error(e),
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui) fn request_replace_original_for_job(
        &mut self,
        job_id: String,
        src_name: String,
        dest_name: String,
        input_bytes: u64,
        output_bytes: u64,
        close_detail_on_confirm: bool,
        cx: &mut Context<Self>,
    ) {
        let is_larger = output_bytes > 0 && input_bytes > 0 && output_bytes > input_bytes;
        if is_larger
            && (!self.settings.ui_settings.confirm_replace_larger
                || self.transcode.skip_confirm_replace_larger_session)
        {
            self.execute_replace_original_for_job(&job_id, &src_name, close_detail_on_confirm, cx);
            return;
        }
        self.transcode.replace_larger_modal = Some(ReplaceLargerModalState {
            job_id,
            src_name,
            dest_name,
            input_bytes,
            output_bytes,
            dont_ask_again: false,
            scope_forever: false,
            close_detail_on_confirm,
        });
        cx.notify();
    }

    pub(super) fn render_replace_larger_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.transcode.replace_larger_modal.clone() else {
            return div().into_any_element();
        };
        let is_larger =
            state.output_bytes > 0 && state.input_bytes > 0 && state.output_bytes > state.input_bytes;
        let inp_str = crate::ui::app_shell::format_bytes_pub(state.input_bytes);
        let out_str = crate::ui::app_shell::format_bytes_pub(state.output_bytes);
        if !is_larger {
            let has_sizes = state.input_bytes > 0 && state.output_bytes > 0;
            let saved_bytes = state.input_bytes.saturating_sub(state.output_bytes);
            let saved_str = crate::ui::app_shell::format_bytes_pub(saved_bytes);
            let pct_saved = if state.input_bytes > 0 {
                ((saved_bytes as f64 / state.input_bytes as f64) * 100.0).round() as u64
            } else {
                0
            };
            return modal_backdrop(
                "replace-confirm-backdrop",
                cx.listener(|this, _, _, cx| {
                    this.transcode.replace_larger_modal = None;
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
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(lucide_icon(IconName::Check, 16.0, Palette::accent_text()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Replace original file?"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::text())
                            .child(format!(
                                "Replace original \"{}\" with encoded \"{}\"?",
                                state.src_name, state.dest_name
                            )),
                    )
                    .when(has_sizes, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .child(format!("{inp_str} -> {out_str}")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if saved_bytes > 0 {
                                            Palette::ok()
                                        } else {
                                            Palette::muted()
                                        })
                                        .child(if saved_bytes > 0 {
                                            format!("-{pct_saved}% smaller (-{saved_str})")
                                        } else {
                                            "Same size".to_string()
                                        }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child("The original file will be moved to Trash and this output will become the replacement in the original folder."),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.0))
                            .child(modal_btn(
                                "replace-confirm-cancel",
                                "Cancel",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.transcode.replace_larger_modal = None;
                                    cx.notify();
                                }),
                            ))
                            .child(modal_btn(
                                "replace-confirm-ok",
                                "Replace Original",
                                true,
                                cx.listener(|this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else {
                                        return;
                                    };
                                    this.execute_replace_original_for_job(
                                        &m.job_id,
                                        &m.src_name,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }),
                            )),
                    ),
            )
            .into_any_element();
        }
        let diff_bytes = state.output_bytes.saturating_sub(state.input_bytes);
        let diff_str = crate::ui::app_shell::format_bytes_pub(diff_bytes);
        let pct_larger = if state.input_bytes > 0 {
            ((diff_bytes as f64 / state.input_bytes as f64) * 100.0).round() as u64
        } else {
            0
        };
        let dont_ask = state.dont_ask_again;
        let scope_forever = state.scope_forever;

        modal_backdrop(
            "replace-larger-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.replace_larger_modal = None;
                cx.notify();
            }),
            div()
                .w(px(470.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::warn())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::TriangleAlert, 16.0, Palette::warn()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Replace with larger output?"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::text())
                        .child(format!(
                            "The encoded output \"{}\" is larger than the original file \"{}\".",
                            state.dest_name, state.src_name
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(Palette::warn().opacity(0.12))
                        .border_1()
                        .border_color(Palette::warn().opacity(0.45))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::text())
                                .child(format!("{inp_str} -> {out_str}")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::warn())
                                .child(format!("+{pct_larger}% larger (+{diff_str})")),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("If you continue, the original file will be moved to Trash and replaced by this larger output in the original folder."),
                )
                .child(
                    div()
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("replace-larger-dont-ask")
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                        m.dont_ask_again = !m.dont_ask_again;
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(15.0))
                                        .h(px(15.0))
                                        .rounded(px(4.0))
                                        .border_1()
                                        .border_color(if dont_ask {
                                            Palette::accent()
                                        } else {
                                            Palette::border()
                                        })
                                        .bg(if dont_ask {
                                            Palette::accent()
                                        } else {
                                            Palette::surface_elevated()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Palette::accent_fg())
                                        .child(if dont_ask { "✓" } else { "" }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .child("Don't ask again when replacing with a larger output"),
                                ),
                        )
                        .when(dont_ask, |d| {
                            d.child(
                                div()
                                    .pl(px(23.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .p(px(2.0))
                                            .rounded(px(7.0))
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .child(
                                                div()
                                                    .id("replace-larger-scope-session")
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .text_size(px(11.0))
                                                    .font_weight(if !scope_forever {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .bg(if !scope_forever {
                                                        Palette::surface()
                                                    } else {
                                                        Palette::surface_elevated()
                                                    })
                                                    .text_color(if !scope_forever {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                                            m.scope_forever = false;
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("This session"),
                                            )
                                            .child(
                                                div()
                                                    .id("replace-larger-scope-forever")
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .text_size(px(11.0))
                                                    .font_weight(if scope_forever {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .bg(if scope_forever {
                                                        Palette::surface()
                                                    } else {
                                                        Palette::surface_elevated()
                                                    })
                                                    .text_color(if scope_forever {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                                            m.scope_forever = true;
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("Forever"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .child("You can turn this back on in Settings."),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "replace-larger-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.transcode.replace_larger_modal = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .id("replace-larger-confirm")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::warn())
                                .hover(|s| s.opacity(0.9))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::rgb(0x141414))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else {
                                        return;
                                    };
                                    if m.dont_ask_again {
                                        if m.scope_forever {
                                            this.settings.ui_settings.confirm_replace_larger = false;
                                            this.transcode.skip_confirm_replace_larger_session = false;
                                            this.persist_settings();
                                        } else {
                                            this.transcode.skip_confirm_replace_larger_session = true;
                                        }
                                    }
                                    this.execute_replace_original_for_job(
                                        &m.job_id,
                                        &m.src_name,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }))
                                .child("Replace Anyway"),
                        ),
                ),
        )
        .into_any_element()
    }

}
