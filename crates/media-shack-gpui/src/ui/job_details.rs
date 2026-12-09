use super::app_shell::{format_bytes_pub, format_duration_pub, MediaShackApp};
use crate::db::JobRowSummary;
use crate::models::{CleanupOutcome, JobRecord, JobStatus, TrackAction};
use crate::ui::components::{detail_pill_btn, lucide_icon};
use crate::ui::palette::PendingCleanupConsent;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;

fn storyboard_revision_key(job: &JobRecord) -> String {
    let fp = job.source_fingerprint.as_ref();
    format!("{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}", job.source_path, job.input_bytes, fp.map(|f| f.size_bytes).unwrap_or(0), fp.map(|f| f.mtime_ns).unwrap_or(0), fp.map(|f| f.head_hash.as_str()).unwrap_or(""))
}

impl MediaShackApp {
    pub(super) fn ensure_detail_job_loaded(&mut self, job_id: &str, cx: &mut Context<Self>) {
        if self.transcode.detail_job_id.as_deref() == Some(job_id) && self.transcode.detail_job_record.is_some() {
            return;
        }
        self.transcode.detail_job_id = Some(job_id.to_string());
        self.transcode.detail_job_record = self.backend.get_job(job_id).ok().flatten();
        if let Some(ref job) = self.transcode.detail_job_record {
            let sp = job.source_path.clone();
            let key = storyboard_revision_key(job);
            let dur = job
                .probe
                .as_ref()
                .and_then(|p| p.format.duration_secs)
                .unwrap_or(60.0);
            if !sp.starts_with("mock://")
                && self
                    .preview.storyboard_frames
                    .as_ref()
                    .map(|(p, _)| p != &key)
                    .unwrap_or(true)
            {
                self.load_storyboard_for_job(job_id, &sp, &key, dur, cx);
            }
        }
    }

    pub(super) fn load_storyboard_for_job(
        &mut self,
        job_id: &str,
        source_path: &str,
        revision_key: &str,
        duration_secs: f64,
        cx: &mut Context<Self>,
    ) {
        let sp = source_path.to_string();
        let key = revision_key.to_string();
        let jid = job_id.to_string();
        self.preview.storyboard_loading = true;
        self.preview.storyboard_error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let sp_bg = sp.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend.extract_storyboard_frames(&sp_bg, duration_secs) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let still_current = app.transcode.detail_job_id.as_deref() == Some(jid.as_str())
                    && app.transcode.detail_job_record.as_ref().map(storyboard_revision_key).as_deref() == Some(key.as_str());
                if !still_current { return; }
                app.preview.storyboard_loading = false;
                match res {
                    Ok(frames) => {
                        app.preview.storyboard_frames = Some((key, frames));
                        app.preview.storyboard_error = None;
                    }
                    Err(err) => app.preview.storyboard_error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn run_enqueue_with_consent(
        &mut self,
        queue_id: &str,
        job_ids: &[String],
        consent_confirmed: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        match self
            .backend
            .enqueue_jobs(queue_id, job_ids, consent_confirmed)
        {
            Ok(resp) => {
                if resp.requires_cleanup_consent {
                    self.transcode.pending_cleanup_consent = Some(PendingCleanupConsent {
                        response: resp,
                        queue_id: Some(queue_id.to_string()),
                        job_ids: job_ids.to_vec(),
                    });
                } else {
                    self.set_status(format!(
                        "Queued {} job(s) and started encoding.",
                        job_ids.len()
                    ));
                    self.reload_meta_only(cx);
                    self.ensure_tab_rows_loaded(queue_id, true, cx);
                }
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    pub(super) fn run_start_queue_with_consent(
        &mut self,
        queue_id: &str,
        consent_confirmed: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        match self.backend.start_queue(queue_id, consent_confirmed) {
            Ok(resp) => {
                if resp.requires_cleanup_consent {
                    self.transcode.pending_cleanup_consent = Some(PendingCleanupConsent {
                        response: resp,
                        queue_id: Some(queue_id.to_string()),
                        job_ids: Vec::new(),
                    });
                } else {
                    self.reload_meta_only(cx);
                }
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    pub(super) fn run_start_all_ready_queues(
        &mut self,
        consent_confirmed: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        match self.backend.start_all_ready_queues(consent_confirmed) {
            Ok(resp) => {
                if resp.requires_cleanup_consent {
                    self.transcode.pending_cleanup_consent = Some(PendingCleanupConsent {
                        response: resp,
                        queue_id: None,
                        job_ids: Vec::new(),
                    });
                } else {
                    self.set_status("Started all ready encode queues.");
                    self.reload_meta_only(cx);
                }
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    pub(super) fn run_active_preflight_check(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else {
            return;
        };
        let tmpl = self.transcode.output_tmpl_input.read(cx).value().trim().to_string();
        let rx_f = self.transcode.regex_find_input.read(cx).value().trim().to_string();
        let rx_r = self.transcode.regex_replace_input.read(cx).value().to_string();
        let mut cfg = tab.output_config.clone();
        cfg.path_template = if tmpl.is_empty() { None } else { Some(tmpl) };
        cfg.regex_find = if rx_f.is_empty() { None } else { Some(rx_f) };
        cfg.regex_replace = if rx_r.is_empty() { None } else { Some(rx_r) };
        match self
            .backend
            .check_queue_preflight(&tab.id, Some(cfg), tab.destination_root.clone())
        {
            Ok(report) => {
                if report.ok {
                    self.set_status(format!(
                        "Preflight passed ({} preview item(s), {} warning(s)).",
                        report.previews.len(),
                        report.warnings.len()
                    ));
                } else {
                    self.set_error(
                        report
                            .blocking_errors
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "Preflight check failed.".to_string()),
                    );
                }
                self.transcode.preflight_report = Some(report);
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    pub(super) fn render_job_record_detail_sections(
        &self,
        row: &JobRowSummary,
        full_job: Option<&JobRecord>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut cards: Vec<AnyElement> = Vec::new();
        let job_id = row.id.clone();
        let source_path = row.source_path.clone();
        let dur_secs = row.duration_secs.unwrap_or(60.0);

        // 1. Job Actions Card (Edit, Enqueue/Dequeue/Retry, Staged Publish / Replace / Revert, Sample & Compare)
        let is_editable = full_job
            .map(|j| j.status.is_pending_editable())
            .unwrap_or(matches!(
                row.status,
                JobStatus::Listed
                    | JobStatus::Ready
                    | JobStatus::Queued
                    | JobStatus::NeedsAttention
                    | JobStatus::Failed
                    | JobStatus::Canceled
                    | JobStatus::Interrupted
            ));
        let has_staged = full_job.and_then(|j| j.staged_path.as_ref()).is_some();
        let is_completed = row.status == JobStatus::Completed;
        let can_replace = is_completed
            && full_job
                .map(|j| {
                    j.source_path != j.destination_path
                        && std::path::Path::new(&j.source_path).is_file()
                })
                .unwrap_or(false);
        let can_revert = is_completed
            && full_job
                .map(|j| {
                    j.cleanup_outcome != CleanupOutcome::Trashed
                        && j.source_path != j.destination_path
                        && std::path::Path::new(&j.source_path).is_file()
                })
                .unwrap_or(false);
        let orig_replaced = full_job.is_some_and(|j| {
            j.status == JobStatus::Completed
                && (j.cleanup_outcome == CleanupOutcome::Trashed
                    || j.destination_path == j.source_path)
        });
        let can_reveal_original =
            !source_path.is_empty() && !source_path.starts_with("mock://") && !orig_replaced;
        let output_reveal_path: Option<String> = full_job.and_then(|j| {
            if j.status == JobStatus::Completed && !j.destination_path.is_empty() {
                Some(j.destination_path.clone())
            } else {
                j.staged_path.clone().filter(|p| !p.is_empty())
            }
        });

        cards.push(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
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
                                .child("Job Actions & Verification"),
                        )
                        .when_some(full_job.and_then(|j| j.encode_elapsed_secs), |d, secs| {
                            d.child(
                                div()
                                    .text_color(Palette::muted())
                                    .child(format!("Encoded in {secs:.1}s")),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(5.0))
                        .when(row.status == JobStatus::Listed, |d| {
                            let jid = job_id.clone();
                            let qid = self.active_queue_id();
                            d.child(detail_pill_btn(
                                "jd-enqueue",
                                IconName::Play,
                                "Enqueue & Start",
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    this.run_enqueue_with_consent(
                                        &qid,
                                        std::slice::from_ref(&jid),
                                        None,
                                        cx,
                                    );
                                }),
                            ))
                        })
                        .when(!matches!(row.status, JobStatus::Listed), |d| {
                            let jid = job_id.clone();
                            let qid = self.active_queue_id();
                            d.child(detail_pill_btn(
                                "jd-requeue",
                                IconName::Copy,
                                "Re-queue Copy",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.run_enqueue_with_consent(
                                        &qid,
                                        std::slice::from_ref(&jid),
                                        None,
                                        cx,
                                    );
                                }),
                            ))
                        })
                        .when(
                            matches!(row.status, JobStatus::Ready | JobStatus::Queued),
                            |d| {
                                let jid = job_id.clone();
                                d.child(detail_pill_btn(
                                    "jd-dequeue",
                                    IconName::RotateCcw,
                                    "Dequeue",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let _ =
                                            this.backend.dequeue_jobs(std::slice::from_ref(&jid));
                                        this.transcode.detail_job_id = None;
                                        this.reload_meta_only(cx);
                                        let qid = this.active_queue_id();
                                        this.ensure_tab_rows_loaded(&qid, true, cx);
                                    }),
                                ))
                            },
                        )
                        .when(
                            matches!(
                                row.status,
                                JobStatus::Failed
                                    | JobStatus::Interrupted
                                    | JobStatus::Canceled
                                    | JobStatus::NeedsAttention
                            ),
                            |d| {
                                let jid = job_id.clone();
                                d.child(detail_pill_btn(
                                    "jd-retry",
                                    IconName::RefreshCw,
                                    "Retry Job",
                                    true,
                                    cx.listener(move |this, _, _, cx| {
                                        match this.backend.retry_jobs(std::slice::from_ref(&jid)) {
                                            Ok(n) => {
                                                this.transcode.detail_job_id = None;
                                                this.set_status(format!("Retried {n} job(s)."));
                                                this.reload_meta_only(cx);
                                            }
                                            Err(err) => this.set_error(err),
                                        }
                                        cx.notify();
                                    }),
                                ))
                            },
                        )
                        .when(
                            row.status == JobStatus::Failed
                                && !full_job.is_some_and(|j| j.recipe.tolerant_decode),
                            |d| {
                                let jid = job_id.clone();
                                d.child(detail_pill_btn(
                                    "jd-retry-tolerant",
                                    IconName::RefreshCw,
                                    "Retry Tolerant",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        match this
                                            .backend
                                            .retry_jobs_tolerant(std::slice::from_ref(&jid))
                                        {
                                            Ok(n) => {
                                                this.transcode.detail_job_id = None;
                                                this.set_status(format!(
                                                    "Retrying {n} job(s) with tolerant decode."
                                                ));
                                                this.reload_meta_only(cx);
                                            }
                                            Err(err) => this.set_error(err),
                                        }
                                        cx.notify();
                                    }),
                                ))
                            },
                        )
                        .when(is_editable, |d| {
                            let full_opt = full_job.cloned();
                            let jid = job_id.clone();
                            d.child(detail_pill_btn(
                                "jd-edit-job",
                                IconName::Pencil,
                                "Edit Recipe / Dest",
                                false,
                                cx.listener(move |this, _, window, cx| {
                                    let job = full_opt
                                        .clone()
                                        .or_else(|| this.backend.get_job(&jid).ok().flatten());
                                    if let Some(j) = job {
                                        this.transcode.job_edit_id = Some(j.id.clone());
                                        this.transcode.job_edit_recipe = j.recipe.clone();
                                        this.transcode.job_edit_dest_input.update(cx, |s, cx| {
                                            s.set_value(j.destination_path.clone(), window, cx);
                                        });
                                        cx.notify();
                                    }
                                }),
                            ))
                        })
                        .when(!source_path.starts_with("mock://"), |d| {
                            let jid_s = job_id.clone();
                            let jid_c = job_id.clone();
                            let sp_rev = source_path.clone();
                            let out_rev = output_reveal_path.clone();
                            let jid_pr = job_id.clone();
                            d.child(detail_pill_btn(
                                "jd-sample",
                                IconName::Sparkles,
                                "15s Sample",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    match this.backend.request_sample_preview(&jid_s, Some(0.0)) {
                                        Ok(st) => {
                                            this.preview.compare_state.sample_state = Some(st);
                                            this.preview.preview_compare_open = true;
                                            this.start_sample_poll_timer(&jid_s, cx);
                                        }
                                        Err(err) => this.set_error(err),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(detail_pill_btn(
                                "jd-compare",
                                IconName::Columns2,
                                "Live Delta Window",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_preview_compare_for_job(&jid_c, cx);
                                }),
                            ))
                            .when(can_reveal_original, |d2| {
                                d2.child(detail_pill_btn(
                                    "jd-reveal-original",
                                    IconName::FolderOpen,
                                    "Reveal Original",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Err(err) = this.backend.reveal_output(&sp_rev) {
                                            this.set_error(err);
                                        }
                                        cx.notify();
                                    }),
                                ))
                            })
                            .when_some(out_rev, |d2, out_path| {
                                d2.child(detail_pill_btn(
                                    "jd-reveal-output",
                                    IconName::ExternalLink,
                                    "Reveal Output",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Err(err) = this.backend.reveal_output(&out_path) {
                                            this.set_error(err);
                                        }
                                        cx.notify();
                                    }),
                                ))
                            })
                            .child(detail_pill_btn(
                                "jd-reprobe",
                                IconName::RotateCcw,
                                "Reload Probe",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    match this.backend.reload_ffprobe_for_job(&jid_pr) {
                                        Ok(()) => {
                                            this.transcode.detail_job_id = None;
                                            this.ensure_detail_job_loaded(&jid_pr, cx);
                                            this.set_status("Reloaded ffprobe metadata.");
                                        }
                                        Err(err) => this.set_error(err),
                                    }
                                    cx.notify();
                                }),
                            ))
                        })
                        .when(has_staged, |d| {
                            let jid_pub = job_id.clone();
                            let jid_rep = job_id.clone();
                            let jid_kb = job_id.clone();
                            let jid_ds = job_id.clone();
                            d.child(detail_pill_btn(
                                "jd-pub",
                                IconName::FileCheck,
                                "Publish Staged",
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    match this.backend.resolve_staged_publish(
                                        &jid_pub,
                                        "publish_no_replace",
                                        None,
                                        false,
                                    ) {
                                        Ok(_) => {
                                            this.transcode.detail_job_id = None;
                                            this.set_status("Published staged output.");
                                            this.reload_meta_only(cx);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(detail_pill_btn(
                                "jd-ft-rep",
                                IconName::ShieldCheck,
                                "Fault-Tolerant Replace",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.release_inline_preview_handles();
                                    match this.backend.resolve_staged_publish(
                                        &jid_rep,
                                        "fault_tolerant_replace",
                                        None,
                                        false,
                                    ) {
                                        Ok(_) => {
                                            this.transcode.detail_job_id = None;
                                            this.set_status(
                                                "Replaced original via fault-tolerant staging.",
                                            );
                                            this.reload_meta_only(cx);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(detail_pill_btn(
                                "jd-keep-both",
                                IconName::Layers,
                                "Keep Both",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    match this.backend.resolve_staged_publish(
                                        &jid_kb,
                                        "keep_both",
                                        None,
                                        false,
                                    ) {
                                        Ok(_) => {
                                            this.transcode.detail_job_id = None;
                                            this.set_status(
                                                "Published encoded copy alongside original.",
                                            );
                                            this.reload_meta_only(cx);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(detail_pill_btn(
                                "jd-discard-staged",
                                IconName::Trash,
                                "Discard Staged",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    match this.backend.resolve_staged_publish(
                                        &jid_ds,
                                        "discard_staged",
                                        None,
                                        false,
                                    ) {
                                        Ok(_) => {
                                            this.transcode.detail_job_id = None;
                                            this.set_status("Discarded staged output.");
                                            this.reload_meta_only(cx);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                        })
                        .when(is_completed, |d| {
                            if can_replace {
                                let jid = job_id.clone();
                                let src_name = full_job
                                    .and_then(|j| {
                                        std::path::Path::new(&j.source_path)
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                    })
                                    .unwrap_or(&row.source_rel_path)
                                    .to_string();
                                let dest_name = full_job
                                    .and_then(|j| {
                                        std::path::Path::new(&j.destination_path)
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                    })
                                    .unwrap_or("encoded output")
                                    .to_string();
                                let in_bytes =
                                    full_job.map(|j| j.input_bytes).unwrap_or(row.input_bytes);
                                let out_bytes = full_job
                                    .and_then(|j| j.output_bytes.or(j.staged_bytes))
                                    .unwrap_or(0);
                                let is_larger =
                                    out_bytes > 0 && in_bytes > 0 && out_bytes > in_bytes;
                                if is_larger {
                                    d.child(
                                        div()
                                            .id("jd-replace-orig")
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .px(px(9.0))
                                            .py(px(4.5))
                                            .rounded(px(6.0))
                                            .bg(Palette::warn().opacity(0.14))
                                            .border_1()
                                            .border_color(Palette::warn().opacity(0.50))
                                            .hover(|s| s.bg(Palette::warn().opacity(0.24)))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::warn())
                                            .child(lucide_icon(
                                                IconName::TriangleAlert,
                                                12.0,
                                                Palette::warn(),
                                            ))
                                            .child("Replace Original")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.request_replace_original_for_job(
                                                    jid.clone(),
                                                    src_name.clone(),
                                                    dest_name.clone(),
                                                    in_bytes,
                                                    out_bytes,
                                                    true,
                                                    cx,
                                                );
                                            })),
                                    )
                                } else {
                                    d.child(detail_pill_btn(
                                        "jd-replace-orig",
                                        IconName::ShieldCheck,
                                        "Replace Original",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.request_replace_original_for_job(
                                                jid.clone(),
                                                src_name.clone(),
                                                dest_name.clone(),
                                                in_bytes,
                                                out_bytes,
                                                true,
                                                cx,
                                            );
                                        }),
                                    ))
                                }
                            } else {
                                d.child(
                                    div()
                                        .id("jd-replace-orig-done")
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .px(px(9.0))
                                        .py(px(4.5))
                                        .rounded(px(6.0))
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .opacity(0.58)
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(lucide_icon(
                                            IconName::ShieldCheck,
                                            12.0,
                                            Palette::muted(),
                                        ))
                                        .child("Replaced"),
                                )
                            }
                        })
                        .when(can_revert, |d| {
                            let jid = job_id.clone();
                            d.child(detail_pill_btn(
                                "jd-revert-orig",
                                IconName::Undo2,
                                "Revert to Original",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.release_inline_preview_handles();
                                    match this
                                        .backend
                                        .revert_jobs_to_original(std::slice::from_ref(&jid))
                                    {
                                        Ok(res) => {
                                            let msg = res
                                                .first()
                                                .and_then(|(_, r)| r.as_ref().err())
                                                .cloned();
                                            if let Some(err) = msg {
                                                this.set_error(err);
                                            } else {
                                                this.transcode.detail_job_id = None;
                                                this.set_status(
                                                    "Reverted job to original source file.",
                                                );
                                                this.reload_meta_only(cx);
                                            }
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                        }),
                )
                .when_some(full_job, |d, j| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .child(
                                div()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(format!("Dest: {}", j.destination_path)),
                            )
                            .when_some(j.output_bytes, |d2, ob| {
                                d2.child(div().text_color(Palette::ok()).child(format!(
                                    "Output: {} ({} → {})",
                                    format_bytes_pub(ob),
                                    format_bytes_pub(j.input_bytes),
                                    if j.input_bytes > 0 {
                                        format!(
                                            "{:.1}% saved",
                                            (1.0 - (ob as f64 / j.input_bytes as f64)) * 100.0
                                        )
                                    } else {
                                        "—".to_string()
                                    }
                                )))
                            }),
                    )
                })
                .into_any_element(),
        );

        // 2. Real 6-Frame Storyboard Card
        let story_key = full_job.map(storyboard_revision_key).unwrap_or_else(|| source_path.clone());
        let cached_frames = self
            .preview.storyboard_frames
            .as_ref()
            .filter(|(p, _)| p == &story_key)
            .map(|(_, f)| f.clone());
        cards.push(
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
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(lucide_icon(IconName::Film, 12.5, Palette::accent_text()))
                                .child("6-Frame Storyboard Inspection"),
                        )
                        .when(self.preview.storyboard_loading, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Extracting…"),
                            )
                        })
                        .when_some(self.preview.storyboard_error.clone(), |d, err| {
                            let jid = job_id.clone();
                            let source = source_path.clone();
                            let key = story_key.clone();
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_xs()
                                    .text_color(Palette::danger())
                                    .child(err)
                                    .child(detail_pill_btn(
                                        "jd-storyboard-retry",
                                        IconName::RotateCcw,
                                        "Retry Frames",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.load_storyboard_for_job(&jid, &source, &key, dur_secs, cx);
                                        }),
                                    )),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children((0..6usize).map(|i| {
                            let ts = dur_secs * ((i as f64) + 0.5) / 6.0;
                            let thumb: Option<(f64, PathBuf)> = cached_frames
                                .as_ref()
                                .and_then(|v| v.get(i).filter(|(_, p)| p.is_file()).cloned());
                            let seek_t = thumb.as_ref().map(|(t, _)| *t).unwrap_or(ts);
                            let path_opt = thumb.map(|(_, p)| p);
                            div()
                                .id(SharedString::from(format!("sb-thumb-{i}")))
                                .relative()
                                .w(px(90.0))
                                .h(px(54.0))
                                .rounded(px(6.0))
                                .bg(Palette::tab_strip())
                                .border_1()
                                .border_color(Palette::border())
                                .overflow_hidden()
                                .cursor_pointer()
                                .on_click(cx.listener({
                                    let jid_sb = job_id.clone();
                                    let sp_sb = source_path.clone();
                                    move |this, _, _, cx| {
                                        this.seek_inline_preview(
                                            jid_sb.clone(),
                                            sp_sb.clone(),
                                            seek_t,
                                            dur_secs,
                                            cx,
                                        );
                                    }
                                }))
                                .when_some(path_opt.as_ref(), |d, p| {
                                    d.child(
                                        img(p.clone())
                                            .w_full()
                                            .h_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(2.0))
                                        .right(px(4.0))
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(rgba(0x000000AA))
                                        .text_size(px(9.5))
                                        .text_color(rgb(0xF4F4F5))
                                        .child(format_duration_pub(Some(seek_t))),
                                )
                        })),
                )
                .into_any_element(),
        );

        // 3. Stream Track Plan, Issues & Printable FFmpeg Command
        if let Some(plan) = full_job.and_then(|j| j.plan.as_ref()) {
            let cmd_text = plan.printable_command.clone();
            cards.push(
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
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(
                                        IconName::Layers,
                                        12.5,
                                        Palette::accent_text(),
                                    ))
                                    .child(format!("Stream Plan ({})", plan.muxer)),
                            )
                            .child(
                                div()
                                    .id("jd-copy-cmd")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            cmd_text.clone(),
                                        ));
                                        this.set_status("Copied FFmpeg command to clipboard.");
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::Copy,
                                        10.5,
                                        Palette::accent_text(),
                                    ))
                                    .child("Copy Command"),
                            ),
                    )
                    .children(plan.tracks.iter().map(|tr| {
                        let (act_lbl, act_bg, act_fg) = match tr.action {
                            TrackAction::EncodeVideo => {
                                ("Encode", Palette::accent_soft(), Palette::accent_text())
                            }
                            TrackAction::Copy => ("Copy", Palette::ok_soft(), Palette::ok()),
                            TrackAction::TranscodeAudioAac => {
                                ("AAC Fallback", Palette::warn_soft(), Palette::warn())
                            }
                            TrackAction::ConvertSubMovText => {
                                ("mov_text", Palette::warn_soft(), Palette::warn())
                            }
                            TrackAction::Omit => {
                                ("Drop", Palette::danger_soft(), Palette::danger())
                            }
                        };
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(Palette::canvas())
                            .text_xs()
                            .child(div().text_color(Palette::text()).child(format!(
                                        "#{} {} ({}){}",
                                        tr.stream_index,
                                        tr.codec_type,
                                        tr.codec_name,
                                        tr.language
                                            .as_deref()
                                            .map(|l| format!(" · {l}"))
                                            .unwrap_or_default()
                                    )))
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(act_bg)
                                    .text_color(act_fg)
                                    .child(act_lbl),
                            )
                    }))
                    .children(plan.issues.iter().map(|iss| {
                        div()
                            .p(px(7.0))
                            .rounded(px(6.0))
                            .bg(Palette::warn_soft())
                            .border_1()
                            .border_color(Palette::warn())
                            .text_xs()
                            .text_color(Palette::warn())
                            .child(format!("{} — {}", iss.summary, iss.details))
                    }))
                    .child(
                        div()
                            .p(px(8.0))
                            .rounded(px(6.0))
                            .bg(Palette::canvas())
                            .border_1()
                            .border_color(Palette::border())
                            .text_size(px(10.5))
                            .text_color(Palette::muted())
                            .child(plan.printable_command.clone()),
                    )
                    .into_any_element(),
            );
        }

        // 4. Error, Status Reason & Diagnostics Log Card (when present)
        if let Some(j) = full_job {
            if j.error_message.is_some() || j.status_reason.is_some() || j.diagnostics.is_some() {
                let is_failure = matches!(j.status, JobStatus::Failed | JobStatus::NeedsAttention);
                let accent_col = if is_failure {
                    Palette::danger()
                } else {
                    Palette::warn()
                };
                let log_copy = j
                    .diagnostics
                    .clone()
                    .or_else(|| j.error_message.clone())
                    .or_else(|| j.status_reason.clone())
                    .unwrap_or_default();
                let log_preview: String = log_copy.chars().take(700).collect();
                let reason_text = j.error_message.clone().or_else(|| j.status_reason.clone());
                cards.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(accent_col)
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
                                        .gap(px(6.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(accent_col)
                                        .child(lucide_icon(IconName::Terminal, 12.5, accent_col))
                                        .child(format!(
                                            "{}{}",
                                            if is_failure {
                                                "Diagnostics"
                                            } else {
                                                "Status & Diagnostics"
                                            },
                                            j.error_stage
                                                .as_deref()
                                                .map(|s| format!(" ({s})"))
                                                .unwrap_or_default()
                                        )),
                                )
                                .child(
                                    div()
                                        .id("jd-copy-log")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_color(Palette::text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                log_copy.clone(),
                                            ));
                                            this.set_status(
                                                "Copied job diagnostics log to clipboard.",
                                            );
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(IconName::Copy, 10.5, Palette::muted()))
                                        .child("Copy Log"),
                                ),
                        )
                        .when_some(reason_text, |d, msg| {
                            d.child(div().text_xs().text_color(Palette::text()).child(msg))
                        })
                        .when(!log_preview.is_empty(), |d| {
                            d.child(
                                div()
                                    .p(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(Palette::canvas())
                                    .text_size(px(10.0))
                                    .text_color(Palette::muted())
                                    .child(log_preview),
                            )
                        })
                        .into_any_element(),
                );
            }
        }

        cards
    }
}
