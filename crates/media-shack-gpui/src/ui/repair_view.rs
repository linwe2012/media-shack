use super::app_shell::{format_bytes_pub, MediaShackApp};
use crate::db::JobRowSummary;
use crate::integrity::IntegrityCheckRecord;
use crate::models::{QueueTab, TabRepairItemState};
use crate::ui::components::{lucide_icon, modal_btn, modal_btn_when, review::review_page, toggle_chip};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct RepairUiState {
    pub items: HashMap<String, TabRepairItemState>,
    pub busy_job_id: Option<String>,
    pub batch_queue: Option<String>,
    pub batch_done: usize,
    pub batch_total: usize,
    pub stop_after_file: bool,
    pub diagnosis_pages: HashMap<(String, &'static str), usize>,
    pub integrity_history: Vec<IntegrityCheckRecord>,
    pub standalone_path: Option<String>,
    pub standalone_diagnosis: Option<media_shack_core::recovery::DiagnosisReport>,
    pub standalone_report: Option<media_shack_core::recovery::RecoveryReport>,
    pub copied_summary_key: Option<String>,
}

impl MediaShackApp {
    pub(super) fn refresh_repair_ui_state(&mut self) {
        self.repair_ui.items = self.backend.get_tab_repair_items();
        if let Ok(hist) = self.backend.list_integrity_history(50) {
            self.repair_ui.integrity_history = hist;
        }
    }

    pub(super) fn render_repair_setup_real(
        &self,
        el: Stateful<Div>,
        active_tab: Option<QueueTab>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(tab) = active_tab else {
            return el;
        };
        let tab_meta = self
            .meta
            .as_ref()
            .and_then(|m| m.tab_meta.get(&tab.id))
            .cloned()
            .unwrap_or_default();
        let qid = tab.id.clone();
        let qid_refs = qid.clone();
        let qid_clr_refs = qid.clone();
        let qid_vo = qid.clone();
        let qid_ds = qid.clone();
        let qid_tdec = qid.clone();
        let qid_tinc = qid.clone();
        let qid_run_batch = qid.clone();
        let refs_clone = tab_meta.repair_refs.clone();
        let sel_ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let sel_count = sel_ids.len();
        let busy = self.repair_ui.busy_job_id.is_some();
        let busy_reason = busy.then_some("Wait for the current diagnosis or repair.");
        let running_here = self.repair_ui.batch_queue.as_deref() == Some(qid.as_str());

        el.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface_elevated())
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
                                .child(lucide_icon(IconName::Wrench, 12.5, Palette::accent_text()))
                                .child("Recovery Options & Reference Clips"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(format!("{} ref(s)", refs_clone.len())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(modal_btn(
                            "rep-add-ref",
                            "+ Reference Clip…",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if this.block_test_file_access(cx) {
                                    return;
                                }
                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: true,
                                    prompt: Some("Select Healthy Reference Camera Clip(s)".into()),
                                });
                                let q = qid_refs.clone();
                                let cur_meta = tab_meta.clone();
                                cx.spawn(async move |this, cx| {
                                    let Ok(Ok(Some(paths))) = rx.await else {
                                        return;
                                    };
                                    let _ = this.update(cx, |app, cx| {
                                        let mut next_refs = cur_meta.repair_refs.clone();
                                        for p in paths {
                                            let s = p.to_string_lossy().to_string();
                                            if !next_refs.contains(&s) {
                                                next_refs.push(s);
                                            }
                                        }
                                        if app
                                            .backend
                                            .update_repair_tab_meta(
                                                &q,
                                                next_refs,
                                                cur_meta.repair_video_only,
                                                cur_meta.repair_deep_scan,
                                                cur_meta.repair_timeout_secs,
                                            )
                                            .is_ok()
                                        {
                                            app.reload_meta_only(cx);
                                        }
                                    });
                                })
                                .detach();
                            }),
                        ))
                        .when(!refs_clone.is_empty(), |d| {
                            let m_clr = self
                                .meta
                                .as_ref()
                                .and_then(|m| m.tab_meta.get(&qid_clr_refs))
                                .cloned()
                                .unwrap_or_default();
                            d.child(modal_btn(
                                "rep-clr-ref",
                                "Clear",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    match this.backend.update_repair_tab_meta(
                                        &qid_clr_refs,
                                        Vec::new(),
                                        m_clr.repair_video_only,
                                        m_clr.repair_deep_scan,
                                        m_clr.repair_timeout_secs,
                                    ) {
                                        Ok(()) => this.reload_meta_only(cx),
                                        Err(e) => {
                                            this.set_error(format!("Failed to clear repair references: {e}"));
                                            cx.notify();
                                        }
                                    }
                                }),
                            ))
                        }),
                )
                .children(refs_clone.iter().enumerate().map(|(i, rpath)| {
                    div()
                        .id(SharedString::from(format!("rep-ref-{i}")))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(Palette::canvas())
                        .text_xs()
                        .text_color(Palette::muted())
                        .truncate()
                        .child(rpath.clone())
                }))
                .child({
                    let m_vo = self
                        .meta
                        .as_ref()
                        .and_then(|m| m.tab_meta.get(&qid_vo))
                        .cloned()
                        .unwrap_or_default();
                    let m_ds = m_vo.clone();
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(5.0))
                        .child(toggle_chip(
                            "rep-opt-vo",
                            "Video Only",
                            m_vo.repair_video_only,
                            cx.listener(move |this, _, _, cx| {
                                match this.backend.update_repair_tab_meta(
                                    &qid_vo,
                                    m_vo.repair_refs.clone(),
                                    !m_vo.repair_video_only,
                                    m_vo.repair_deep_scan,
                                    m_vo.repair_timeout_secs,
                                ) {
                                    Ok(()) => this.reload_meta_only(cx),
                                    Err(e) => {
                                        this.set_error(format!("Failed to save Video Only setting: {e}"));
                                        cx.notify();
                                    }
                                }
                            }),
                        ))
                        .child(toggle_chip(
                            "rep-opt-ds",
                            "Deep Bitstream Scan",
                            m_ds.repair_deep_scan,
                            cx.listener(move |this, _, _, cx| {
                                match this.backend.update_repair_tab_meta(
                                    &qid_ds,
                                    m_ds.repair_refs.clone(),
                                    m_ds.repair_video_only,
                                    !m_ds.repair_deep_scan,
                                    m_ds.repair_timeout_secs,
                                ) {
                                    Ok(()) => this.reload_meta_only(cx),
                                    Err(e) => {
                                        this.set_error(format!("Failed to save Deep Bitstream Scan setting: {e}"));
                                        cx.notify();
                                    }
                                }
                            }),
                        ))
                })
                .child({
                    let m_td = self
                        .meta
                        .as_ref()
                        .and_then(|m| m.tab_meta.get(&qid_tdec))
                        .cloned()
                        .unwrap_or_default();
                    let m_ti = m_td.clone();
                    let tsecs = m_td.repair_timeout_secs.max(30);
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .text_color(Palette::muted())
                                .child(format!("Timeout: {tsecs}s")),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(4.0))
                                .child(modal_btn(
                                    "rep-t-dec",
                                    "−30s",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        match this.backend.update_repair_tab_meta(
                                            &qid_tdec,
                                            m_td.repair_refs.clone(),
                                            m_td.repair_video_only,
                                            m_td.repair_deep_scan,
                                            tsecs.saturating_sub(30).max(30),
                                        ) {
                                            Ok(()) => this.reload_meta_only(cx),
                                            Err(e) => {
                                                this.set_error(format!("Failed to save repair timeout: {e}"));
                                                cx.notify();
                                            }
                                        }
                                    }),
                                ))
                                .child(modal_btn(
                                    "rep-t-inc",
                                    "+30s",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        match this.backend.update_repair_tab_meta(
                                            &qid_tinc,
                                            m_ti.repair_refs.clone(),
                                            m_ti.repair_video_only,
                                            m_ti.repair_deep_scan,
                                            tsecs.saturating_add(30).min(3600),
                                        ) {
                                            Ok(()) => this.reload_meta_only(cx),
                                            Err(e) => {
                                                this.set_error(format!("Failed to save repair timeout: {e}"));
                                                cx.notify();
                                            }
                                        }
                                    }),
                                )),
                        )
                })
                .child(modal_btn_when(
                    "rep-run-sel",
                    if running_here {
                        format!("Recovering {} of {}", self.repair_ui.batch_done + 1, self.repair_ui.batch_total)
                    } else {
                        "Recover Checked Clips".to_string()
                    },
                    true,
                    busy_reason.or((sel_count == 0).then_some("Check one or more clips to recover.")),
                    cx.listener(move |this, _, _, cx| {
                        if this.repair_ui.busy_job_id.is_some() || sel_ids.is_empty() {
                            return;
                        }
                        if this.active_queue_id() != qid_run_batch {
                            this.set_error("That selection belongs to a different tab.");
                            return;
                        }
                        let ids = sel_ids.clone();
                        let q = qid_run_batch.clone();
                        let total = ids.len();
                        this.repair_ui.busy_job_id = ids.first().cloned();
                        this.repair_ui.batch_queue = Some(q.clone());
                        this.repair_ui.batch_total = total;
                        this.repair_ui.batch_done = 0;
                        this.repair_ui.stop_after_file = false;
                        cx.notify();
                        let service = this.backend.clone();
                        cx.spawn(async move |this, cx| {
                            let mut recovered = 0;
                            let mut done = 0;
                            let mut error = None;
                            for id in ids {
                                let proceed = this.update(cx, |app, cx| {
                                    if app.repair_ui.stop_after_file {
                                        return false;
                                    }
                                    app.repair_ui.busy_job_id = Some(id.clone());
                                    app.repair_ui.batch_done = done;
                                    cx.notify();
                                    true
                                }).unwrap_or(false);
                                if !proceed { break; }
                                let backend = service.clone();
                                let owner = q.clone();
                                let result = cx.background_executor()
                                    .spawn(async move { backend.run_tab_repair_execute(&owner, &[id]) })
                                    .await;
                                match result {
                                    Ok(count) => { done += 1; recovered += count; }
                                    Err(e) => { error = Some(e); break; }
                                }
                            }
                            let _ = this.update(cx, |app, cx| {
                                app.repair_ui.busy_job_id = None;
                                app.repair_ui.batch_queue = None;
                                app.repair_ui.stop_after_file = false;
                                app.refresh_repair_ui_state();
                                if let Some(e) = error {
                                    app.set_error(format!("Repair failed after {done} of {total}: {e}"));
                                } else if done < total {
                                    app.set_status(format!("Stopped after {done} of {total}. {recovered} recovered."));
                                } else if recovered < total {
                                    app.set_error(format!("{recovered} of {total} recovered. Check failed clips for details."));
                                } else {
                                    app.set_status(format!("Recovered {recovered} clips."));
                                }
                                app.reload_meta_only(cx);
                                cx.notify();
                            });
                        }).detach();
                    }),
                ))
                .when(running_here && self.repair_ui.batch_total > 1, |d| {
                    d.child(modal_btn_when(
                        "rep-stop-batch",
                        if self.repair_ui.stop_after_file { "Stopping…" } else { "Stop after this clip" },
                        false,
                        self.repair_ui.stop_after_file.then_some("Finishing the current file safely."),
                        cx.listener(|app, _, _, cx| {
                            app.repair_ui.stop_after_file = true;
                            cx.notify();
                        }),
                    ))
                }),
        )
        // Standalone Arbitrary File Diagnosis & Repair Card
        .child({
            let standalone_path = self.repair_ui.standalone_path.clone();
            let tab_meta_sa = self
                .meta
                .as_ref()
                .and_then(|m| m.tab_meta.get(&qid))
                .cloned()
                .unwrap_or_default();
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface_elevated())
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
                                .child("Standalone File Repair"),
                        )
                        .child(modal_btn_when(
                            "rep-pick-standalone",
                            if self.repair_ui.busy_job_id.as_deref() == Some("standalone_diagnose")
                            {
                                "Diagnosing…"
                            } else {
                                "Pick Damaged File…"
                            },
                            false,
                            busy_reason,
                            cx.listener(|this, _, _, cx| {
                                if this.repair_ui.busy_job_id.is_some() {
                                    return;
                                }
                                if this.block_test_file_access(cx) {
                                    return;
                                }
                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some(
                                        "Select Damaged Video File to Diagnose/Repair".into(),
                                    ),
                                });
                                cx.spawn(async move |this, cx| {
                                    let Ok(Ok(Some(paths))) = rx.await else {
                                        return;
                                    };
                                    let Some(p) = paths.first() else { return };
                                    let s = p.to_string_lossy().to_string();
                                    let backend = match this.update(cx, |app, cx| {
                                        if app.repair_ui.busy_job_id.is_some() {
                                            app.set_error("A repair started while the picker was open. Pick the file again afterwards.");
                                            cx.notify();
                                            return None;
                                        }
                                        app.repair_ui.standalone_path = Some(s.clone());
                                        app.repair_ui.standalone_diagnosis = None;
                                        app.repair_ui.standalone_report = None;
                                        app.repair_ui.busy_job_id =
                                            Some("standalone_diagnose".to_string());
                                        cx.notify();
                                        Some(app.backend.clone())
                                    }) {
                                        Ok(Some(b)) => b,
                                        _ => return,
                                    };
                                    let s_bg = s.clone();
                                    let res = cx
                                        .background_executor()
                                        .spawn(async move {
                                            backend.run_standalone_repair_diagnosis(&s_bg)
                                        })
                                        .await;
                                    let _ = this.update(cx, |app, cx| {
                                        if app.repair_ui.busy_job_id.as_deref()
                                            == Some("standalone_diagnose")
                                        {
                                            app.repair_ui.busy_job_id = None;
                                        }
                                        if app.repair_ui.standalone_path.as_deref()
                                            == Some(s.as_str())
                                        {
                                            match res {
                                                Ok(diag) => {
                                                    app.set_status(format!(
                                                        "Diagnosed {} ({} atoms).",
                                                        s,
                                                        diag.atoms.len()
                                                    ));
                                                    app.repair_ui.standalone_diagnosis = Some(diag);
                                                }
                                                Err(e) => {
                                                    app.repair_ui.standalone_diagnosis = None;
                                                    app.set_error(e);
                                                }
                                            }
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }),
                        )),
                )
                .when_some(standalone_path, |d, sp| {
                    let sp_run = sp.clone();
                    let meta_run = tab_meta_sa.clone();
                    d.child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .truncate()
                            .child(sp),
                    )
                    .when_some(self.repair_ui.standalone_diagnosis.as_ref(), |d2, diag| {
                        d2.child(self.render_repair_diagnosis_card("standalone", diag, cx))
                    })
                    .child(modal_btn_when(
                        "rep-run-standalone",
                        if self.repair_ui.busy_job_id.as_deref() == Some("standalone") {
                            "Recovering…"
                        } else {
                            "Recover Standalone File"
                        },
                        true,
                        busy_reason,
                        cx.listener(move |this, _, _, cx| {
                            if this.repair_ui.busy_job_id.is_some() {
                                return;
                            }
                            this.repair_ui.busy_job_id = Some("standalone".to_string());
                            cx.notify();
                            let backend = this.backend.clone();
                            let p = sp_run.clone();
                            let refs = meta_run.repair_refs.clone();
                            let vo = meta_run.repair_video_only;
                            let ds = meta_run.repair_deep_scan;
                            let ts = meta_run.repair_timeout_secs;
                            cx.spawn(async move |this, cx| {
                                let res = cx
                                    .background_executor()
                                    .spawn(async move {
                                        backend.run_standalone_repair_execute(&p, &refs, vo, ds, ts)
                                    })
                                    .await;
                                let _ = this.update(cx, |app, cx| {
                                    app.repair_ui.busy_job_id = None;
                                    match res {
                                        Ok(rep) => {
                                            app.set_status(rep.honest_summary.clone());
                                            app.repair_ui.standalone_report = Some(rep);
                                        }
                                        Err(e) => app.set_error(e),
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        }),
                    ))
                    .when_some(
                        self.repair_ui.standalone_report.as_ref(),
                        |d2, rep| {
                            d2.child(self.render_repair_report_card("standalone", None, rep, None, cx))
                        },
                    )
                })
        })
        // Archival Integrity & Checksum Manifest Card
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface_elevated())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::ok())
                        .child(lucide_icon(IconName::ShieldCheck, 12.5, Palette::ok()))
                        .child("Archival Integrity & PAR2"),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(5.0))
                        .child(modal_btn(
                            "int-export-json",
                            "Export JSON Manifest…",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if this.block_test_file_access(cx) {
                                    return;
                                }
                                let rx = cx.prompt_for_new_path(
                                    &this.backend.app_data_dir,
                                    Some("checksum_manifest.json"),
                                );
                                cx.spawn(async move |this, cx| {
                                    let Ok(Ok(Some(dest))) = rx.await else { return };
                                    let _ = this.update(cx, |app, cx| {
                                        match app.backend.export_checksum_manifest(
                                            &dest.to_string_lossy(),
                                            "json",
                                            None,
                                        ) {
                                            Ok(n) => app.set_status(format!(
                                                "Exported JSON checksum manifest ({n} entries)."
                                            )),
                                            Err(e) => app.set_error(e),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }),
                        ))
                        .child(modal_btn(
                            "int-export-sha256",
                            "Export SHA-256…",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if this.block_test_file_access(cx) {
                                    return;
                                }
                                let rx = cx.prompt_for_new_path(
                                    &this.backend.app_data_dir,
                                    Some("checksums.sha256"),
                                );
                                cx.spawn(async move |this, cx| {
                                    let Ok(Ok(Some(dest))) = rx.await else { return };
                                    let _ = this.update(cx, |app, cx| {
                                        match app.backend.export_checksum_manifest(
                                            &dest.to_string_lossy(),
                                            "sha256",
                                            None,
                                        ) {
                                            Ok(n) => app.set_status(format!(
                                                "Exported SHA-256 manifest ({n} entries)."
                                            )),
                                            Err(e) => app.set_error(e),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }),
                        ))
                        .when_some(
                            self.selected_job_id.as_ref().and_then(|jid| {
                                self.active_rows()
                                    .and_then(|rows| rows.iter().find(|r| &r.id == jid))
                                    .filter(|r| !r.source_path.starts_with("mock://"))
                                    .map(|r| r.source_path.clone())
                            }),
                            |d, sp| {
                                d.child(modal_btn(
                                    "int-make-par2",
                                    "Create PAR2 Parity (10%)",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let sp_bg = sp.clone();
                                        let backend = this.backend.clone();
                                        this.set_status("Creating PAR2 parity volumes…");
                                        cx.notify();
                                        cx.spawn(async move |this, cx| {
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move {
                                                    backend.create_par2_parity(&sp_bg, 10)
                                                })
                                                .await;
                                            let _ = this.update(cx, |app, cx| {
                                                match res {
                                                    Ok(msg) => app.set_status(msg),
                                                    Err(e) => app.set_error(e),
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    }),
                                ))
                            },
                        ),
                )
                .when(!self.repair_ui.integrity_history.is_empty(), |d| {
                    d.child(
                        div()
                            .id("int-history-scroll")
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .max_h(px(180.0))
                            .children(self.repair_ui.integrity_history.iter().map(|rec| {
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(6.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .bg(Palette::canvas())
                                    .text_size(px(10.5))
                                    .child(
                                        div()
                                            .text_color(Palette::text())
                                            .truncate()
                                            .child(rec.path.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(if rec.status == "valid" {
                                                Palette::ok()
                                            } else {
                                                Palette::warn()
                                            })
                                            .child(rec.status.clone()),
                                    )
                            }))
                            .overflow_y_scrollbar(),
                    )
                }),
        )
    }

    pub(super) fn render_repair_detail_real(
        &self,
        job: &JobRowSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state_opt = self.repair_ui.items.get(&job.id).cloned();
        let busy = self.repair_ui.busy_job_id.as_deref() == Some(job.id.as_str());
        let busy_reason = self.repair_ui.busy_job_id.is_some()
            .then_some("Wait for the current diagnosis or repair.");
        let qid = self.active_queue_id();
        let jid_diag = job.id.clone();
        let qid_diag = qid.clone();
        let jid_exec = job.id.clone();
        let qid_exec = qid.clone();
        let jid_exp_json = job.id.clone();
        let jid_exp_txt = job.id.clone();
        let is_mock = job.source_path.starts_with("mock://");

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::surface_elevated())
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
                            .child(lucide_icon(IconName::Activity, 12.5, Palette::accent_text()))
                            .child("MP4 / MOV Atom Diagnosis & Recovery"),
                    )
                    .when_some(state_opt.as_ref(), |d, st| {
                        let (bg, fg) = repair_status_colors(&st.status);
                        d.child(
                            div()
                                .px(px(7.0))
                                .py(px(1.5))
                                .rounded_full()
                                .bg(bg)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(st.status.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(5.0))
                    .when(!is_mock, |d| {
                        d.child(modal_btn_when(
                            "rep-diagnose-one",
                            if busy { "Analyzing…" } else { "Run Atom Diagnosis" },
                            true,
                            busy_reason,
                            cx.listener(move |this, _, _, cx| {
                                if this.repair_ui.busy_job_id.is_some() {
                                    return;
                                }
                                this.repair_ui.busy_job_id = Some(jid_diag.clone());
                                cx.notify();
                                let backend = this.backend.clone();
                                let q = qid_diag.clone();
                                let j = jid_diag.clone();
                                cx.spawn(async move |this, cx| {
                                    let res = cx
                                        .background_executor()
                                        .spawn(async move { backend.run_tab_repair_diagnosis(&q, &j) })
                                        .await;
                                    let _ = this.update(cx, |app, cx| {
                                        app.repair_ui.busy_job_id = None;
                                        app.refresh_repair_ui_state();
                                        match res {
                                            Ok(st) if st.error.is_some() => app.set_error(st.error.unwrap_or_default()),
                                            Ok(st) => app.set_status(format!("Diagnosis finished: {}", st.status)),
                                            Err(e) => app.set_error(e),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }),
                        ))
                        .child(modal_btn_when(
                            "rep-exec-one",
                            "Recover File",
                            false,
                            busy_reason,
                            cx.listener(move |this, _, _, cx| {
                                if this.repair_ui.busy_job_id.is_some() {
                                    return;
                                }
                                this.repair_ui.busy_job_id = Some(jid_exec.clone());
                                this.set_status("Running non-destructive recovery…");
                                cx.notify();
                                let backend = this.backend.clone();
                                let q = qid_exec.clone();
                                let j = jid_exec.clone();
                                cx.spawn(async move |this, cx| {
                                    let res = cx
                                        .background_executor()
                                        .spawn(async move { backend.run_tab_repair_execute(&q, &[j]) })
                                        .await;
                                    let _ = this.update(cx, |app, cx| {
                                        app.repair_ui.busy_job_id = None;
                                        app.refresh_repair_ui_state();
                                        match res {
                                            Ok(0) => app.set_error("Recovery failed. Check this clip’s report for details."),
                                            Ok(n) => app.set_status(format!("Recovery completed ({n} recovered).")),
                                            Err(e) => app.set_error(e),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }),
                        ))
                    }),
            )
            .when_some(state_opt.as_ref().and_then(|s| s.diagnosis.as_ref()), |d, diag| {
                d.child(self.render_repair_diagnosis_card(&job.id, diag, cx))
            })
            .when_some(state_opt.as_ref().and_then(|s| s.report.as_ref()), |d, rep| {
                let sheet_path: Option<PathBuf> = state_opt
                    .as_ref()
                    .and_then(|s| s.preview_sheet_filename.as_ref())
                    .map(|f| this_sheet_path(&self.backend.scheduler.previews.preview_dir, f))
                    .filter(|p| p.is_file());
                d.child(self.render_repair_report_card(
                    &job.id,
                    Some((jid_exp_json.clone(), jid_exp_txt.clone())),
                    rep,
                    sheet_path,
                    cx,
                ))
            })
            .into_any_element()
    }

    fn copy_repair_summary(&mut self, key: String, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.repair_ui.copied_summary_key = Some(key.clone());
        self.set_status("Copied repair summary to clipboard.");
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |app, cx| {
                if app.repair_ui.copied_summary_key.as_deref() == Some(key.as_str()) {
                    app.repair_ui.copied_summary_key = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn render_repair_diagnosis_card(
        &self,
        scope_id: &str,
        diag: &media_shack_core::recovery::DiagnosisReport,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let page = |label: &'static str, total, size, cx: &mut Context<Self>| {
            let key = (scope_id.to_string(), label);
            review_page(
                label,
                total,
                self.repair_ui.diagnosis_pages.get(&key).copied().unwrap_or(0),
                size,
                cx,
                move |app, next| {
                    app.repair_ui.diagnosis_pages.insert(key.clone(), next);
                },
            )
        };
        let atoms = page("repair-atoms", diag.atoms.len(), 10, cx);
        let anomalies = page("repair-anomalies", diag.anomalies.len(), 5, cx);
        let issue_count = diag.anomalies.len() + diag.missing_atoms.len();
        let copy_key = format!("diag:{scope_id}");
        let copied = self.repair_ui.copied_summary_key.as_deref() == Some(copy_key.as_str());
        let copy_text = media_shack_core::recovery::format_diagnosis_human(diag);

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(9.0))
            .rounded(px(8.0))
            .bg(Palette::canvas())
            .border_1()
            .border_color(Palette::border())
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
                            .gap(px(6.0))
                            .child(
                                div()
                                    .px(px(7.0))
                                    .py(px(1.5))
                                    .rounded_full()
                                    .bg(if issue_count == 0 {
                                        Palette::ok_soft()
                                    } else {
                                        Palette::warn_soft()
                                    })
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if issue_count == 0 {
                                        Palette::ok()
                                    } else {
                                        Palette::warn()
                                    })
                                    .child(if issue_count == 0 {
                                        "Healthy Structure".to_string()
                                    } else {
                                        format!("{issue_count} Structural Issue{}", if issue_count == 1 { "" } else { "s" })
                                    }),
                            ),
                    )
                    .child(modal_btn(
                        SharedString::from(format!("rep-copy-diag-{scope_id}")),
                        if copied { "Copied" } else { "Copy summary" },
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.copy_repair_summary(copy_key.clone(), copy_text.clone(), cx);
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(5.0))
                    .child(repair_stat_pill("Container", format!("{:?}", diag.container_kind), false))
                    .child(repair_stat_pill("Size", format_bytes_pub(diag.file_size), false))
                    .child(repair_stat_pill("Atoms", diag.atoms.len().to_string(), false))
                    .child(repair_stat_pill("ftyp", if diag.has_ftyp { "OK" } else { "Missing" }.to_string(), !diag.has_ftyp))
                    .child(repair_stat_pill("moov", if diag.has_moov { "OK" } else { "Missing" }.to_string(), !diag.has_moov))
                    .child(repair_stat_pill("mdat", if diag.has_mdat { "OK" } else { "Missing" }.to_string(), !diag.has_mdat))
                    .when(issue_count > 0, |d| {
                        d.child(repair_stat_pill("Issues", issue_count.to_string(), true))
                    }),
            )
            .when(!diag.missing_atoms.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::danger())
                                .child("Missing:"),
                        )
                        .children(diag.missing_atoms.iter().map(|m| {
                            div()
                                .px(px(6.0))
                                .py(px(1.5))
                                .rounded(px(5.0))
                                .bg(Palette::danger_soft())
                                .border_1()
                                .border_color(Palette::danger())
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::danger())
                                .child(m.clone())
                        })),
                )
            })
            .children(atoms.controls)
            .children(diag.atoms[atoms.rows].iter().map(|atom| {
                let ok = !atom.truncated && atom.malformed_reason.is_none();
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(if ok { Palette::surface() } else { Palette::danger_soft() })
                    .border_1()
                    .border_color(if ok { Palette::border() } else { Palette::danger() })
                    .text_xs()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if ok { Palette::text() } else { Palette::danger() })
                            .child(format!("{} @ 0x{:x}", atom.tag, atom.offset)),
                    )
                    .child(
                        div()
                            .text_color(if ok { Palette::ok() } else { Palette::danger() })
                            .child(
                                atom.malformed_reason
                                    .clone()
                                    .or_else(|| atom.truncated.then(|| "Truncated".to_string()))
                                    .unwrap_or_else(|| format_bytes_pub(atom.declared_size)),
                            ),
                    )
            }))
            .children(anomalies.controls)
            .children(diag.anomalies[anomalies.rows].iter().map(|anom| {
                div()
                    .px(px(7.0))
                    .py(px(3.5))
                    .rounded(px(5.0))
                    .bg(Palette::warn_soft())
                    .border_1()
                    .border_color(Palette::warn())
                    .text_xs()
                    .text_color(Palette::warn())
                    .child(anom.clone())
            }))
    }

    fn render_repair_report_card(
        &self,
        scope_id: &str,
        export_job_ids: Option<(String, String)>,
        rep: &media_shack_core::recovery::RecoveryReport,
        sheet_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let status_str = format!("{:?}", rep.overall_status);
        let (st_bg, st_fg) = repair_status_colors(&status_str);
        let copy_key = format!("rep:{scope_id}");
        let copied = self.repair_ui.copied_summary_key.as_deref() == Some(copy_key.as_str());
        let copy_text = media_shack_core::recovery::format_recovery_human(rep);
        let out_path = rep.output_path.clone();
        let strat_label = rep
            .selected_strategy
            .clone()
            .unwrap_or_else(|| "None".to_string());

        let mut log_lines: Vec<String> = Vec::new();
        if !rep.provenance.recovered_data.is_empty() {
            log_lines.push("RECOVERED:".to_string());
            for l in &rep.provenance.recovered_data {
                log_lines.push(format!("  + {l}"));
            }
        }
        if !rep.provenance.inferred_metadata.is_empty() {
            log_lines.push("INFERRED METADATA:".to_string());
            for l in &rep.provenance.inferred_metadata {
                log_lines.push(format!("  ~ {l}"));
            }
        }
        if !rep.provenance.irrecoverable_or_omitted.is_empty() {
            log_lines.push("IRRECOVERABLE / OMITTED:".to_string());
            for l in &rep.provenance.irrecoverable_or_omitted {
                log_lines.push(format!("  ! {l}"));
            }
        }
        if !rep.candidates.is_empty() {
            log_lines.push("CANDIDATE STRATEGIES:".to_string());
            for c in &rep.candidates {
                let state = if c.succeeded { "PASS" } else { "FAIL" };
                let reason = c
                    .rejection_reason
                    .as_deref()
                    .map(|r| format!(" — {r}"))
                    .unwrap_or_default();
                log_lines.push(format!(
                    "  [{state}] {} (score {:.1}, {} frames, {} err, {}){reason}",
                    c.strategy_name,
                    c.score,
                    c.decoded_video_frames,
                    c.decode_error_count,
                    format_bytes_pub(c.output_bytes),
                ));
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .p(px(9.0))
            .rounded(px(8.0))
            .bg(Palette::canvas())
            .border_1()
            .border_color(Palette::border())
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
                            .gap(px(6.0))
                            .child(
                                div()
                                    .px(px(7.0))
                                    .py(px(1.5))
                                    .rounded_full()
                                    .bg(st_bg)
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(st_fg)
                                    .child(status_str),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(format!("{:.1}s", rep.elapsed_secs)),
                            ),
                    )
                    .child(modal_btn(
                        SharedString::from(format!("rep-copy-rep-{scope_id}")),
                        if copied { "Copied" } else { "Copy summary" },
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.copy_repair_summary(copy_key.clone(), copy_text.clone(), cx);
                        }),
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(st_fg)
                    .child(rep.honest_summary.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(5.0))
                    .child(repair_stat_pill("Strategy", strat_label, false))
                    .child(repair_stat_pill("Segments", rep.segments.len().to_string(), false))
                    .child(repair_stat_pill("Gaps", rep.gaps.len().to_string(), !rep.gaps.is_empty()))
                    .child(repair_stat_pill(
                        "Source Safe",
                        if rep.input_untouched_verified { "Verified" } else { "Unverified" }.to_string(),
                        !rep.input_untouched_verified,
                    )),
            )
            .when_some(sheet_path, |d2, sp| {
                d2.child(
                    img(self.backend.image_source_for_path(sp))
                        .w_full()
                        .h(px(140.0))
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when(!log_lines.is_empty(), |d2| {
                d2.child(
                    div()
                        .id(SharedString::from(format!("rep-logs-{scope_id}")))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .max_h(px(150.0))
                        .p(px(7.0))
                        .rounded(px(6.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .text_size(px(10.5))
                        .text_color(Palette::muted())
                        .children(log_lines.into_iter().map(|line| div().child(line)))
                        .overflow_y_scrollbar(),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(5.0))
                    .when_some(out_path, |d2, op| {
                        d2.child(modal_btn(
                            SharedString::from(format!("rep-reveal-out-{scope_id}")),
                            "Reveal Recovered File",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if let Err(e) = this.backend.reveal_output(&op) {
                                    this.set_error(e);
                                }
                                cx.notify();
                            }),
                        ))
                    })
                    .when_some(export_job_ids, |d2, (j_json, j_txt)| {
                        d2.child(modal_btn(
                            "rep-exp-json",
                            "Export JSON Report…",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if this.block_test_file_access(cx) {
                                    return;
                                }
                                let rx = cx.prompt_for_new_path(
                                    &this.backend.app_data_dir,
                                    Some("recovery_report.json"),
                                );
                                let j = j_json.clone();
                                cx.spawn(async move |this, cx| {
                                    let Ok(Ok(Some(dest))) = rx.await else { return };
                                    let _ = this.update(cx, |app, cx| {
                                        match app.backend.export_tab_repair_report(
                                            &j,
                                            &dest.to_string_lossy(),
                                            "json",
                                        ) {
                                            Ok(()) => app.set_status("Exported JSON recovery report."),
                                            Err(e) => app.set_error(e),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }),
                        ))
                        .child(modal_btn(
                            "rep-exp-txt",
                            "Export TXT Report…",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if this.block_test_file_access(cx) {
                                    return;
                                }
                                let rx = cx.prompt_for_new_path(
                                    &this.backend.app_data_dir,
                                    Some("recovery_report.txt"),
                                );
                                let j = j_txt.clone();
                                cx.spawn(async move |this, cx| {
                                    let Ok(Ok(Some(dest))) = rx.await else { return };
                                    let _ = this.update(cx, |app, cx| {
                                        match app.backend.export_tab_repair_report(
                                            &j,
                                            &dest.to_string_lossy(),
                                            "text",
                                        ) {
                                            Ok(()) => app.set_status("Exported human-readable recovery report."),
                                            Err(e) => app.set_error(e),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }),
                        ))
                    }),
            )
    }
}

fn repair_status_colors(status: &str) -> (Rgba, Rgba) {
    let s = status.to_ascii_lowercase();
    if s.contains("full") || s.contains("ok") || s.contains("recovered") || s.contains("healthy") {
        (Palette::ok_soft(), Palette::ok())
    } else if s.contains("fail") || s.contains("unrecoverable") || s.contains("err") {
        (Palette::danger_soft(), Palette::danger())
    } else if s.contains("partial") || s.contains("warn") || s.contains("issue") {
        (Palette::warn_soft(), Palette::warn())
    } else {
        (Palette::accent_soft(), Palette::accent_text())
    }
}

fn repair_stat_pill(label: &'static str, value: String, is_bad: bool) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(if is_bad { Palette::danger_soft() } else { Palette::surface() })
        .border_1()
        .border_color(if is_bad { Palette::danger() } else { Palette::border() })
        .text_size(px(10.5))
        .child(div().text_color(Palette::muted()).child(label))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if is_bad { Palette::danger() } else { Palette::text() })
                .child(value),
        )
}

fn this_sheet_path(dir: &std::path::Path, fname: &str) -> PathBuf {
    dir.join(fname)
}
