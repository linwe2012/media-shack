use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{lucide_icon, modal_backdrop, modal_btn};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(in crate::ui) fn is_replace_in_flight_for_source(&self, source_path: &str) -> bool {
        self.transcode
            .replace_in_flight_sources
            .contains(source_path)
    }

    pub(in crate::ui) fn can_replace_original_now(&self, job: &crate::models::JobRecord) -> bool {
        let basic = job.status == crate::models::JobStatus::Completed
            && job.cleanup_outcome != crate::models::CleanupOutcome::Trashed
            && !job.destination_path.is_empty()
            && job.destination_path != job.source_path;
        if !basic || self.is_replace_in_flight_for_source(&job.source_path) {
            return false;
        }
        !self
            .queue_ui
            .queued_jobs_cache
            .values()
            .flat_map(|jobs| jobs.iter())
            .any(|sibling| {
                sibling.id != job.id
                    && sibling.source_path == job.source_path
                    && matches!(
                        sibling.status,
                        crate::models::JobStatus::Queued
                            | crate::models::JobStatus::Probing
                            | crate::models::JobStatus::Ready
                            | crate::models::JobStatus::Encoding
                            | crate::models::JobStatus::Verifying
                            | crate::models::JobStatus::Publishing
                    )
            })
    }

    fn replace_source_key(&self, job_id: &str) -> String {
        self.transcode
            .detail_job_record
            .as_ref()
            .filter(|job| job.id == job_id)
            .map(|job| job.source_path.clone())
            .or_else(|| {
                self.active_rows()
                    .and_then(|rows| rows.iter().find(|row| row.id == job_id))
                    .map(|row| row.source_path.clone())
            })
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| format!("job:{job_id}"))
    }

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
        permanent_delete: bool,
        close_detail: bool,
        cx: &mut Context<Self>,
    ) {
        let lock_key = self.replace_source_key(job_id);
        if !self
            .transcode
            .replace_in_flight_sources
            .insert(lock_key.clone())
        {
            return;
        }
        self.release_inline_preview_handles();
        self.set_status(format!("Replacing original \"{src_name}\"…"));
        cx.notify();
        let backend = self.backend.clone();
        let jid = job_id.to_string();
        let name = src_name.to_string();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.replace_original_with_completed_output_options(
                        &jid,
                        permanent_delete,
                        false,
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.replace_in_flight_sources.remove(&lock_key);
                match res {
                    Ok(updated_job) => {
                        app.preview
                            .poster_cache_paths
                            .remove(&updated_job.source_path);
                        if close_detail {
                            app.transcode.detail_job_id = None;
                        }
                        let action = if permanent_delete {
                            "permanently deleted"
                        } else {
                            "moved to Trash"
                        };
                        app.set_status(format!(
                            "Replaced original \"{name}\" with encoded output (original {action})."
                        ));
                        app.reload_meta_only(cx);
                        app.ensure_tab_rows_loaded(&updated_job.queue_id, true, cx);
                    }
                    Err(e) => app.set_error(e),
                }
                cx.notify();
            });
        })
        .detach();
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
        let lock_key = self.replace_source_key(&job_id);
        if !self
            .transcode
            .replace_in_flight_sources
            .insert(lock_key.clone())
        {
            return;
        }
        self.set_status(format!("Checking replacement for \"{src_name}\"…"));
        cx.notify();
        let backend = self.backend.clone();
        let permanent_delete_setting = self.settings.ui_settings.replace_original_permanent_delete;
        let jid = job_id.clone();
        let src = src_name.clone();
        cx.spawn(async move |this, cx| {
            let caps_res = cx
                .background_executor()
                .spawn(async move { backend.get_replace_original_capabilities(&jid) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.replace_in_flight_sources.remove(&lock_key);
                let caps = match caps_res {
                    Ok(caps) => Some(caps),
                    Err(err) => {
                        app.set_error(format!("Failed checking replacement options: {err}"));
                        cx.notify();
                        return;
                    }
                };
                let trash_supported = caps.as_ref().map(|c| c.supports_trash).unwrap_or(true);
                let trash_note = if trash_supported {
                    None
                } else {
                    caps.and_then(|c| c.trash_note)
                        .filter(|n| !n.trim().is_empty())
                        .or_else(|| Some("This volume does not support OS Trash; original files are always permanently deleted.".to_string()))
                };
                if !trash_supported && !permanent_delete_setting {
                    app.transcode.replace_larger_modal = Some(
                        super::ReplaceLargerModalState {
                            job_id,
                            src_name: src,
                            dest_name,
                            input_bytes,
                            output_bytes,
                            permanent_delete: false,
                            trash_supported: false,
                            trash_note,
                            dont_ask_again: false,
                            scope_forever: false,
                            close_detail_on_confirm,
                        },
                    );
                    cx.notify();
                    return;
                }
                let permanent_delete = permanent_delete_setting;
                app.execute_replace_original_for_job(
                    &job_id,
                    &src,
                    permanent_delete,
                    close_detail_on_confirm,
                    cx,
                );
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_replace_larger_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.transcode.replace_larger_modal.clone() else {
            return div().into_any_element();
        };
        let is_larger = state.output_bytes > 0
            && state.input_bytes > 0
            && state.output_bytes > state.input_bytes;
        let has_sizes = state.input_bytes > 0 && state.output_bytes > 0;
        let inp_str = crate::ui::app_shell::format_bytes_pub(state.input_bytes);
        let out_str = crate::ui::app_shell::format_bytes_pub(state.output_bytes);
        let diff_bytes = if is_larger {
            state.output_bytes.saturating_sub(state.input_bytes)
        } else {
            state.input_bytes.saturating_sub(state.output_bytes)
        };
        let diff_str = crate::ui::app_shell::format_bytes_pub(diff_bytes);
        let pct_diff = if state.input_bytes > 0 {
            ((diff_bytes as f64 / state.input_bytes as f64) * 100.0).round() as u64
        } else {
            0
        };
        let permanent_delete = !state.trash_supported || state.permanent_delete;
        let trash_supported = state.trash_supported;
        let trash_note = state.trash_note.clone();
        let dont_ask = state.dont_ask_again;
        let scope_forever = state.scope_forever;

        let title = if is_larger {
            "Replace with larger output?"
        } else {
            "Replace original file?"
        };
        let subtitle = if is_larger {
            format!(
                "The encoded output \"{}\" is larger than the original file \"{}\".",
                state.dest_name, state.src_name
            )
        } else {
            format!(
                "Replace original \"{}\" with encoded \"{}\"?",
                state.src_name, state.dest_name
            )
        };
        let consequence = if permanent_delete {
            if is_larger {
                "If you continue, the original file will be permanently deleted and replaced by this larger output in the original folder."
            } else {
                "The original file will be permanently deleted and this output will become the replacement in the original folder."
            }
        } else if is_larger {
            "If you continue, the original file will be moved to OS Trash and replaced by this larger output in the original folder."
        } else {
            "The original file will be moved to OS Trash and this output will become the replacement in the original folder."
        };
        let dont_ask_label = if is_larger {
            "Don't ask again when replacing with a larger output"
        } else {
            "Don't ask again when replacing original files"
        };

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
                .border_color(if is_larger {
                    Palette::warn()
                } else {
                    Palette::border_strong()
                })
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(if is_larger {
                            lucide_icon(IconName::TriangleAlert, 16.0, Palette::warn())
                        } else {
                            lucide_icon(IconName::Check, 16.0, Palette::accent_text())
                        })
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(title),
                        ),
                )
                .child(div().text_xs().text_color(Palette::text()).child(subtitle))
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
                            .bg(if is_larger {
                                Palette::warn().opacity(0.12)
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(if is_larger {
                                Palette::warn().opacity(0.45)
                            } else {
                                Palette::border()
                            })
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
                                    .text_color(if is_larger {
                                        Palette::warn()
                                    } else if diff_bytes > 0 {
                                        Palette::ok()
                                    } else {
                                        Palette::muted()
                                    })
                                    .child(if is_larger {
                                        format!("+{pct_diff}% larger (+{diff_str})")
                                    } else if diff_bytes > 0 {
                                        format!("-{pct_diff}% smaller (-{diff_str})")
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
                        .child(consequence),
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
                                .id("replace-permanent-delete")
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .when(trash_supported, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(m) =
                                            this.transcode.replace_larger_modal.as_mut()
                                        {
                                            if m.trash_supported {
                                                m.permanent_delete = !m.permanent_delete;
                                            }
                                        }
                                        cx.notify();
                                    }))
                                })
                                .when(!trash_supported, |d| d.opacity(0.6))
                                .child(
                                    div()
                                        .w(px(15.0))
                                        .h(px(15.0))
                                        .rounded(px(4.0))
                                        .border_1()
                                        .border_color(if permanent_delete {
                                            Palette::accent()
                                        } else {
                                            Palette::border()
                                        })
                                        .bg(if permanent_delete {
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
                                        .child(if permanent_delete { "✓" } else { "" }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if trash_supported {
                                            Palette::text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .child("Permanently delete original"),
                                ),
                        )
                        .when_some(trash_note, |d, note| {
                            d.child(
                                div()
                                    .pl(px(23.0))
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child(note),
                            )
                        })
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
                                        .child(dont_ask_label),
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
                                                        if let Some(m) = this
                                                            .transcode
                                                            .replace_larger_modal
                                                            .as_mut()
                                                        {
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
                                                        if let Some(m) = this
                                                            .transcode
                                                            .replace_larger_modal
                                                            .as_mut()
                                                        {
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
                        .child(if is_larger {
                            let btn_label = if permanent_delete {
                                "Replace Anyway & Delete Permanently"
                            } else {
                                "Replace Anyway & Move to Trash"
                            };
                            let btn_bg = if permanent_delete {
                                Palette::danger()
                            } else {
                                Palette::warn()
                            };
                            let btn_fg = if permanent_delete {
                                gpui::rgb(0xffffff)
                            } else {
                                gpui::rgb(0x141414)
                            };
                            div()
                                .id("replace-larger-confirm")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(btn_bg)
                                .hover(|s| s.opacity(0.9))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(btn_fg)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else {
                                        return;
                                    };
                                    let effective_perm = !m.trash_supported || m.permanent_delete;
                                    let mut settings_dirty = false;
                                    if m.trash_supported
                                        && this
                                            .settings
                                            .ui_settings
                                            .replace_original_permanent_delete
                                            != m.permanent_delete
                                    {
                                        this.settings
                                            .ui_settings
                                            .replace_original_permanent_delete = m.permanent_delete;
                                        settings_dirty = true;
                                    }
                                    if m.dont_ask_again {
                                        if m.scope_forever {
                                            this.settings.ui_settings.confirm_replace_larger =
                                                false;
                                            this.transcode.skip_confirm_replace_larger_session =
                                                false;
                                            settings_dirty = true;
                                        } else {
                                            this.transcode.skip_confirm_replace_larger_session =
                                                true;
                                        }
                                    }
                                    if settings_dirty {
                                        this.persist_settings();
                                    }
                                    this.execute_replace_original_for_job(
                                        &m.job_id,
                                        &m.src_name,
                                        effective_perm,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }))
                                .child(btn_label)
                                .into_any_element()
                        } else if permanent_delete {
                            div()
                                .id("replace-confirm-ok")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::danger())
                                .hover(|s| s.opacity(0.9))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else {
                                        return;
                                    };
                                    let effective_perm = !m.trash_supported || m.permanent_delete;
                                    let mut settings_dirty = false;
                                    if m.trash_supported
                                        && this
                                            .settings
                                            .ui_settings
                                            .replace_original_permanent_delete
                                            != m.permanent_delete
                                    {
                                        this.settings
                                            .ui_settings
                                            .replace_original_permanent_delete = m.permanent_delete;
                                        settings_dirty = true;
                                    }
                                    if m.dont_ask_again {
                                        if m.scope_forever {
                                            this.settings.ui_settings.confirm_replace_original =
                                                false;
                                            this.transcode.skip_confirm_replace_original_session =
                                                false;
                                            settings_dirty = true;
                                        } else {
                                            this.transcode.skip_confirm_replace_original_session =
                                                true;
                                        }
                                    }
                                    if settings_dirty {
                                        this.persist_settings();
                                    }
                                    this.execute_replace_original_for_job(
                                        &m.job_id,
                                        &m.src_name,
                                        effective_perm,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }))
                                .child("Replace & Delete Permanently")
                                .into_any_element()
                        } else {
                            modal_btn(
                                "replace-confirm-ok",
                                "Replace & Move to Trash",
                                true,
                                cx.listener(|this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else {
                                        return;
                                    };
                                    let effective_perm = !m.trash_supported || m.permanent_delete;
                                    let mut settings_dirty = false;
                                    if m.trash_supported
                                        && this
                                            .settings
                                            .ui_settings
                                            .replace_original_permanent_delete
                                            != m.permanent_delete
                                    {
                                        this.settings
                                            .ui_settings
                                            .replace_original_permanent_delete = m.permanent_delete;
                                        settings_dirty = true;
                                    }
                                    if m.dont_ask_again {
                                        if m.scope_forever {
                                            this.settings.ui_settings.confirm_replace_original =
                                                false;
                                            this.transcode.skip_confirm_replace_original_session =
                                                false;
                                            settings_dirty = true;
                                        } else {
                                            this.transcode.skip_confirm_replace_original_session =
                                                true;
                                        }
                                    }
                                    if settings_dirty {
                                        this.persist_settings();
                                    }
                                    this.execute_replace_original_for_job(
                                        &m.job_id,
                                        &m.src_name,
                                        effective_perm,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }),
                            )
                            .into_any_element()
                        }),
                ),
        )
        .into_any_element()
    }
}
