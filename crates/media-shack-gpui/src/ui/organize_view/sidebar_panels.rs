use gpui_kit::component::Sizable;
use super::{org_label_with_hint, org_sb_tags_card, OrganizeSideTab};
use crate::backend_ext::{OrganizeOpKind, OrganizeOpProgress};
use crate::db::JobRowSummary;
use crate::models::QueueTab;
use crate::ui::app_shell::{format_bytes_pub, format_thousands, MediaShackApp};
use crate::ui::components::{choice_pill, lucide_icon, modal_btn, render_toggle_pill, sidebar_card, sidebar_multi_select_chip, sidebar_multi_select_row, sidebar_multi_select_row_group, sidebar_multi_select_stack, sidebar_seg_pair, status_row};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::Size as ComponentSize;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

impl MediaShackApp {
    // =========================================================================
    // Right Sidebar Setup & Detail cards (merged subtab-contextual Tauri parity)
    // =========================================================================
    pub(in crate::ui) fn render_organize_setup_real(
        &self,
        el: Stateful<Div>,
        active_tab: Option<QueueTab>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let qid = active_tab
            .as_ref()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        let org = &self.organize_ui;
        let side_tab = org.side_tab;
        let ov = org
            .overview
            .as_ref()
            .filter(|_| org.overview_queue_id.as_deref() == Some(qid.as_str()));
        let tags: Vec<String> = ov.map(|o| o.available_tags.clone()).unwrap_or_default();

        let mut el = el;

        match side_tab {
            OrganizeSideTab::Duplicates | OrganizeSideTab::CatalogDups => {
                let groups_len = self
                    .meta
                    .as_ref()
                    .and_then(|m| m.tab_dedupe_groups.get(&qid))
                    .map(|g| g.len())
                    .unwrap_or(0);
                let cache = ov.map(|o| &o.hash_cache);
                let cache_entries = cache.map(|c| c.entry_count).unwrap_or(0);
                let cache_hashed = cache.map(|c| c.total_hashed_bytes).unwrap_or(0);
                let cache_db = cache.map(|c| c.cache_bytes_estimate).unwrap_or(0);
                let qid_scan = qid.clone();
                let qid_clear = qid.clone();
                let sim_pct = org.similarity_pct.round().clamp(50.0, 99.0);

                el = el
                    .child(
                        sidebar_card()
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
                                            .child("Duplicate & Similar Scan Rules"),
                                    )
                                    .when(side_tab == OrganizeSideTab::Duplicates, |d| {
                                        d.child(
                                            div()
                                                .text_color(Palette::accent_text())
                                                .child(format!("{groups_len} group(s)")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded_full()
                                            .bg(Palette::seg_track())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .child(if org.include_perceptual {
                                                if org.also_sha256 {
                                                    "2-pass: Exact BLAKE3 + SHA-256 + Perceptual 3D-DCT"
                                                } else {
                                                    "2-pass: Exact BLAKE3 + Perceptual 3D-DCT"
                                                }
                                            } else if org.also_sha256 {
                                                "1-pass: Exact BLAKE3 + SHA-256"
                                            } else {
                                                "1-pass: Exact BLAKE3"
                                            }),
                                    ),
                            )
                            .child(
                                sidebar_multi_select_stack()
                                    .child(sidebar_multi_select_row(
                                        "org-sb-sha256",
                                        "Exact BLAKE3 + SHA-256",
                                        "Hash cache",
                                        org.also_sha256,
                                        cx.listener(|this, _, _, cx| {
                                            this.organize_ui.also_sha256 =
                                                !this.organize_ui.also_sha256;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sidebar_multi_select_row(
                                        "org-sb-perceptual",
                                        "Perceptual match (similario 3D-DCT)",
                                        "Near-match",
                                        org.include_perceptual,
                                        cx.listener(|this, _, _, cx| {
                                            this.organize_ui.include_perceptual =
                                                !this.organize_ui.include_perceptual;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .when(org.include_perceptual, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .pt(px(2.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .text_xs()
                                                .child(
                                                    div()
                                                        .text_color(Palette::muted())
                                                        .child("Similarity Threshold"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .child(
                                                            div()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Palette::text())
                                                                .child(format!("≥{sim_pct:.0}%")),
                                                        )
                                                        .when((sim_pct - 88.0).abs() > 0.5, |r| {
                                                            r.child(
                                                                div()
                                                                    .id("org-sb-sim-reset")
                                                                    .px(px(5.0))
                                                                    .py(px(1.5))
                                                                    .rounded(px(5.0))
                                                                    .cursor_pointer()
                                                                    .text_color(Palette::accent_text())
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.organize_ui.similarity_pct = 88.0;
                                                                        this.organize_ui.similarity_slider.update(cx, |s, cx| {
                                                                            s.set_value(88.0, cx);
                                                                        });
                                                                        cx.notify();
                                                                    }))
                                                                    .child("Reset"),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(org.similarity_slider.clone())
                                        .child(
                                            div()
                                                .flex()
                                                .justify_between()
                                                .text_size(px(10.0))
                                                .text_color(Palette::muted())
                                                .child("50% (Broader)")
                                                .child("Default 88%")
                                                .child("99% (Strict)"),
                                        )
                                        // similario_core engine settings
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.0))
                                                .pt(px(6.0))
                                                .mt(px(4.0))
                                                .border_t_1()
                                                .border_color(Palette::border())
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::muted())
                                                        .child("SIMILARIO 3D-DCT ENGINE"),
                                                )
                                                .child(
                                                    sidebar_multi_select_row_group()
                                                        .child(sidebar_multi_select_chip(
                                                            "org-sb-sim-crop",
                                                            "Letterbox Crop Detect",
                                                            org.similario_settings.cropdetect,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.organize_ui.similario_settings.cropdetect =
                                                                    !this.organize_ui.similario_settings.cropdetect;
                                                                if let Err(e) = this.backend.set_similario_settings(
                                                                    &this.organize_ui.similario_settings,
                                                                ) {
                                                                    this.set_error(e);
                                                                }
                                                                cx.notify();
                                                            }),
                                                        ))
                                                        .child(sidebar_multi_select_chip(
                                                            "org-sb-sim-audio",
                                                            "Audio Fingerprint",
                                                            org.similario_settings.use_audio,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.organize_ui.similario_settings.use_audio =
                                                                    !this.organize_ui.similario_settings.use_audio;
                                                                if let Err(e) = this.backend.set_similario_settings(
                                                                    &this.organize_ui.similario_settings,
                                                                ) {
                                                                    this.set_error(e);
                                                                }
                                                                cx.notify();
                                                            }),
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .text_xs()
                                                                .child(
                                                                    div()
                                                                        .text_color(Palette::muted())
                                                                        .child("Duration Tolerance"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(6.0))
                                                                        .child(
                                                                            div()
                                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                                .text_color(Palette::text())
                                                                                .child(format!(
                                                                                    "±{:.0}%",
                                                                                    org.similario_settings
                                                                                        .duration_tolerance_pct
                                                                                )),
                                                                        )
                                                                        .when(
                                                                            (org.similario_settings
                                                                                .duration_tolerance_pct
                                                                                - 20.0)
                                                                                .abs()
                                                                                > 0.5,
                                                                            |r| {
                                                                                r.child(
                                                                                    div()
                                                                                        .id("org-sb-dur-reset")
                                                                                        .px(px(5.0))
                                                                                        .py(px(1.5))
                                                                                        .rounded(px(5.0))
                                                                                        .cursor_pointer()
                                                                                        .text_color(Palette::accent_text())
                                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                                            this.organize_ui.similario_settings.duration_tolerance_pct = 20.0;
                                                                                            this.organize_ui.duration_tol_slider.update(cx, |s, cx| {
                                                                                                s.set_value(20.0, cx);
                                                                                            });
                                                                                            if let Err(e) = this.backend.set_similario_settings(
                                                                                                &this.organize_ui.similario_settings,
                                                                                            ) {
                                                                                                this.set_error(e);
                                                                                            }
                                                                                            cx.notify();
                                                                                        }))
                                                                                        .child("Reset"),
                                                                                )
                                                                            },
                                                                        ),
                                                                ),
                                                        )
                                                        .child(org.duration_tol_slider.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(6.0))
                                                        .text_xs()
                                                        .child(org_label_with_hint(
                                                            "org-sb-win-hint",
                                                            "Windows",
                                                            "Number of evenly spaced 3D-DCT temporal windows sampled across each video. More windows (7–10) improve accuracy for long videos and partial sub-clips; fewer (3–5) scan faster.",
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(2.0))
                                                                .children([3usize, 5, 7, 10].into_iter().map(|w| {
                                                                    let active = org.similario_settings.window_count == w;
                                                                    choice_pill(
                                                                        SharedString::from(format!("org-sb-win-{w}")),
                                                                        format!("{w}"),
                                                                        active,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            this.organize_ui.similario_settings.window_count = w;
                                                                            if let Err(e) = this.backend.set_similario_settings(
                                                                                &this.organize_ui.similario_settings,
                                                                            ) {
                                                                                this.set_error(e);
                                                                            }
                                                                            cx.notify();
                                                                        }),
                                                                    )
                                                                })),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(6.0))
                                                        .text_xs()
                                                        .child(org_label_with_hint(
                                                            "org-sb-skip-hint",
                                                            "Intro Skip",
                                                            "Seconds skipped from the start of each video before sampling windows. Helps ignore differing studio logos, channel intros, or title cards when matching duplicates (automatically reduced for short clips).",
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(2.0))
                                                                .children([0u64, 5, 15, 30].into_iter().map(|sec| {
                                                                    let active = (org.similario_settings.skip_secs - sec as f64).abs() < 0.5;
                                                                    choice_pill(
                                                                        SharedString::from(format!("org-sb-skip-{sec}")),
                                                                        format!("{sec}s"),
                                                                        active,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            this.organize_ui.similario_settings.skip_secs = sec as f64;
                                                                            if let Err(e) = this.backend.set_similario_settings(
                                                                                &this.organize_ui.similario_settings,
                                                                            ) {
                                                                                this.set_error(e);
                                                                            }
                                                                            cx.notify();
                                                                        }),
                                                                    )
                                                                })),
                                                        ),
                                                ),
                                        ),
                                )
                            })
                            .when(side_tab == OrganizeSideTab::Duplicates && !qid.is_empty(), |d| {
                                d.child(modal_btn(
                                    "org-sb-run-dedupe",
                                    if org.active_ops.contains_key(&OrganizeOpKind::TabDuplicates) {
                                        "Scanning…"
                                    } else {
                                        "Run Duplicate Scan"
                                    },
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        if this
                                            .organize_ui
                                            .active_ops
                                            .contains_key(&OrganizeOpKind::TabDuplicates)
                                        {
                                            return;
                                        }
                                        this.organize_ui.busy_scan = true;
                                        let cancel_flag = Arc::new(AtomicBool::new(false));
                                        let pause_flag = Arc::new(AtomicBool::new(false));
                                        this.organize_ui.active_op_controls.insert(
                                            OrganizeOpKind::TabDuplicates,
                                            (cancel_flag.clone(), pause_flag.clone()),
                                        );
                                        let (prog_shared, in_flight) = this.start_organize_op_poller(
                                            OrganizeOpProgress::initial(
                                                OrganizeOpKind::TabDuplicates,
                                                "Scanning duplicates",
                                                "Hashing files",
                                            ),
                                            cx,
                                        );
                                        this.set_status("Scanning files for exact & perceptual duplicates…");
                                        cx.notify();
                                        let backend = this.backend.clone();
                                        let q = qid_scan.clone();
                                        let q2 = qid_scan.clone();
                                        let sha = this.organize_ui.also_sha256;
                                        let perc = this.organize_ui.include_perceptual;
                                        let sim = this.organize_ui.similarity_pct;
                                        let cancel_chk = cancel_flag.clone();
                                        cx.spawn(async move |this, cx| {
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move {
                                                    backend.run_tab_dedupe_scan_with_progress(
                                                        &q,
                                                        sha,
                                                        perc,
                                                        Some(sim),
                                                        Some(prog_shared),
                                                        Some(cancel_flag),
                                                        Some(pause_flag),
                                                    )
                                                })
                                                .await;
                                            in_flight.store(false, Ordering::Relaxed);
                                            let was_canceled = cancel_chk.load(Ordering::Relaxed);
                                            let _ = this.update(cx, |app, cx| {
                                                app.organize_ui
                                                    .active_ops
                                                    .remove(&OrganizeOpKind::TabDuplicates);
                                                app.organize_ui
                                                    .active_op_controls
                                                    .remove(&OrganizeOpKind::TabDuplicates);
                                                app.organize_ui.busy_scan = app
                                                    .organize_ui
                                                    .active_ops
                                                    .contains_key(&OrganizeOpKind::CatalogDuplicates);
                                                if was_canceled {
                                                    app.set_status("Duplicate scan stopped (partial cache saved).");
                                                } else {
                                                    app.organize_ui.dedupe_completed = true;
                                                    match res {
                                                        Ok(gs) => {
                                                            app.set_status(format!(
                                                                "Duplicate scan complete: {} group(s) found.",
                                                                gs.len()
                                                            ));
                                                            app.refresh_organize_overview(&q2);
                                                        }
                                                        Err(e) => app.set_error(e),
                                                    }
                                                }
                                                app.reload_meta_only(cx);
                                            });
                                        })
                                        .detach();
                                    }),
                                ))
                            })
                            .when_some(org.active_ops.get(&OrganizeOpKind::TabDuplicates), |d, prog| {
                                d.child(self.render_org_op_progress_banner(prog, cx))
                            }),
                    )
                    .child(
                        sidebar_card()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("SQLite Hash Cache"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "{} cached files · {} indexed ({})",
                                        format_thousands(cache_entries),
                                        format_bytes_pub(cache_hashed),
                                        format_bytes_pub(cache_db)
                                    )),
                            )
                            .child(
                                div()
                                    .when(cache_entries == 0, |d| d.opacity(0.45))
                                    .child(modal_btn(
                                        "org-sb-clear-hash-cache",
                                        "Delete Hash Cache",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            if cache_entries == 0 {
                                                return;
                                            }
                                            match this.backend.clear_hash_cache() {
                                                Ok(n) => {
                                                    this.set_status(format!(
                                                        "Deleted {n} cached SQLite file hash entry(ies)."
                                                    ));
                                                    if !qid_clear.is_empty() {
                                                        this.refresh_organize_overview(&qid_clear);
                                                    }
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    );
            }
            OrganizeSideTab::Largest => {
                let total_cnt = self.filter.cached_active_count;
                let total_b = self.filter.cached_total_bytes;
                let sel_cnt = self.selected_ids.len();
                let exif_ok = self.settings.optional_tools.exiftool_path.is_some();
                let par2_ok = self.settings.optional_tools.par2_path.is_some();

                el = el
                    .child(
                        sidebar_card()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Storage Summary"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "{} item{} · {} total{}",
                                        format_thousands(total_cnt),
                                        if total_cnt == 1 { "" } else { "s" },
                                        format_bytes_pub(total_b),
                                        if sel_cnt > 0 {
                                            format!(" · {} selected", format_thousands(sel_cnt))
                                        } else {
                                            String::new()
                                        }
                                    )),
                            ),
                    )
                    .child(
                        sidebar_card()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Media Tools (Global)"),
                            )
                            .child(status_row(
                                "ExifTool",
                                if exif_ok {
                                    "Available"
                                } else {
                                    "Not installed"
                                },
                                exif_ok,
                            ))
                            .child(status_row(
                                "PAR2 Parity",
                                if par2_ok {
                                    "Available"
                                } else {
                                    "Not installed"
                                },
                                par2_ok,
                            ))
                            .child(modal_btn(
                                "org-sb-recheck-tools",
                                "Recheck Tools",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    let st = this.backend.recheck_tools();
                                    this.settings.optional_tools = this.backend.detect_optional_tools();
                                    this.reload_meta_only(cx);
                                    this.set_status(if st.discovered {
                                        "FFmpeg, FFprobe, ExifTool, and PAR2 rechecked."
                                    } else {
                                        "FFmpeg not found on PATH."
                                    });
                                    cx.notify();
                                }),
                            )),
                    );
            }
            OrganizeSideTab::Watermarks => {
                let ocr_eng = self.settings.ocr_engine.clone();
                let ocr_is_ai = ocr_eng
                    .as_ref()
                    .map(|e| e.mode != "heuristic_only")
                    .unwrap_or(true);
                let ocr_ai_active = ocr_eng
                    .as_ref()
                    .map(|e| e.active_engine == "rust_ai")
                    .unwrap_or(false);
                let ocr_label = ocr_eng
                    .as_ref()
                    .map(|e| e.active_engine_label.clone())
                    .unwrap_or_else(|| "Checking…".to_string());
                let ocr_ready = ocr_eng
                    .as_ref()
                    .map(|e| e.rust_models_ready)
                    .unwrap_or(false);
                let ocr_bytes = ocr_eng.as_ref().map(|e| e.rust_models_bytes).unwrap_or(0);

                let vis_eng = self.settings.vision_engine.clone();
                let vis_is_ai = vis_eng
                    .as_ref()
                    .map(|e| e.mode != "fast_rust")
                    .unwrap_or(true);
                let vis_ai_active = vis_eng
                    .as_ref()
                    .map(|e| e.active_engine == "rust_ai")
                    .unwrap_or(false);
                let vis_label = vis_eng
                    .as_ref()
                    .map(|e| e.active_engine_label.clone())
                    .unwrap_or_else(|| "Checking…".to_string());
                let vis_ready = vis_eng
                    .as_ref()
                    .map(|e| e.rust_model_ready)
                    .unwrap_or(false);
                let vis_bytes = vis_eng.as_ref().map(|e| e.rust_model_bytes).unwrap_or(0);

                el = el
                    .child(
                        sidebar_card()
                            .child(status_row("Text & Watermark Recognition", &ocr_label, ocr_ai_active))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child("Reads on-screen text, channel logos, and corner watermarks from videos (50+ languages) so you can turn them into tags."),
                            )
                            .child(sidebar_seg_pair(
                                "sb-ocr-mode-ai",
                                "AI (Accurate)",
                                "sb-ocr-mode-classical",
                                "Basic (Fast)",
                                ocr_is_ai,
                                cx.listener(|this, _, _, cx| {
                                    match this.backend.set_ocr_engine_mode("rust_ai") {
                                        Ok(st) => {
                                            this.settings.ocr_engine = Some(st);
                                            this.settings.ocr_download_error = None;
                                        }
                                        Err(e) => this.settings.ocr_download_error = Some(e),
                                    }
                                    cx.notify();
                                }),
                                cx.listener(|this, _, _, cx| {
                                    match this.backend.set_ocr_engine_mode("heuristic_only") {
                                        Ok(st) => {
                                            this.settings.ocr_engine = Some(st);
                                            this.settings.ocr_download_error = None;
                                        }
                                        Err(e) => this.settings.ocr_download_error = Some(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .when(ocr_is_ai && !ocr_ready, |card| {
                                card.child(Self::render_model_download_btn(
                                    "sb-ocr-download",
                                    "ocr",
                                    self.settings.ocr_downloading,
                                    true,
                                    "Download Text Recognition AI",
                                    "Downloading Text AI…",
                                    cx.listener(|this, _, _, cx| {
                                        if this.settings.ocr_downloading {
                                            return;
                                        }
                                        this.settings.ocr_downloading = true;
                                        this.settings.ocr_download_error = None;
                                        this.start_model_download_poll_timer(cx);
                                        cx.notify();
                                        let backend = this.backend.clone();
                                        cx.spawn(async move |this, cx| {
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move { backend.download_ppocrv6_models() })
                                                .await;
                                            let _ = this.update(cx, |app, cx| {
                                                app.settings.ocr_downloading = false;
                                                match res {
                                                    Ok(st) => app.settings.ocr_engine = Some(st),
                                                    Err(e) => app.settings.ocr_download_error = Some(e),
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    }),
                                ))
                            })
                            .when(ocr_is_ai && ocr_ready, |card| {
                                card.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(Palette::ok())
                                        .child(format!("AI text recognition ready ({})", format_bytes_pub(ocr_bytes))),
                                )
                            })
                            .when_some(self.settings.ocr_download_error.clone(), |card, err| {
                                card.child(div().text_xs().text_color(Palette::danger()).child(err))
                            }),
                    )
                    .child(
                        sidebar_card()
                            .child(status_row(
                                "Visual Tag Suggestions",
                                &vis_label,
                                vis_ai_active,
                            ))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child("Looks at video scenes and objects to suggest tags — learns from tags you already added and matches custom keywords."),
                            )
                            .child(sidebar_seg_pair(
                                "sb-vis-mode-ai",
                                "AI (Smart)",
                                "sb-vis-mode-classical",
                                "Basic (Fast)",
                                vis_is_ai,
                                cx.listener(|this, _, _, cx| {
                                    match this.backend.vision_set_engine_mode("rust_ai") {
                                        Ok(st) => {
                                            this.settings.vision_engine = Some(st);
                                            this.organize_ui.vision_download_error = None;
                                        }
                                        Err(e) => this.organize_ui.vision_download_error = Some(e),
                                    }
                                    cx.notify();
                                }),
                                cx.listener(|this, _, _, cx| {
                                    match this.backend.vision_set_engine_mode("fast_rust") {
                                        Ok(st) => {
                                            this.settings.vision_engine = Some(st);
                                            this.organize_ui.vision_download_error = None;
                                        }
                                        Err(e) => this.organize_ui.vision_download_error = Some(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .when(
                                vis_is_ai
                                    && (!vis_ready
                                        || !vis_eng
                                            .as_ref()
                                            .map(|e| e.text_model_ready)
                                            .unwrap_or(false)),
                                |card| {
                                    let needs_text_only = vis_ready;
                                    card.child(Self::render_model_download_btn(
                                        "sb-vis-download",
                                        "vision",
                                        org.vision_downloading,
                                        true,
                                        if needs_text_only {
                                            "Download Keyword Tag Matcher"
                                        } else {
                                            "Download Visual Tagging AI"
                                        },
                                        "Downloading Tagging AI…",
                                        cx.listener(|this, _, _, cx| {
                                            if this.organize_ui.vision_downloading {
                                                return;
                                            }
                                            this.organize_ui.vision_downloading = true;
                                            this.organize_ui.vision_download_error = None;
                                            this.start_model_download_poll_timer(cx);
                                            cx.notify();
                                            let backend = this.backend.clone();
                                            cx.spawn(async move |this, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move {
                                                        backend.vision_download_model()
                                                    })
                                                    .await;
                                                let _ = this.update(cx, |app, cx| {
                                                    app.organize_ui.vision_downloading = false;
                                                    match res {
                                                        Ok(st) => app.settings.vision_engine = Some(st),
                                                        Err(e) => {
                                                            app.organize_ui.vision_download_error =
                                                                Some(e)
                                                        }
                                                    }
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        }),
                                    ))
                                },
                            )
                            .when(
                                vis_is_ai
                                    && vis_ready
                                    && vis_eng
                                        .as_ref()
                                        .map(|e| e.text_model_ready)
                                        .unwrap_or(false),
                                |card| {
                                    let total_b = vis_bytes
                                        + vis_eng
                                            .as_ref()
                                            .map(|e| e.text_model_bytes)
                                            .unwrap_or(0);
                                    card.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::ok())
                                            .child(format!(
                                                "Visual & keyword tagging ready ({})",
                                                format_bytes_pub(total_b)
                                            )),
                                    )
                                },
                            )
                            .when_some(org.vision_download_error.clone(), |card, err| {
                                card.child(div().text_xs().text_color(Palette::danger()).child(err))
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
                                    .pt(px(6.0))
                                    .mt(px(4.0))
                                    .border_t_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Custom Keywords to Detect"),
                                    )
                                    .child(
                                        Input::new(&org.custom_vocab_input)
                                            .with_size(ComponentSize::XSmall),
                                    )
                                    .child(modal_btn(
                                        "sb-vis-save-vocab",
                                        "Save Keywords",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            let raw = this
                                                .organize_ui
                                                .custom_vocab_input
                                                .read(cx)
                                                .value()
                                                .to_string();
                                            let tags: Vec<String> = raw
                                                .split(',')
                                                .map(|s| s.trim().to_string())
                                                .filter(|s| !s.is_empty())
                                                .collect();
                                            match this.backend.set_visual_tag_custom_vocab(&tags) {
                                                Ok(saved) => {
                                                    this.set_status(format!(
                                                        "Saved {} custom tag keyword(s).",
                                                        saved.len()
                                                    ));
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .child(org_sb_tags_card(&tags));
            }
            OrganizeSideTab::Faces | OrganizeSideTab::CatalogPeople => {
                let face_eng = self.settings.face_engine.clone();
                let face_is_ai = face_eng
                    .as_ref()
                    .map(|f| f.mode != "classical")
                    .unwrap_or(true);
                let face_is_quality = face_eng
                    .as_ref()
                    .map(|f| f.mode == "ai_quality")
                    .unwrap_or(false);
                let face_ai_active = face_eng
                    .as_ref()
                    .map(|f| f.active_engine == "ai_fast" || f.active_engine == "ai_quality")
                    .unwrap_or(false);
                let face_label = face_eng
                    .as_ref()
                    .map(|f| f.active_engine_label.clone())
                    .unwrap_or_else(|| "Checking…".to_string());
                let face_ready = face_eng
                    .as_ref()
                    .map(|f| {
                        if face_is_quality {
                            f.quality_models_ready
                        } else {
                            f.fast_models_ready
                        }
                    })
                    .unwrap_or(false);
                let face_bytes = face_eng
                    .as_ref()
                    .map(|f| {
                        if face_is_quality {
                            f.quality_models_bytes
                        } else {
                            f.fast_models_bytes
                        }
                    })
                    .unwrap_or(0);

                el = el.child(
                    sidebar_card()
                        .child(status_row(
                            "People & Face Grouping (Global)",
                            &face_label,
                            face_ai_active,
                        ))
                        .child(
                            div()
                                .id("sb-org-faces-toggle")
                                .flex()
                                .items_center()
                                .justify_between()
                                .w_full()
                                .gap(px(8.0))
                                .py(px(2.0))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.settings.ui_settings.faces_enabled;
                                    this.set_faces_enabled(next, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .flex_1()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child("Anonymous Face Grouping"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .child("Opt-in local face clustering across all tabs"),
                                        ),
                                )
                                .child(render_toggle_pill(self.settings.ui_settings.faces_enabled)),
                        )
                        .child(sidebar_seg_pair(
                            "sb-face-mode-ai",
                            "AI",
                            "sb-face-mode-classical",
                            "Classical",
                            face_is_ai,
                            cx.listener(move |this, _, _, cx| {
                                let next = if face_is_quality { "ai_quality" } else { "ai_fast" };
                                match this.backend.faces_set_engine_mode(next) {
                                    Ok(st) => {
                                        this.settings.face_engine = Some(st);
                                        this.organize_ui.face_download_error = None;
                                    }
                                    Err(e) => this.organize_ui.face_download_error = Some(e),
                                }
                                cx.notify();
                            }),
                            cx.listener(|this, _, _, cx| {
                                match this.backend.faces_set_engine_mode("classical") {
                                    Ok(st) => {
                                        this.settings.face_engine = Some(st);
                                        this.organize_ui.face_download_error = None;
                                    }
                                    Err(e) => this.organize_ui.face_download_error = Some(e),
                                }
                                cx.notify();
                            }),
                        ))
                        .when(face_is_ai, |card| {
                            card.child(sidebar_seg_pair(
                                "sb-face-tier-fast",
                                "Fast (MobileFaceNet)",
                                "sb-face-tier-quality",
                                "Best (ArcFace)",
                                !face_is_quality,
                                cx.listener(|this, _, _, cx| {
                                    match this.backend.faces_set_engine_mode("ai_fast") {
                                        Ok(st) => {
                                            this.settings.face_engine = Some(st);
                                            this.organize_ui.face_download_error = None;
                                        }
                                        Err(e) => this.organize_ui.face_download_error = Some(e),
                                    }
                                    cx.notify();
                                }),
                                cx.listener(|this, _, _, cx| {
                                    match this.backend.faces_set_engine_mode("ai_quality") {
                                        Ok(st) => {
                                            this.settings.face_engine = Some(st);
                                            this.organize_ui.face_download_error = None;
                                        }
                                        Err(e) => this.organize_ui.face_download_error = Some(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .when(!face_ready, |c2| {
                                c2.child(Self::render_model_download_btn(
                                    "sb-face-download",
                                    "face",
                                    org.face_downloading,
                                    true,
                                    if face_is_quality {
                                        "Download ArcFace Models"
                                    } else {
                                        "Download Fast Face Models"
                                    },
                                    if face_is_quality {
                                        "Downloading ArcFace…"
                                    } else {
                                        "Downloading Face Models…"
                                    },
                                    cx.listener(|this, _, _, cx| {
                                        if this.organize_ui.face_downloading {
                                            return;
                                        }
                                        this.organize_ui.face_downloading = true;
                                        this.organize_ui.face_download_error = None;
                                        this.start_model_download_poll_timer(cx);
                                        cx.notify();
                                        let backend = this.backend.clone();
                                        cx.spawn(async move |this, cx| {
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move { backend.faces_download_models() })
                                                .await;
                                            let _ = this.update(cx, |app, cx| {
                                                app.organize_ui.face_downloading = false;
                                                match res {
                                                    Ok(st) => app.settings.face_engine = Some(st),
                                                    Err(e) => app.organize_ui.face_download_error = Some(e),
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    }),
                                ))
                            })
                            .when(face_ready, |c2| {
                                c2.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(Palette::ok())
                                        .child(format!(
                                            "{} ready ({})",
                                            if face_is_quality {
                                                "YuNet + ArcFace"
                                            } else {
                                                "YuNet + MobileFaceNet"
                                            },
                                            format_bytes_pub(face_bytes)
                                        )),
                                )
                            })
                        })
                        .when_some(org.face_download_error.clone(), |card, err| {
                            card.child(div().text_xs().text_color(Palette::danger()).child(err))
                        })
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(Palette::muted())
                                .child("Face embeddings stay strictly on your device. You can purge biometric data anytime."),
                        ),
                );
            }
            OrganizeSideTab::Folder | OrganizeSideTab::Batch | OrganizeSideTab::Library => {
                let exif_ok = self.settings.optional_tools.exiftool_path.is_some();
                let llm_on = self.settings.ui_settings.llm_enabled;
                let llm_lbl = if llm_on {
                    if !self.settings.ui_settings.llm_model.is_empty() {
                        self.settings.ui_settings.llm_model.clone()
                    } else {
                        self.settings.ui_settings.llm_provider.clone()
                    }
                } else {
                    "Disabled".to_string()
                };
                let ocr_ai_active = self
                    .settings.ocr_engine
                    .as_ref()
                    .map(|e| e.active_engine == "rust_ai")
                    .unwrap_or(false);
                let ocr_lbl = self
                    .settings.ocr_engine
                    .as_ref()
                    .map(|e| e.active_engine_label.clone())
                    .unwrap_or_else(|| "Checking…".to_string());
                let vis_ai_active = self
                    .settings.vision_engine
                    .as_ref()
                    .map(|e| e.active_engine == "rust_ai")
                    .unwrap_or(false);
                let vis_lbl = self
                    .settings.vision_engine
                    .as_ref()
                    .map(|e| e.active_engine_label.clone())
                    .unwrap_or_else(|| "Checking…".to_string());

                el = el.child(
                    sidebar_card()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Metadata & Local AI (Global)"),
                        )
                        .child(status_row(
                            "ExifTool Metadata",
                            if exif_ok { "Available" } else { "Optional" },
                            exif_ok,
                        ))
                        .child(status_row("Local LLM Assistant", &llm_lbl, llm_on))
                        .child(status_row("AI OCR Engine", &ocr_lbl, ocr_ai_active))
                        .child(status_row("Visual Tagging", &vis_lbl, vis_ai_active)),
                );
                if side_tab == OrganizeSideTab::Folder {
                    el = el.child(org_sb_tags_card(&tags));
                }
            }
            OrganizeSideTab::Integrity | OrganizeSideTab::Tasks => {
                let exif_ok = self.settings.optional_tools.exiftool_path.is_some();
                let par2_ok = self.settings.optional_tools.par2_path.is_some();
                el = el.child(
                    sidebar_card()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Archival Tools (Global)"),
                        )
                        .child(status_row(
                            "ExifTool",
                            if exif_ok { "Available" } else { "Optional" },
                            exif_ok,
                        ))
                        .child(status_row(
                            "PAR2 Parity",
                            if par2_ok { "Available" } else { "Optional" },
                            par2_ok,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .pt(px(2.0))
                                .child(modal_btn(
                                    "org-sb-arch-recheck",
                                    "Recheck Tools",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        let st = this.backend.recheck_tools();
                                        this.settings.optional_tools = this.backend.detect_optional_tools();
                                        this.reload_meta_only(cx);
                                        this.set_status(if st.discovered {
                                            "FFmpeg, FFprobe, ExifTool, and PAR2 rechecked."
                                        } else {
                                            "FFmpeg not found on PATH."
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "org-sb-arch-backup",
                                    "Backup Catalog…",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        match this.backend.backup_catalog_snapshot() {
                                            Ok(path) => this.set_status(format!(
                                                "Catalog backed up via VACUUM INTO → {path}"
                                            )),
                                            Err(err) => this.set_error(err),
                                        }
                                        cx.notify();
                                    }),
                                )),
                        ),
                );
            }
        }

        el.child(
            div()
                .id("sb-open-full-settings")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(Palette::surface_elevated())
                .border_1()
                .border_color(Palette::border())
                .hover(|s| s.bg(Palette::hover_bg()))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(Palette::text())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings.settings_tab_mounted = true;
                    this.settings.settings_open = true;
                    this.library_view_active = false;
                    cx.notify();
                }))
                .child(lucide_icon(IconName::Settings, 12.5, Palette::muted()))
                .child("Open All Global Settings…"),
        )
    }

    pub(in crate::ui) fn render_organize_detail_real(
        &self,
        job: &JobRowSummary,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut cards = Vec::new();
        let qid = self.active_queue_id();
        if let Some(ov) = self.organize_ui.overview.as_ref() {
            let job_tags = ov.job_tags.get(&job.id).cloned().unwrap_or_default();
            if !job_tags.is_empty() {
                let jid_u = job.id.clone();
                let q_u = qid.clone();
                cards.push(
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
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Assigned Tags (click × to remove)"),
                        )
                        .child(div().flex().flex_wrap().gap(px(4.0)).children(
                            job_tags.into_iter().enumerate().map(|(i, t)| {
                                let j2 = jid_u.clone();
                                let q2 = q_u.clone();
                                let t2 = t.clone();
                                div()
                                    .id(SharedString::from(format!("jd-untag-{i}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .bg(Palette::accent_soft())
                                    .text_xs()
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Err(e) = this.backend.tab_untag_resource(&j2, &t2) {
                                            this.set_error(e);
                                        }
                                        this.refresh_organize_overview(&q2);
                                        cx.notify();
                                    }))
                                    .child(t)
                                    .child(lucide_icon(IconName::X, 10.0, Palette::accent_text()))
                            }),
                        ))
                        .into_any_element(),
                );
            }
        }
        if !job.source_path.starts_with("mock://") {
            let file_key_imp = job.source_path.clone();
            let file_key_emb = job.source_path.clone();
            let q_imp = qid.clone();
            let emb_tags = self
                .organize_ui
                .overview
                .as_ref()
                .and_then(|ov| ov.job_tags.get(&job.id))
                .cloned()
                .unwrap_or_default();
            let exif_ok = self.settings.optional_tools.exiftool_path.is_some();
            cards.push(
                sidebar_card()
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
                                    .child("ExifTool & Sidecar Metadata"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(if exif_ok {
                                        Palette::ok()
                                    } else {
                                        Palette::muted()
                                    })
                                    .child(if exif_ok {
                                        "ExifTool ready"
                                    } else {
                                        "FFmpeg fallback"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(modal_btn(
                                "org-jd-import-sidecar",
                                "Import Sidecar",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    let backend = this.backend.clone();
                                    let fk = file_key_imp.clone();
                                    let q = q_imp.clone();
                                    this.set_status("Importing sidecar metadata…");
                                    cx.notify();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.metadata_import_sidecar(
                                                    &fk,
                                                    crate::backend_ext::ConflictPolicy::Merge,
                                                )
                                            })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            match res {
                                                Ok(rep) => {
                                                    app.set_status(format!(
                                                        "Sidecar import ({}): {}",
                                                        rep.status, rep.message
                                                    ));
                                                    if !q.is_empty() {
                                                        app.refresh_organize_overview(&q);
                                                    }
                                                }
                                                Err(e) => app.set_error(e),
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            ))
                            .child(modal_btn(
                                "org-jd-write-embedded",
                                "Write Embedded",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    let backend = this.backend.clone();
                                    let fk = file_key_emb.clone();
                                    let tags_bg = emb_tags.clone();
                                    this.set_status("Writing embedded metadata (lossless)…");
                                    cx.notify();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.metadata_write_embedded(
                                                    &fk, &tags_bg, None, None,
                                                )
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
                            )),
                    )
                    .into_any_element(),
            );
        }
        cards
    }
}
