use crate::models::ReplacePermanentConfirmation;
use super::{BatchReviewAction, BatchReviewItem, BatchReviewModalState};
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{lucide_icon, modal_backdrop, modal_btn, modal_scroll_region};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;

fn parse_replace_review_error(err: &str) -> Option<(String, String)> {
    let rest = err.trim().strip_prefix("REPLACE_REVIEW:")?;
    let (token, reason) = rest.split_once(':')?;
    let token = token.trim();
    let reason = reason.trim();
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_hexdigit()) || reason.is_empty() {
        return None;
    }
    Some((token.to_string(), reason.to_string()))
}

pub(super) fn sanitize_review_error(err: &str) -> String {
    let trimmed = err.trim();
    if let Some(rest) = trimmed.strip_prefix("REPLACE_REVIEW:") {
        if let Some((_, reason)) = rest.split_once(':') {
            let reason = reason.trim();
            if !reason.is_empty() {
                return reason.to_string();
            }
        }
        return "Operation requires review and could not be overridden.".to_string();
    }
    trimmed.to_string()
}

fn partition_batch_review_outcomes<T>(
    outcomes: &[(String, Result<T, String>)],
    allow_review: bool,
) -> (usize, Vec<(String, String, String)>, Vec<String>) {
    let mut ok_count = 0usize;
    let mut reviewable = Vec::new();
    let mut other_errors = Vec::new();
    for (job_id, result) in outcomes {
        match result {
            Ok(_) => ok_count += 1,
            Err(err) => {
                if allow_review {
                    if let Some((token, reason)) = parse_replace_review_error(err) {
                        reviewable.push((job_id.clone(), token, reason));
                        continue;
                    }
                }
                other_errors.push(sanitize_review_error(err));
            }
        }
    }
    (ok_count, reviewable, other_errors)
}

fn batch_review_success_msg(action: BatchReviewAction, ok: usize) -> String {
    match action {
        BatchReviewAction::DeleteOutputs { move_to_trash: true } => {
            format!("Moved {ok} output file(s) to Trash.")
        }
        BatchReviewAction::DeleteOutputs {
            move_to_trash: false,
        } => format!("Permanently deleted {ok} output file(s)."),
        BatchReviewAction::RevertToOriginal => {
            format!("Reverted {ok} item(s) to original.")
        }
        BatchReviewAction::TrashOriginals {
            allow_permanent_delete: false,
        } => format!("Moved {ok} original(s) to Trash."),
        BatchReviewAction::TrashOriginals {
            allow_permanent_delete: true,
        } => format!("Cleaned {ok} original(s) (permanent delete approved where needed)."),
    }
}

fn batch_review_partial_err_msg(
    action: BatchReviewAction,
    ok: usize,
    total: usize,
    first_err: &str,
) -> String {
    let verb = match action {
        BatchReviewAction::DeleteOutputs { .. } => "Deleted",
        BatchReviewAction::RevertToOriginal => "Reverted",
        BatchReviewAction::TrashOriginals { .. } => "Cleaned",
    };
    let noun = match action {
        BatchReviewAction::DeleteOutputs { .. } => "output(s)",
        BatchReviewAction::RevertToOriginal => "item(s)",
        BatchReviewAction::TrashOriginals { .. } => "original(s)",
    };
    if ok > 0 {
        format!("{verb} {ok} / {total} {noun}. First error: {first_err}")
    } else {
        first_err.to_string()
    }
}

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
                            if pending.start_now { "Confirm & Start Encoding" } else { "Confirm & Add to Queue" },
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let p = pending.clone();
                                this.transcode.pending_cleanup_consent = None;
                                let reviewed = p.response.consent_batch_id.clone();
                                match p.queue_id {
                                    Some(qid) if p.job_ids.is_empty() => {
                                        this.run_start_queue_with_consent(&qid, reviewed, cx)
                                    }
                                    Some(qid) => this.run_admit_jobs_with_consent(
                                        &qid, &p.job_ids, reviewed, p.start_now, cx,
                                    ),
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
        self.execute_replace_original_for_job_with_review(
            job_id,
            src_name,
            String::new(),
            0,
            0,
            permanent_delete,
            false,
            None,
            close_detail,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui) fn execute_replace_original_for_job_with_review(
        &mut self,
        job_id: &str,
        src_name: &str,
        dest_name: String,
        input_bytes: u64,
        output_bytes: u64,
        permanent_delete: bool,
        keep_backup: bool,
        review_token: Option<String>,
        close_detail: bool,
        cx: &mut Context<Self>,
    ) {
        self.execute_replace_with_scoped_backup(
            job_id, src_name, dest_name, input_bytes, output_bytes, permanent_delete,
            keep_backup, review_token, None, close_detail, cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_replace_with_scoped_backup(
        &mut self,
        job_id: &str,
        src_name: &str,
        dest_name: String,
        input_bytes: u64,
        output_bytes: u64,
        permanent_delete: bool,
        keep_backup: bool,
        review_token: Option<String>,
        backup_scope: Option<crate::models::ReplaceBackupRequest>,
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
        let jid_ui = jid.clone();
        let name = src_name.to_string();
        let review_token_bg = review_token;
        let backup_scope_bg = backup_scope.clone();
        let progress_id = uuid::Uuid::new_v4();
        self.transcode.file_verifications.insert(
            progress_id, (format!("Replacing {src_name}"), None),
        );
        let tx = Self::watch_output_removal(progress_id, cx);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.replace_original_with_scoped_backup(
                        &jid,
                        permanent_delete,
                        keep_backup,
                        review_token_bg.as_deref(),
                        backup_scope_bg.as_ref(),
                        |p| { let _ = tx.send(p.clone()); },
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.file_verifications.remove(&progress_id);
                app.transcode.replace_in_flight_sources.remove(&lock_key);
                match res {
                    Ok(updated_job) => {
                        app.preview
                            .poster_cache_paths
                            .remove(&updated_job.source_path);
                        if close_detail {
                            app.transcode.detail_job_id = None;
                        }
                        let action = if keep_backup {
                            "backup kept"
                        } else if permanent_delete {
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
                    Err(e) => {
                        if let Some(message) = e.strip_prefix("REPLACE_SHARE_REVIEW:") {
                            app.transcode.replace_larger_modal = Some(super::ReplaceLargerModalState {
                                job_id: jid_ui, src_name: name, dest_name, input_bytes, output_bytes,
                                permanent_delete: false, trash_supported: false,
                                trash_note: Some(message.to_owned()), backup_scope_key: None,
                                backup_scope_request: None, permanent_confirmation: None, dont_ask_again: false,
                                scope_forever: false, close_detail_on_confirm: close_detail,
                                keep_backup: true, review_token: None, review_reason: None, caps_error: None,
                            });
                            cx.notify();
                            return;
                        }
                        if let Some((token, reason)) = parse_replace_review_error(&e) {
                            let resolved_dest = if !dest_name.is_empty() {
                                dest_name
                            } else {
                                app.transcode
                                    .detail_job_record
                                    .as_ref()
                                    .filter(|j| j.id == jid_ui)
                                    .map(|j| {
                                        std::path::Path::new(&j.destination_path)
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or(&j.destination_path)
                                            .to_string()
                                    })
                                    .unwrap_or_else(|| "encoded output".to_string())
                            };
                            let (res_in, res_out) = if input_bytes > 0 || output_bytes > 0 {
                                (input_bytes, output_bytes)
                            } else {
                                app.transcode
                                    .detail_job_record
                                    .as_ref()
                                    .filter(|j| j.id == jid_ui)
                                    .map(|j| {
                                        (
                                            j.input_bytes,
                                            j.output_bytes.or(j.staged_bytes).unwrap_or(0),
                                        )
                                    })
                                    .unwrap_or((0, 0))
                            };
                            app.transcode.replace_larger_modal = Some(
                                super::ReplaceLargerModalState {
                                    job_id: jid_ui,
                                    src_name: name,
                                    dest_name: resolved_dest,
                                    input_bytes: res_in,
                                    output_bytes: res_out,
                                    permanent_delete,
                                    trash_supported: !permanent_delete,
                                    trash_note: None,
                                    backup_scope_key: None,
                                    backup_scope_request: backup_scope,
                                    permanent_confirmation: None,
                                    dont_ask_again: false,
                                    scope_forever: false,
                                    close_detail_on_confirm: close_detail,
                                    keep_backup,
                                    review_token: Some(token),
                                    review_reason: Some(reason),
                                    caps_error: None,
                                },
                            );
                            cx.notify();
                            return;
                        }
                        app.set_error(sanitize_review_error(&e));
                    }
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

        let jid = job_id.clone();
        let src = src_name.clone();
        cx.spawn(async move |this, cx| {
            let (copy_review, caps_res) = cx
                .background_executor()
                .spawn(async move {
                    let review = backend.prepare_staged_copy_review(&jid);
                    let caps = if matches!(&review, Ok(None)) {
                        Some(backend.get_replace_original_capabilities(&jid))
                    } else { None };
                    (review, caps)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.replace_in_flight_sources.remove(&lock_key);
                match copy_review {
                    Ok(Some(review)) => {
                        app.open_prepared_copy_review(job_id, review, cx);
                        return;
                    }
                    Err(err) => {
                        app.set_error(err);
                        cx.notify();
                        return;
                    }
                    Ok(None) => {}
                }
                let Some(caps_res) = caps_res else { return };
                let caps = match caps_res {
                    Ok(caps) => Some(caps),
                    Err(err) => {
                        app.transcode.replace_larger_modal = Some(
                            super::ReplaceLargerModalState {
                                job_id,
                                src_name: src,
                                dest_name,
                                input_bytes,
                                output_bytes,
                                permanent_delete: false,
                                trash_supported: false,
                                trash_note: Some(format!(
                                    "Could not verify OS Trash support ({err}). Keep a backup, explicitly choose permanent deletion, retry check, or cancel."
                                )),
                                backup_scope_key: None,
                                backup_scope_request: None,
                                permanent_confirmation: None,
                                dont_ask_again: false,
                                scope_forever: false,
                                close_detail_on_confirm,
                                keep_backup: true,
                                review_token: None,
                                review_reason: None,
                                caps_error: Some(err),
                            },
                        );
                        cx.notify();
                        return;
                    }
                };
                let trash_supported = caps.as_ref().is_some_and(|c| c.supports_trash);
                let backup_scope = caps.as_ref().and_then(|c| c.replace_backup.clone());
                let backup_scope_key = backup_scope.as_ref().map(|scope| scope.key.clone());
                let known_no_trash = !trash_supported && backup_scope_key.is_some();
                let trash_note = (!trash_supported && !known_no_trash)
                    .then(|| "OS Trash is unavailable or couldn’t be verified. Keep a backup.".to_string());
                let permanent_delete_setting = app.settings.ui_settings.replace_original_permanent_delete;
                let is_larger = input_bytes > 0 && output_bytes > input_bytes;
                if let Some(scope) = backup_scope.filter(|scope| known_no_trash && input_bytes > 0
                    && output_bytes > 0 && scope.permanent_confirmation.is_some())
                {
                    app.execute_replace_with_scoped_backup(
                        &job_id, &src, dest_name, input_bytes, output_bytes, true, false,
                        None, Some(crate::models::ReplaceBackupRequest {
                            key: scope.key, larger: is_larger, remember: false,
                            permanent_confirmation: scope.permanent_confirmation,
                        }), close_detail_on_confirm, cx,
                    );
                    return;
                }
                let skip_recoverable = if is_larger {
                    !app.settings.ui_settings.confirm_replace_larger
                        || app.transcode.skip_confirm_replace_larger_session
                } else {
                    !app.settings.ui_settings.confirm_replace_original
                        || app.transcode.skip_confirm_replace_original_session
                };
                if !trash_supported || permanent_delete_setting || !skip_recoverable {
                    app.transcode.replace_larger_modal = Some(
                        super::ReplaceLargerModalState {
                            job_id,
                            src_name: src,
                            dest_name,
                            input_bytes,
                            output_bytes,
                            permanent_delete: known_no_trash || (trash_supported && permanent_delete_setting),
                            trash_supported,
                            trash_note,
                            backup_scope_key,
                            backup_scope_request: None,
                            permanent_confirmation: known_no_trash.then_some(ReplacePermanentConfirmation::Session),
                            dont_ask_again: false,
                            scope_forever: false,
                            close_detail_on_confirm,
                            keep_backup: !trash_supported && !known_no_trash,
                            review_token: None,
                            review_reason: None,
                            caps_error: None,
                        },
                    );
                    cx.notify();
                    return;
                }
                let permanent_delete = permanent_delete_setting;
                app.execute_replace_original_for_job_with_review(
                    &job_id,
                    &src,
                    dest_name,
                    input_bytes,
                    output_bytes,
                    permanent_delete,
                    false,
                    None,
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
        let is_review_mode = state.review_token.is_some();
        let is_caps_error_mode = state.caps_error.is_some();
        let review_reason = state.review_reason.clone();
        let permanent_delete = state.permanent_delete;
        let no_trash = !state.trash_supported && !is_review_mode;
        let locked_permanent = no_trash && state.backup_scope_key.is_some();
        let can_remember = locked_permanent && permanent_delete && has_sizes;
        let permanent_scope = state.permanent_confirmation.unwrap_or(ReplacePermanentConfirmation::Session);
        let keep_backup = state.keep_backup;
        let trash_supported = state.trash_supported;
        let trash_note = state.trash_note.clone();
        let dont_ask = state.dont_ask_again && (!permanent_delete || locked_permanent);
        let scope_forever = state.scope_forever;

        let title = if is_review_mode {
            "Review before replacing original?"
        } else if is_caps_error_mode {
            "Replacement check failed"
        } else if is_larger {
            "Replace with larger output?"
        } else {
            "Replace original file?"
        };
        let subtitle = if is_review_mode {
            format!(
                "Replace original \"{}\" with encoded \"{}\"?",
                state.src_name, state.dest_name
            )
        } else if is_larger {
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
        let consequence = if keep_backup {
            "If you continue, a backup of the original file will be kept and this output will replace it in the original folder."
        } else if permanent_delete {
            if is_larger && !is_review_mode {
                "The original will be permanently deleted. Replace checks samples, not every byte."
            } else {
                "The original will be permanently deleted. Replace checks samples, not every byte."
            }
        } else if is_larger && !is_review_mode {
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
                .border_color(if is_larger || is_review_mode {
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
                        .child(if is_larger || is_review_mode {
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
                .when_some(review_reason, |d, reason| {
                    d.child(
                        div()
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(8.0))
                            .bg(Palette::warn().opacity(0.12))
                            .border_1()
                            .border_color(Palette::warn().opacity(0.45))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::warn())
                            .child(reason),
                    )
                })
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
                .when(no_trash, |d| d.child(
                    div().id("replace-smb-dont-ask").text_xs().flex().flex_col().gap(px(3.))
                        .when(locked_permanent, |d| d.child(
                            div().text_color(Palette::text()).child("✓ Permanently delete original"),
                        ))
                        .child(if can_remember {
                            modal_btn(
                                "replace-smb-remember",
                                if dont_ask { "✓ Don't ask again for permanent replacement" }
                                else { "Don't ask again for permanent replacement" },
                                false,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                        if m.permanent_delete && !m.keep_backup && m.backup_scope_key.is_some() {
                                            m.dont_ask_again = !m.dont_ask_again;
                                        }
                                    }
                                    cx.notify();
                                }),
                            ).into_any_element()
                        } else {
                            div().text_color(Palette::muted())
                                .child("Don't ask again for permanent replacement").into_any_element()
                        })
                        .when(can_remember && dont_ask, |d| {
                            let labels = [
                                ("This session", ReplacePermanentConfirmation::Session),
                                ("Permanently", ReplacePermanentConfirmation::Permanently),
                                ("On this share", ReplacePermanentConfirmation::Share),
                            ];
                            d.child(div().flex().flex_wrap().gap(px(4.0)).children(labels.map(|(label, scope)| {
                                modal_btn(label, label, scope == permanent_scope, cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                        m.permanent_confirmation = Some(scope);
                                    }
                                    cx.notify();
                                }))
                            })))
                        })
                        .when(!can_remember && no_trash, |d| d.child(
                            div().text_color(Palette::muted()).child("This share or the file sizes couldn't be verified. Replace will still ask.")
                        ))
                ))
                .when(!is_review_mode && !no_trash, |root| {
                    root.child(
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
                        .when(!permanent_delete, |d| d.child(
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
                        ))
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
                })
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
                        .when(no_trash, |d| {
                            d.when(is_caps_error_mode, |d| d.child(modal_btn(
                                "replace-caps-retry",
                                "Retry Check",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else {
                                        return;
                                    };
                                    this.request_replace_original_for_job(
                                        m.job_id,
                                        m.src_name,
                                        m.dest_name,
                                        m.input_bytes,
                                        m.output_bytes,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }),
                            )))
                            .when(!locked_permanent, |d| d.child(modal_btn(
                                "replace-caps-toggle-mode",
                                if keep_backup {
                                    "Switch to Permanent Delete"
                                } else {
                                    "Switch to Keep Backup"
                                },
                                false,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                        if m.keep_backup {
                                            m.keep_backup = false;
                                            m.permanent_delete = true;
                                            m.dont_ask_again = false;
                                        } else {
                                            m.keep_backup = true;
                                            m.permanent_delete = false;
                                        }
                                    }
                                    cx.notify();
                                }),
                            )))
                        })
                        .when(is_review_mode && permanent_delete && !keep_backup, |d| {
                            d.child(modal_btn(
                                "replace-review-keep-backup",
                                "Keep Backup Instead",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else { return; };
                                    this.execute_replace_original_for_job_with_review(
                                        &m.job_id, &m.src_name, m.dest_name, m.input_bytes, m.output_bytes,
                                        false, true, None, m.close_detail_on_confirm, cx,
                                    );
                                }),
                            ))
                        })
                        .child(if no_trash {
                            let btn_label = if keep_backup {
                                "Replace & Keep Backup"
                            } else {
                                "Replace & Delete Permanently"
                            };
                            let btn_bg = if keep_backup {
                                Palette::warn()
                            } else {
                                Palette::danger()
                            };
                            let btn_fg = if keep_backup {
                                gpui::rgb(0x141414)
                            } else {
                                gpui::rgb(0xffffff)
                            };
                            div()
                                .id("replace-caps-confirm")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(btn_bg)
                                .hover(|s| s.opacity(0.9))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(btn_fg)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else {
                                        return;
                                    };
                                    let use_perm = !m.keep_backup && m.permanent_delete;
                                    let use_backup = m.keep_backup || !use_perm;
                                    let scope = if use_perm && m.input_bytes > 0 && m.output_bytes > 0 {
                                        m.backup_scope_key.map(|key| crate::models::ReplaceBackupRequest {
                                            key, larger: m.output_bytes > m.input_bytes, remember: m.dont_ask_again,
                                            permanent_confirmation: if m.dont_ask_again {
                                                m.permanent_confirmation
                                            } else {
                                                Some(ReplacePermanentConfirmation::Once)
                                            },
                                        })
                                    } else { None };

                                    this.execute_replace_with_scoped_backup(
                                        &m.job_id,
                                        &m.src_name,
                                        m.dest_name,
                                        m.input_bytes,
                                        m.output_bytes,
                                        use_perm,
                                        use_backup,
                                        None,
                                        scope,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }))
                                .child(btn_label)
                                .into_any_element()
                        } else if is_review_mode {
                            let btn_bg = if permanent_delete && !keep_backup {
                                Palette::danger()
                            } else {
                                Palette::warn()
                            };
                            let btn_fg = if permanent_delete && !keep_backup {
                                gpui::rgb(0xffffff)
                            } else {
                                gpui::rgb(0x141414)
                            };
                            div()
                                .id("replace-review-confirm")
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
                                    this.execute_replace_with_scoped_backup(
                                        &m.job_id,
                                        &m.src_name,
                                        m.dest_name,
                                        m.input_bytes,
                                        m.output_bytes,
                                        m.permanent_delete,
                                        m.keep_backup,
                                        m.review_token,
                                        m.backup_scope_request,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }))
                                .child("Replace anyway")
                                .into_any_element()
                        } else if is_larger {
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
                                    if m.dont_ask_again && !effective_perm {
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
                                    if m.dont_ask_again && !effective_perm {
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
                                    if m.dont_ask_again && !effective_perm {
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

    fn job_display_label(&self, job_id: &str, action: BatchReviewAction) -> String {
        let pick_path = |src: &str, dest: &str, staged: Option<&str>| -> String {
            let p = match action {
                BatchReviewAction::DeleteOutputs { .. } => {
                    if !dest.is_empty() && dest != src {
                        dest
                    } else {
                        staged.filter(|s| !s.is_empty()).unwrap_or(src)
                    }
                }
                BatchReviewAction::RevertToOriginal | BatchReviewAction::TrashOriginals { .. } => {
                    src
                }
            };
            std::path::Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(job_id)
                .to_string()
        };
        if let Some(job) = self
            .transcode
            .detail_job_record
            .as_ref()
            .filter(|j| j.id == job_id)
        {
            return pick_path(
                &job.source_path,
                &job.destination_path,
                job.staged_path.as_deref(),
            );
        }
        let qid = self.active_queue_id();
        if let Some(job) = self
            .queue_ui
            .queued_jobs_cache
            .get(&qid)
            .and_then(|jobs| jobs.iter().find(|j| j.id == job_id))
        {
            return pick_path(
                &job.source_path,
                &job.destination_path,
                job.staged_path.as_deref(),
            );
        }
        if let Some(row) = self
            .active_rows()
            .and_then(|rows| rows.iter().find(|r| r.id == job_id))
        {
            return std::path::Path::new(&row.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(job_id)
                .to_string();
        }
        job_id.to_string()
    }

    pub(in crate::ui) fn run_batch_reviewable_op(
        &mut self,
        action: BatchReviewAction,
        job_ids: Vec<String>,
        close_batch_resolve: bool,
        close_detail_on_ok: bool,
        cx: &mut Context<Self>,
    ) {
        self.run_batch_reviewable_op_inner(
            action,
            job_ids,
            HashMap::new(),
            0,
            0,
            Vec::new(),
            close_batch_resolve,
            close_detail_on_ok,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn run_batch_reviewable_op_inner(
        &mut self,
        action: BatchReviewAction,
        job_ids: Vec<String>,
        tokens: HashMap<String, String>,
        prev_ok: usize,
        prev_total: usize,
        prev_other_errors: Vec<String>,
        close_batch_resolve: bool,
        close_detail_on_ok: bool,
        cx: &mut Context<Self>,
    ) {
        if job_ids.is_empty() || self.transcode.batch_review_in_flight {
            return;
        }
        self.transcode.batch_review_in_flight = true;
        if let Some(m) = self.transcode.batch_review_modal.as_mut() {
            m.busy = true;
        }
        self.release_inline_preview_handles();
        cx.notify();

        let backend = self.backend.clone();
        let ids_bg = job_ids.clone();
        let tokens_bg = tokens;
        let modal_id = self.palette.delete_output_modal.as_ref()
            .filter(|m| matches!(action, BatchReviewAction::DeleteOutputs { .. })
                && m.busy && !m.perm_and_remove && m.job_ids == job_ids)
            .map(|m| m.operation_id);
        let progress_id = modal_id.unwrap_or_else(uuid::Uuid::new_v4);
        let tx = (!matches!(action, BatchReviewAction::TrashOriginals { .. })).then(|| {
            if modal_id.is_none() {
                let label = if matches!(action, BatchReviewAction::RevertToOriginal) {
                    "Reverting to original"
                } else {
                    "Deleting encoded output"
                };
                self.transcode.file_verifications.insert(progress_id, (label.into(), None));
            }
            Self::watch_output_removal(progress_id, cx)
        });
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let verify = |p: &crate::queue_ops::OutputRemovalProgress| {
                        if let Some(tx) = &tx { let _ = tx.send(p.clone()); }
                    };
                    match action {
                        BatchReviewAction::DeleteOutputs { move_to_trash } => {
                            backend.delete_job_outputs_review(&ids_bg, move_to_trash, &tokens_bg, verify)
                        }
                        BatchReviewAction::RevertToOriginal => {
                            backend.revert_jobs_to_original_review(&ids_bg, &tokens_bg, verify)
                        }
                        BatchReviewAction::TrashOriginals {
                            allow_permanent_delete,
                        } => backend.trash_selected_originals_review(
                            &ids_bg,
                            allow_permanent_delete,
                            &tokens_bg,
                        ),
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.batch_review_in_flight = false;
                app.transcode.file_verifications.remove(&progress_id);
                if app.palette.delete_output_modal.as_ref().is_some_and(|m| Some(m.operation_id) == modal_id) {
                    app.palette.delete_output_modal = None;
                }
                if close_batch_resolve {
                    app.transcode.batch_resolve_confirm_perm_delete = false;
                    app.transcode.batch_resolve_open = false;
                }
                match res {
                    Ok(outcomes) => {
                        let (ok_now, reviewable, mut errs_now) =
                            partition_batch_review_outcomes(&outcomes, true);
                        let total_ok = prev_ok + ok_now;
                        let total_items = if prev_total > 0 {
                            prev_total
                        } else {
                            outcomes.len()
                        };
                        let mut all_errs = prev_other_errors;
                        all_errs.append(&mut errs_now);
                        if close_detail_on_ok
                            && ok_now > 0
                            && reviewable.is_empty()
                            && all_errs.is_empty()
                        {
                            app.transcode.detail_job_id = None;
                        }
                        if !reviewable.is_empty() {
                            let items: Vec<BatchReviewItem> = reviewable
                                .into_iter()
                                .map(|(jid, token, reason)| BatchReviewItem {
                                    label: app.job_display_label(&jid, action),
                                    job_id: jid,
                                    token,
                                    reason,
                                })
                                .collect();
                            app.transcode.batch_review_scroll_handle = ScrollHandle::new();
                            app.transcode.modal_scroll_focus_pending = true;
                            app.transcode.batch_review_modal = Some(BatchReviewModalState {
                                action,
                                items,
                                prev_ok: total_ok,
                                prev_total: total_items,
                                other_errors: all_errs,
                                busy: false,
                            });
                            if total_ok > 0 {
                                app.reload_active_queue_data(cx);
                            }
                        } else {
                            app.transcode.batch_review_modal = None;
                            if all_errs.is_empty() {
                                app.set_status(batch_review_success_msg(action, total_ok));
                            } else {
                                app.set_error(batch_review_partial_err_msg(
                                    action,
                                    total_ok,
                                    total_items,
                                    &all_errs[0],
                                ));
                            }
                            app.reload_active_queue_data(cx);
                        }
                    }
                    Err(err) => {
                        let clean = sanitize_review_error(&err);
                        if let Some(m) = app.transcode.batch_review_modal.as_mut() {
                            m.busy = false;
                            if !m.other_errors.iter().any(|e| e == &clean) {
                                m.other_errors.push(clean.clone());
                            }
                        }
                        app.set_error(clean);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_batch_review_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.transcode.batch_review_modal.clone() else {
            return div().into_any_element();
        };
        let count = state.items.len();
        let busy = state.busy || self.transcode.batch_review_in_flight;
        let is_permanent = matches!(
            state.action,
            BatchReviewAction::DeleteOutputs {
                move_to_trash: false
            }
        );
        let is_mixed_trash = matches!(
            state.action,
            BatchReviewAction::TrashOriginals {
                allow_permanent_delete: true
            }
        );
        let is_danger = is_permanent || is_mixed_trash;

        let title = match state.action {
            BatchReviewAction::DeleteOutputs { .. } => {
                if count == 1 {
                    "Review before deleting output?".to_string()
                } else {
                    format!("Review before deleting {count} outputs?")
                }
            }
            BatchReviewAction::RevertToOriginal => {
                if count == 1 {
                    "Review before reverting to original?".to_string()
                } else {
                    format!("Review before reverting {count} items?")
                }
            }
            BatchReviewAction::TrashOriginals { .. } => {
                if count == 1 {
                    "Review before removing original?".to_string()
                } else {
                    format!("Review before removing {count} originals?")
                }
            }
        };

        let consequence = match state.action {
            BatchReviewAction::DeleteOutputs {
                move_to_trash: true,
            } => "If you continue, only the failed output file(s) listed below will be moved to OS Trash (recoverable). Original source videos will not be modified.",
            BatchReviewAction::DeleteOutputs {
                move_to_trash: false,
            } => "If you continue, only the failed output file(s) listed below will be permanently deleted from disk (bypassing Trash). This cannot be undone. Original source videos will not be modified.",
            BatchReviewAction::RevertToOriginal => {
                "If you continue, only the failed item(s) listed below will have their encoded output removed and be reverted to their original source file."
            }
            BatchReviewAction::TrashOriginals {
                allow_permanent_delete: false,
            } => "If you continue, only the original source file(s) for the failed item(s) listed below will be moved to OS Trash (recoverable).",
            BatchReviewAction::TrashOriginals {
                allow_permanent_delete: true,
            } => "If you continue, only the original source file(s) for the failed item(s) listed below will be moved to OS Trash where supported, or permanently deleted where Trash is unavailable.",
        };

        let confirm_label = if busy {
            "Retrying…".to_string()
        } else {
            match state.action {
                BatchReviewAction::DeleteOutputs {
                    move_to_trash: true,
                } => format!("Move {count} to Trash Anyway"),
                BatchReviewAction::DeleteOutputs {
                    move_to_trash: false,
                } => format!("Delete {count} Permanently Anyway"),
                BatchReviewAction::RevertToOriginal => format!("Revert {count} Anyway"),
                BatchReviewAction::TrashOriginals {
                    allow_permanent_delete: false,
                } => format!("Trash {count} Original(s) Anyway"),
                BatchReviewAction::TrashOriginals {
                    allow_permanent_delete: true,
                } => format!("Remove {count} Original(s) Anyway"),
            }
        };

        let border_col = if is_danger {
            Palette::danger()
        } else {
            Palette::warn()
        };
        let btn_bg = if is_danger {
            Palette::danger()
        } else {
            Palette::warn()
        };
        let btn_fg = if is_danger {
            gpui::rgb(0xffffff)
        } else {
            gpui::rgb(0x141414)
        };

        let mut summary_parts = Vec::new();
        if state.prev_ok > 0 {
            summary_parts.push(format!(
                "{} already succeeded (will not be retried)",
                state.prev_ok
            ));
        }
        if !state.other_errors.is_empty() {
            summary_parts.push(format!(
                "{} failed and cannot be retried ({})",
                state.other_errors.len(),
                state.other_errors[0]
            ));
        }
        let summary_note = (!summary_parts.is_empty()).then(|| summary_parts.join(" · "));

        modal_backdrop(
            "batch-review-backdrop",
            cx.listener(|this, _, _, cx| {
                if !this.transcode.batch_review_in_flight {
                    this.transcode.batch_review_modal = None;
                    cx.notify();
                }
            }),
            div()
                .debug_selector(|| "review-confirm-panel".into())
                .w(relative(0.94))
                .max_w(px(520.0))
                .h(relative(0.94))
                .max_h(px(580.0))
                .min_h_0()
                .overflow_hidden()
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(border_col)
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(lucide_icon(IconName::TriangleAlert, 16.0, border_col))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(title),
                        ),
                )
                .child(modal_scroll_region(
                    &self.transcode.batch_review_scroll_handle,
                    div().id("batch-confirm-scroll").child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(consequence),
                            )
                            .when_some(summary_note, |d, note| {
                                d.child(
                                    div()
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(note),
                                )
                            })
                            .child(
                                div()
                                    .id("batch-review-list")
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .pr(px(4.0))
                                    .children(state.items.iter().enumerate().map(|(i, item)| {
                                        div()
                                            .id(SharedString::from(format!("batch-review-item-{i}")))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .bg(Palette::warn().opacity(0.10))
                                            .border_1()
                                            .border_color(Palette::warn().opacity(0.38))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(item.label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::warn())
                                                    .child(item.reason.clone()),
                                            )
                                    })),
                            )
                    ),
                ))
                .child(
                    div()
                        .debug_selector(|| "review-confirm-footer".into())
                        .flex_shrink_0()
                        .flex_wrap()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "batch-review-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if !this.transcode.batch_review_in_flight {
                                    this.transcode.batch_review_modal = None;
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(
                            div()
                                .id("batch-review-confirm")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(btn_bg)
                                .when(busy, |el| el.opacity(0.55).cursor_default())
                                .when(!busy, |el| el.hover(|s| s.opacity(0.9)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(btn_fg)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.transcode.batch_review_in_flight {
                                        return;
                                    }
                                    let Some(m) = this.transcode.batch_review_modal.clone() else {
                                        return;
                                    };
                                    let mut ids = Vec::with_capacity(m.items.len());
                                    let mut tokens = HashMap::with_capacity(m.items.len());
                                    for item in m.items {
                                        ids.push(item.job_id.clone());
                                        tokens.insert(item.job_id, item.token);
                                    }
                                    this.run_batch_reviewable_op_inner(
                                        m.action,
                                        ids,
                                        tokens,
                                        m.prev_ok,
                                        m.prev_total,
                                        m.other_errors,
                                        false,
                                        false,
                                        cx,
                                    );
                                }))
                                .child(confirm_label),
                        ),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse_replace_review_error, partition_batch_review_outcomes, sanitize_review_error,
    };

    #[test]
    fn parse_replace_review_error_validates_hex_token_and_reason() {
        assert_eq!(
            parse_replace_review_error("REPLACE_REVIEW:0a1bFF:File changed on disk"),
            Some(("0a1bFF".to_string(), "File changed on disk".to_string()))
        );
        assert_eq!(
            parse_replace_review_error("  REPLACE_REVIEW: deadbeef : Larger than source  "),
            Some(("deadbeef".to_string(), "Larger than source".to_string()))
        );
        assert_eq!(parse_replace_review_error("REPLACE_REVIEW:xyz:Bad"), None);
        assert_eq!(parse_replace_review_error("REPLACE_REVIEW::No token"), None);
        assert_eq!(parse_replace_review_error("REPLACE_REVIEW:abc123:"), None);
        assert_eq!(parse_replace_review_error("Permission denied"), None);
    }

    #[test]
    fn sanitize_review_error_never_leaks_tokens() {
        assert_eq!(
            sanitize_review_error("REPLACE_REVIEW:deadbeef:File locked"),
            "File locked"
        );
        assert_eq!(
            sanitize_review_error("REPLACE_REVIEW:deadbeef:"),
            "Operation requires review and could not be overridden."
        );
        assert_eq!(
            sanitize_review_error("REPLACE_REVIEW:not-valid"),
            "Operation requires review and could not be overridden."
        );
        assert_eq!(sanitize_review_error("IO failure: disk full"), "IO failure: disk full");
    }

    #[test]
    fn partition_batch_review_outcomes_separates_ok_review_and_sanitized_errors() {
        let outcomes: Vec<(String, Result<(), String>)> = vec![
            ("j1".to_string(), Ok(())),
            (
                "j2".to_string(),
                Err("REPLACE_REVIEW:aa11bb:Output is larger".to_string()),
            ),
            (
                "j3".to_string(),
                Err("REPLACE_REVIEW:bad_tok:Malformed token".to_string()),
            ),
            ("j4".to_string(), Err("I/O error: permission denied".to_string())),
        ];
        let (ok, review, errs) = partition_batch_review_outcomes(&outcomes, true);
        assert_eq!(ok, 1);
        assert_eq!(
            review,
            vec![("j2".to_string(), "aa11bb".to_string(), "Output is larger".to_string())]
        );
        assert_eq!(
            errs,
            vec![
                "Malformed token".to_string(),
                "I/O error: permission denied".to_string()
            ]
        );
        assert!(errs.iter().all(|e| !e.contains("bad_tok") && !e.contains("REPLACE_REVIEW:")));

        // Re-present new token when backend returns a fresh REPLACE_REVIEW after file change.
        let retry_outcomes: Vec<(String, Result<(), String>)> = vec![(
            "j2".to_string(),
            Err("REPLACE_REVIEW:cc22dd:File changed since review".to_string()),
        )];
        let (ok2, review2, errs2) = partition_batch_review_outcomes(&retry_outcomes, true);
        assert_eq!(ok2, 0);
        assert_eq!(
            review2,
            vec![(
                "j2".to_string(),
                "cc22dd".to_string(),
                "File changed since review".to_string()
            )]
        );
        assert!(errs2.is_empty());
    }
}
