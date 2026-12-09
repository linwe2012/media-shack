use gpui_kit::component::Sizable;
use super::{tag_origin_badge, tag_origin_short};
use crate::backend_ext::{OrganizeOpKind, OrganizeOpProgress};
use crate::db::JobRowSummary;
use crate::models::{RemovalReason, TabOrganizeOverview, TrashPreviewPlan};
use crate::ui::app_shell::{format_bitrate, format_bytes_pub, format_thousands, MediaShackApp, SidebarTab};
use crate::ui::components::{checkbox, lucide_icon, modal_btn};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::Size as ComponentSize;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

impl MediaShackApp {
    // =========================================================================
    // THIS TAB — 1. Largest Files (virtualized uniform_list)
    // =========================================================================
    pub(in crate::ui) fn render_org_largest_pane(
        &self,
        qid: &str,
        rows: Arc<Vec<JobRowSummary>>,
        ov: Option<&TabOrganizeOverview>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut sorted_indices: Vec<usize> = (0..rows.len()).collect();
        sorted_indices.sort_unstable_by(|&a, &b| rows[b].input_bytes.cmp(&rows[a].input_bytes));
        let max_bytes = sorted_indices
            .first()
            .and_then(|&i| rows.get(i))
            .map(|r| r.input_bytes.max(1))
            .unwrap_or(1);
        let sel_ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let sel_bytes: u64 = rows
            .iter()
            .filter(|r| self.selected_ids.contains(&r.id))
            .map(|r| r.input_bytes)
            .sum();

        let qid_trash = qid.to_string();
        let sel_for_trash = sel_ids.clone();
        let sorted_arc = Arc::new(sorted_indices);
        let job_tags_arc: Arc<HashMap<String, Vec<String>>> =
            Arc::new(ov.map(|o| o.job_tags.clone()).unwrap_or_default());
        let item_count = sorted_arc.len();

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(8.0))
            .when(!sel_ids.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::accent_border())
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(format!(
                                    "{} selected · {}",
                                    format_thousands(sel_ids.len()),
                                    format_bytes_pub(sel_bytes)
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .child(modal_btn(
                                    "org-largest-fwd-sel",
                                    "Forward Selected to Transcode",
                                    true,
                                    cx.listener(|this, _, _, cx| {
                                        this.persist_selected_ids();
                                        this.forward_menu_open = true;
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    div()
                                        .id("org-largest-del-sel")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::danger())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            match this.backend.preview_tab_trash(
                                                Some(&qid_trash),
                                                &sel_for_trash,
                                                RemovalReason::QueueSpecificItems,
                                            ) {
                                                Ok(plan) => {
                                                    this.set_status(format!(
                                                        "Confirm delete: {} eligible ({}), {} blocked.",
                                                        plan.eligible_count,
                                                        format_bytes_pub(plan.total_bytes),
                                                        plan.blocked_count
                                                    ));
                                                    this.organize_ui.trash_preview = Some(plan);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }))
                                        .child("Delete Selected…"),
                                ),
                        ),
                )
            })
            .when_some(self.organize_ui.trash_preview.as_ref(), |d, plan| {
                d.child(self.render_org_trash_preview_card(plan, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    .child(
                        uniform_list(
                            "org-largest-list",
                            item_count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                let ordered_ids_arc: Arc<Vec<String>> = Arc::new(
                                    sorted_arc
                                        .iter()
                                        .filter_map(|&ix| rows.get(ix).map(|j| j.id.clone()))
                                        .collect(),
                                );
                                let mut out = Vec::with_capacity(range.len());
                                for pos in range {
                                    let Some(&row_ix) = sorted_arc.get(pos) else {
                                        continue;
                                    };
                                    let Some(job) = rows.get(row_ix) else {
                                        continue;
                                    };
                                    let is_selected =
                                        this.selected_job_id.as_deref() == Some(job.id.as_str());
                                    let is_checked = this.selected_ids.contains(&job.id);
                                    let ratio = ((job.input_bytes as f64) / (max_bytes as f64))
                                        .clamp(0.03, 1.0)
                                        as f32;
                                    let jid_chk = job.id.clone();
                                    let jid_sel = job.id.clone();
                                    let jid_ctx = job.id.clone();
                                    let ord_row = Arc::clone(&ordered_ids_arc);
                                    let ord_chk = Arc::clone(&ordered_ids_arc);
                                    let tags = job_tags_arc
                                        .get(&job.id)
                                        .cloned()
                                        .unwrap_or_default();
                                    let codec = if job.video_codec.is_empty() {
                                        "MEDIA".to_string()
                                    } else {
                                        job.video_codec.clone()
                                    };
                                    out.push(
                                        div()
                                            .id(SharedString::from(format!("org-lg-row-{pos}")))
                                            .relative()
                                            .overflow_hidden()
                                            .w_full()
                                            .h(px(52.0))
                                            .px(px(12.0))
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .border_b_1()
                                            .border_color(Palette::border())
                                            .cursor_pointer()
                                            .bg(if is_selected {
                                                Palette::accent_soft()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .when(!is_selected, |el| {
                                                el.hover(|s| s.bg(Palette::hover_bg()))
                                            })
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                    cx.stop_propagation();
                                                    this.open_tab_job_context_menu(
                                                        ev.position,
                                                        jid_ctx.clone(),
                                                        Some(row_ix),
                                                        cx,
                                                    );
                                                }),
                                            )
                                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                                if ev.modifiers().shift {
                                                    this.toggle_job_selection_with_shift(&jid_sel, true, &ord_row);
                                                }
                                                this.selected_job_id = Some(jid_sel.clone());
                                                this.selected_job_index = Some(row_ix);
                                                this.sidebar_tab = SidebarTab::JobDetails;
                                                this.sidebar_open = true;
                                                this.sync_inline_preview_for_selected(cx);
                                                cx.notify();
                                            }))
                                            // Accent-tinted full-height background fill indicating relative file size
                                            .child(
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .bottom_0()
                                                    .left_0()
                                                    .w(relative(ratio))
                                                    .bg(Palette::accent_bar_fill()),
                                            )
                                            .child(
                                                checkbox(
                                                    SharedString::from(format!("org-lg-chk-{pos}")),
                                                    is_checked,
                                                    cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.toggle_job_selection_with_shift(&jid_chk, ev.modifiers().shift, &ord_chk);
                                                        cx.notify();
                                                    }),
                                                )
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w(px(42.0))
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::muted())
                                                    .child(format!("#{}", pos + 1)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(3.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(8.0))
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(6.0))
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(Palette::text())
                                                                            .truncate()
                                                                            .child(
                                                                                job.filename_ref()
                                                                                    .to_string(),
                                                                            ),
                                                                    )
                                                                    .children(tags.into_iter().take(3).map(
                                                                        |t| {
                                                                            div()
                                                                                .flex_shrink_0()
                                                                                .px(px(5.0))
                                                                                .py(px(1.0))
                                                                                .rounded_full()
                                                                                .bg(Palette::accent_soft())
                                                                                .text_size(px(10.0))
                                                                                .text_color(
                                                                                    Palette::accent_text(),
                                                                                )
                                                                                .child(t)
                                                                        },
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .px(px(5.0))
                                                                    .py(px(1.0))
                                                                    .rounded(px(4.0))
                                                                    .bg(Palette::surface_elevated())
                                                                    .text_size(px(10.0))
                                                                    .text_color(Palette::muted())
                                                                    .child(codec),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .min_w_0()
                                                            .gap(px(8.0))
                                                            .text_size(px(11.0))
                                                            .text_color(Palette::muted())
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .flex_1()
                                                                    .child(
                                                                        job.source_rel_path.clone(),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .child(format!(
                                                                        "{} · {}",
                                                                        job.resolution_label(),
                                                                        format_bitrate(
                                                                            job.bitrate_mbps()
                                                                        )
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w(px(76.0))
                                                    .flex_shrink_0()
                                                    .text_right()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(format_bytes_pub(job.input_bytes)),
                                            ),
                                    );
                                }
                                out
                            }),
                        )
                        .track_scroll(&self.organize_ui.largest_scroll_handle)
                        .size_full(),
                    ),
            )
    }

    // =========================================================================
    // THIS TAB — 2. Duplicates & Similar
    // =========================================================================
    pub(in crate::ui) fn render_org_duplicates_pane(
        &self,
        qid: &str,
        rows: &[JobRowSummary],
        groups: &[crate::models::TabDedupeGroup],
        _ov: Option<&TabOrganizeOverview>,
        cx: &mut Context<Self>,
    ) -> Div {
        let org = &self.organize_ui;

        let protected_set: std::collections::HashSet<&str> = self
            .meta
            .as_ref()
            .map(|m| m.protected_sources.iter().map(String::as_str).collect())
            .unwrap_or_default();

        let recommended_ids: Vec<String> = groups
            .iter()
            .filter(|g| g.match_type.starts_with("Exact"))
            .flat_map(|g| g.items.iter())
            .filter(|it| {
                it.role == "trash" && !it.trashed && !protected_set.contains(it.path.as_str())
            })
            .map(|it| it.job_id.clone())
            .collect();

        let sel_ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let sel_bytes: u64 = rows
            .iter()
            .filter(|r| self.selected_ids.contains(&r.id))
            .map(|r| r.input_bytes)
            .sum();

        let qid_scan = qid.to_string();
        let qid_trash = qid.to_string();
        let rec_ids_click = recommended_ids.clone();
        let sel_for_trash = sel_ids.clone();
        let scanning = org.active_ops.contains_key(&OrganizeOpKind::TabDuplicates);

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(8.0))
            // Results summary header when groups are present (rules & cache live in the sidebar)
            .when(!groups.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(10.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .child(format!(
                                            "{} Exact / Similar Group{}",
                                            format_thousands(groups.len()),
                                            if groups.len() == 1 { "" } else { "s" }
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Exact copies can be bulk-selected safely; similar clips require review before Trashing."),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .when(!recommended_ids.is_empty(), |d| {
                                    d.child(modal_btn(
                                        "org-dup-sel-rec",
                                        format!("Select Recommended ({})", recommended_ids.len()),
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            for id in &rec_ids_click {
                                                this.selected_ids.insert(id.clone());
                                            }
                                            this.persist_selected_ids();
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .when(!sel_ids.is_empty(), |d| {
                                    d.child(modal_btn(
                                        "org-dup-trash-sel",
                                        format!(
                                            "Review Trash ({} · {})",
                                            sel_ids.len(),
                                            format_bytes_pub(sel_bytes)
                                        ),
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            match this.backend.preview_tab_trash(
                                                Some(&qid_trash),
                                                &sel_for_trash,
                                                RemovalReason::QueueDuplicateGroup,
                                            ) {
                                                Ok(plan) => {
                                                    this.organize_ui.trash_preview = Some(plan);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                }),
                        ),
                )
            })
            .when_some(org.active_ops.get(&OrganizeOpKind::TabDuplicates), |d, prog| {
                d.child(self.render_org_op_progress_banner(prog, cx))
            })
            .when_some(org.trash_preview.as_ref(), |d, plan| {
                d.child(self.render_org_trash_preview_card(plan, cx))
            })
            // Duplicate groups list (or empty-state scan CTA when empty)
            .child(
                div()
                    .id("org-dup-groups-scroll")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .when(groups.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .p(px(16.0))
                                .rounded(px(10.0))
                                .bg(Palette::surface())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child("No duplicate groups found yet"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Scan this tab for exact BLAKE3/SHA-256 and perceptual duplicates. Adjust scan rules or manage the hash cache in the sidebar."),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(modal_btn(
                                            "org-dup-scan",
                                            if scanning {
                                                "Scanning…"
                                            } else {
                                                "Scan Duplicates & Similar"
                                            },
                                            true,
                                            cx.listener(move |this, _, _, cx| {
                                                if this.organize_ui.active_ops.contains_key(&OrganizeOpKind::TabDuplicates) {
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
                                                        app.organize_ui.active_ops.remove(&OrganizeOpKind::TabDuplicates);
                                                        app.organize_ui.active_op_controls.remove(&OrganizeOpKind::TabDuplicates);
                                                        app.organize_ui.busy_scan = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::CatalogDuplicates);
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
                                        )),
                                ),
                        )
                    })
                    .children({
                        let dupe_ordered_ids: Arc<Vec<String>> = Arc::new(
                            groups
                                .iter()
                                .flat_map(|g| g.items.iter())
                                .filter(|it| !it.trashed && !protected_set.contains(it.path.as_str()))
                                .map(|it| it.job_id.clone())
                                .collect(),
                        );
                        groups.iter().enumerate().map(|(gi, grp)| {
                            let dupe_ord_grp = Arc::clone(&dupe_ordered_ids);
                        div()
                            .id(SharedString::from(format!("org-dg-{gi}")))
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
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(format!("Group #{}", gi + 1)),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.5))
                                                    .rounded_full()
                                                    .bg(Palette::accent_soft())
                                                    .text_color(Palette::accent_text())
                                                    .child(grp.match_type.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_color(Palette::muted())
                                            .child(format!("{} copies", grp.items.len())),
                                    ),
                            )
                            .children(grp.items.iter().enumerate().map(|(mi, item)| {
                                let is_prot = protected_set.contains(item.path.as_str());
                                let is_keep = mi == 0 || item.role == "keep" || is_prot;
                                let is_checked = self.selected_ids.contains(&item.job_id);
                                let can_select = !item.trashed && !is_prot;
                                let jid_chk = item.job_id.clone();
                                let jid_sel = item.job_id.clone();
                                let ord_row = Arc::clone(&dupe_ord_grp);
                                let ord_chk = Arc::clone(&dupe_ord_grp);
                                div()
                                    .id(SharedString::from(format!("org-dg-{gi}-m-{mi}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if is_keep {
                                        Palette::ok()
                                    } else {
                                        Palette::border()
                                    })
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                        if can_select && ev.modifiers().shift {
                                            this.toggle_job_selection_with_shift(&jid_sel, true, &ord_row);
                                        }
                                        this.selected_job_id = Some(jid_sel.clone());
                                        this.sidebar_tab = SidebarTab::JobDetails;
                                        this.sidebar_open = true;
                                        this.sync_inline_preview_for_selected(cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .min_w_0()
                                            .flex_1()
                                            .when(!item.trashed && !is_prot, |d| {
                                                d.child(
                                                    checkbox(
                                                        SharedString::from(format!(
                                                            "org-dg-chk-{gi}-{mi}"
                                                        )),
                                                        is_checked,
                                                        cx.listener(
                                                            move |this, ev: &ClickEvent, _, cx| {
                                                                cx.stop_propagation();
                                                                this.toggle_job_selection_with_shift(&jid_chk, ev.modifiers().shift, &ord_chk);
                                                                cx.notify();
                                                            },
                                                        ),
                                                    )
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    ),
                                                )
                                            })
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
                                                            .truncate()
                                                            .child(item.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(Palette::muted())
                                                            .truncate()
                                                            .child(item.path.clone()),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_shrink_0()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(format_bytes_pub(item.input_bytes)),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.5))
                                                    .rounded_full()
                                                    .bg(if item.trashed {
                                                        Palette::surface_elevated()
                                                    } else if is_prot {
                                                        Palette::accent_soft()
                                                    } else if is_keep {
                                                        Palette::ok_soft()
                                                    } else {
                                                        Palette::warn_soft()
                                                    })
                                                    .text_color(if item.trashed {
                                                        Palette::muted()
                                                    } else if is_prot {
                                                        Palette::accent_text()
                                                    } else if is_keep {
                                                        Palette::ok()
                                                    } else {
                                                        Palette::warn()
                                                    })
                                                    .child(if item.trashed {
                                                        "Trashed"
                                                    } else if is_prot {
                                                        "Protected ★"
                                                    } else if is_keep {
                                                        "Keep"
                                                    } else {
                                                        "Redundant"
                                                    }),
                                            ),
                                    )
                            }))
                    }).collect::<Vec<_>>()})
                    .overflow_y_scrollbar(),
            )
    }

    pub(in crate::ui) fn render_org_trash_preview_card(
        &self,
        plan: &TrashPreviewPlan,
        cx: &mut Context<Self>,
    ) -> Div {
        let pid = plan.plan_id.clone();
        let eligible = plan.eligible_count;
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(9.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::warn())
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::warn())
                            .child(format!(
                                "Dry-Run Trash Plan: {} eligible ({}) · {} protected/blocked",
                                plan.eligible_count,
                                format_bytes_pub(plan.total_bytes),
                                plan.blocked_count
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .when(eligible > 0 && plan.trash_supported, |d| {
                                d.child(modal_btn(
                                    "org-pane-exec-trash",
                                    "Move Eligible to OS Trash",
                                    true,
                                    cx.listener(move |this, _, _, cx| {
                                        match this.backend.execute_tab_trash_plan(&pid) {
                                            Ok(res) => {
                                                this.organize_ui.trash_preview = None;
                                                this.selected_ids.clear();
                                                this.last_checked_anchor = None;
                                                this.persist_selected_ids();
                                                this.set_status(format!(
                                                    "Moved {} file(s) to OS Trash ({} failed).",
                                                    res.moved_count, res.failed_count
                                                ));
                                                this.reload_meta_only(cx);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                            })
                            .child(modal_btn(
                                "org-pane-cancel-trash",
                                "Dismiss",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.trash_preview = None;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .when_some(plan.trash_support_error.as_ref(), |d, err| {
                d.child(div().text_color(Palette::danger()).child(err.clone()))
            })
    }

    // =========================================================================
    // THIS TAB — 3. Watermarks & Tags
    // =========================================================================
    pub(in crate::ui) fn render_org_watermarks_pane(
        &self,
        qid: &str,
        rows: &[JobRowSummary],
        ov: Option<&TabOrganizeOverview>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let org = &self.organize_ui;
        let hits = ov.map(|o| o.ocr_detections.as_slice()).unwrap_or(&[]);
        let job_tags = ov.map(|o| &o.job_tags);
        let job_tag_sources = ov.map(|o| &o.job_tag_sources);
        let qid_ocr = qid.to_string();
        let qid_sug = qid.to_string();
        let qid_batch = qid.to_string();
        let batch_ids: Vec<String> = if !self.selected_ids.is_empty() {
            self.selected_ids.iter().cloned().collect()
        } else {
            rows.iter().map(|r| r.id.clone()).collect()
        };

        div()
            .id("org-wm-pane-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .justify_between()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(4.0))
                            .min_w(px(220.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Watermark Extraction & Tagging"),
                                    )
                                    .when_some(self.settings.ocr_engine.as_ref(), |d, eng| {
                                        let is_fallback = eng.active_engine == "heuristic_only";
                                        d.child(
                                            div()
                                                .min_w_0()
                                                .max_w_full()
                                                .truncate()
                                                .px(px(6.0))
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(if is_fallback {
                                                    Palette::warn_soft()
                                                } else {
                                                    Palette::ok_soft()
                                                })
                                                .text_size(px(10.0))
                                                .text_color(if is_fallback {
                                                    Palette::warn()
                                                } else {
                                                    Palette::ok()
                                                })
                                                .child(format!("OCR: {}", eng.active_engine_label)),
                                        )
                                    })
                                    .when_some(self.settings.vision_engine.as_ref(), |d, eng| {
                                        let is_neural = eng.active_engine == "rust_ai";
                                        d.child(
                                            div()
                                                .min_w_0()
                                                .max_w_full()
                                                .truncate()
                                                .px(px(6.0))
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(if is_neural {
                                                    Palette::accent_soft()
                                                } else {
                                                    Palette::surface_elevated()
                                                })
                                                .text_size(px(10.0))
                                                .text_color(if is_neural {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .child(format!(
                                                    "Tag Matching: {}",
                                                    eng.active_engine_label
                                                )),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Scans watermarks & learns from tags you assign to suggest matching tags for related videos."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(modal_btn(
                                "org-wm-suggest",
                                if org.active_ops.contains_key(&OrganizeOpKind::TagSuggestions) {
                                    "Suggesting…"
                                } else {
                                    "Suggest Tags"
                                },
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if this.organize_ui.active_ops.contains_key(&OrganizeOpKind::TagSuggestions) {
                                        return;
                                    }
                                    this.organize_ui.busy_ai = true;
                                    let (prog_shared, in_flight) = this.start_organize_op_poller(
                                        OrganizeOpProgress::initial(
                                            OrganizeOpKind::TagSuggestions,
                                            "Suggesting tags",
                                            "Preparing files",
                                        ),
                                        cx,
                                    );
                                    this.set_status("Generating learned tag suggestions…");
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let q = qid_sug.clone();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.tab_suggest_tags_with_progress(
                                                    &q,
                                                    true,
                                                    Some(prog_shared),
                                                )
                                            })
                                            .await;
                                        in_flight.store(false, Ordering::Relaxed);
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.active_ops.remove(&OrganizeOpKind::TagSuggestions);
                                            app.organize_ui.busy_ai = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::Watermarks)
                                                || app.organize_ui.active_ops.contains_key(&OrganizeOpKind::Faces);
                                            match res {
                                                Ok(sugs) => {
                                                    app.set_status(format!(
                                                        "Generated {} tag suggestion(s).",
                                                        sugs.len()
                                                    ));
                                                    app.organize_ui.tag_suggestions = sugs;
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
                                "org-wm-extract",
                                if org.active_ops.contains_key(&OrganizeOpKind::Watermarks) {
                                    "Extracting…"
                                } else {
                                    "Extract AI Tags"
                                },
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    if this.organize_ui.active_ops.contains_key(&OrganizeOpKind::Watermarks) {
                                        return;
                                    }
                                    this.organize_ui.busy_ai = true;
                                    let cancel_flag = Arc::new(AtomicBool::new(false));
                                    let pause_flag = Arc::new(AtomicBool::new(false));
                                    this.organize_ui.active_op_controls.insert(
                                        OrganizeOpKind::Watermarks,
                                        (cancel_flag.clone(), pause_flag.clone()),
                                    );
                                    let (prog_shared, in_flight) = this.start_organize_op_poller(
                                        OrganizeOpProgress::initial(
                                            OrganizeOpKind::Watermarks,
                                            "Extracting AI tags",
                                            "Running OCR + SigLIP 2 visual tagging",
                                        ),
                                        cx,
                                    );
                                    this.set_status("Extracting OCR watermarks & SigLIP 2 visual tags…");
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let q = qid_ocr.clone();
                                    let q2 = qid_ocr.clone();
                                    let cancel_chk = cancel_flag.clone();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.tab_extract_watermarks_with_progress(
                                                    &q,
                                                    Some(prog_shared),
                                                    Some(cancel_flag),
                                                    Some(pause_flag),
                                                )
                                            })
                                            .await;
                                        in_flight.store(false, Ordering::Relaxed);
                                        let was_canceled = cancel_chk.load(Ordering::Relaxed);
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.active_ops.remove(&OrganizeOpKind::Watermarks);
                                            app.organize_ui.active_op_controls.remove(&OrganizeOpKind::Watermarks);
                                            app.organize_ui.busy_ai = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::TagSuggestions)
                                                || app.organize_ui.active_ops.contains_key(&OrganizeOpKind::Faces);
                                            app.organize_ui.ocr_completed = true;
                                            match res {
                                                Ok((ocr_n, vis_n)) => {
                                                    if was_canceled {
                                                        app.set_status(format!(
                                                            "AI tag extraction stopped ({ocr_n} OCR, {vis_n} visual tag(s) saved)."
                                                        ));
                                                    } else {
                                                        app.set_status(format!(
                                                            "Extracted {ocr_n} watermark(s) and {vis_n} visual tag candidate(s)."
                                                        ));
                                                    }
                                                    app.refresh_organize_overview(&q2);
                                                }
                                                Err(e) => app.set_error(e),
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            )),
                    ),
            )
            .when_some(org.active_ops.get(&OrganizeOpKind::Watermarks), |d, prog| {
                d.child(self.render_org_op_progress_banner(prog, cx))
            })
            .when_some(org.active_ops.get(&OrganizeOpKind::TagSuggestions), |d, prog| {
                d.child(self.render_org_op_progress_banner(prog, cx))
            })
            // AI-Extracted Visual Candidate Tags (Review to teach Suggest Tags)
            .when_some(
                ov.filter(|o| !o.candidate_tags.is_empty()),
                |d, ov_cands| {
                    let q_cand = qid.to_string();
                    d.child(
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
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "AI-Extracted Visual Tags · Review to Teach ({})",
                                        ov_cands.candidate_tags.len()
                                    )),
                            )
                            .children(ov_cands.candidate_tags.iter().take(40).enumerate().map(
                                |(i, cand)| {
                                    let aid_acc = cand.asset_id.clone();
                                    let tag_acc = cand.tag_name.clone();
                                    let aid_dis = cand.asset_id.clone();
                                    let tag_dis = cand.tag_name.clone();
                                    let q_acc = q_cand.clone();
                                    let q_dis = q_cand.clone();
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .bg(Palette::canvas())
                                        .text_xs()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::text())
                                                        .child(cand.tag_name.clone()),
                                                )
                                                .child({
                                                    let (lbl, bg, fg) = tag_origin_badge(&cand.source);
                                                    div()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(bg)
                                                        .text_size(px(10.0))
                                                        .text_color(fg)
                                                        .child(lbl)
                                                })
                                                .child(
                                                    div()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(Palette::accent_soft())
                                                        .text_color(Palette::accent_text())
                                                        .child(format!(
                                                            "{:.0}%",
                                                            cand.confidence * 100.0
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(Palette::muted())
                                                        .truncate()
                                                        .child(cand.filename.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap(px(4.0))
                                                .flex_shrink_0()
                                                .child(modal_btn(
                                                    SharedString::from(format!(
                                                        "org-vis-cand-acc-{i}"
                                                    )),
                                                    "Accept",
                                                    true,
                                                    cx.listener(move |this, _, _, cx| {
                                                        match this
                                                            .backend
                                                            .accept_candidate_tag(&aid_acc, &tag_acc)
                                                        {
                                                            Ok(()) => {
                                                                this.set_status(format!(
                                                                    "Accepted tag \"{tag_acc}\"."
                                                                ));
                                                                this.refresh_organize_overview(
                                                                    &q_acc,
                                                                );
                                                            }
                                                            Err(e) => this.set_error(e),
                                                        }
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(modal_btn(
                                                    SharedString::from(format!(
                                                        "org-vis-cand-dis-{i}"
                                                    )),
                                                    "Dismiss",
                                                    false,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) = this.backend.dismiss_candidate_tag(
                                                            &aid_dis, &tag_dis,
                                                        ) {
                                                            this.set_error(e);
                                                        }
                                                        this.refresh_organize_overview(&q_dis);
                                                        cx.notify();
                                                    }),
                                                )),
                                        )
                                },
                            )),
                    )
                },
            )
            // Learned Tag Suggestions
            .when(!org.tag_suggestions.is_empty(), |d| {
                let q_s = qid.to_string();
                d.child(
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
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(format!(
                                    "Suggested Tags · Learned from Your Tags ({})",
                                    org.tag_suggestions.len()
                                )),
                        )
                        .children(org.tag_suggestions.iter().take(20).enumerate().map(|(i, s)| {
                            let tag_acc = s.tag_name.clone();
                            let tag_dis = s.tag_name.clone();
                            let aid_dis = s.asset_id.clone();
                            let fpath = s.path.clone();
                            let q2 = q_s.clone();
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .flex_1()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::text())
                                                        .child(s.tag_name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(Palette::ok_soft())
                                                        .text_size(px(10.0))
                                                        .text_color(Palette::ok())
                                                        .child("Learned"),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(Palette::ok_soft())
                                                        .text_color(Palette::ok())
                                                        .child(format!("{:.0}%", s.score * 100.0)),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(Palette::muted())
                                                        .truncate()
                                                        .child(s.filename.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .truncate()
                                                .child(s.reason.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .child(modal_btn(
                                            SharedString::from(format!("org-wm-acc-{i}")),
                                            "Accept",
                                            true,
                                            cx.listener(move |this, _, _, cx| {
                                                let job_id = this.active_rows().and_then(|rs| {
                                                    rs.iter()
                                                        .find(|r| r.source_path == fpath)
                                                        .map(|r| r.id.clone())
                                                });
                                                if let Some(jid) = job_id {
                                                    if let Err(e) = this.backend.tab_tag_resources_with_source(
                                                        std::slice::from_ref(&jid),
                                                        std::slice::from_ref(&tag_acc),
                                                        "ai_suggested",
                                                    ) {
                                                        this.set_error(e);
                                                    } else {
                                                        this.organize_ui.tag_suggestions.retain(|x| {
                                                            !(x.path == fpath && x.tag_name == tag_acc)
                                                        });
                                                    }
                                                    this.refresh_organize_overview(&q2);
                                                    cx.notify();
                                                }
                                            }),
                                        ))
                                        .child(modal_btn(
                                            SharedString::from(format!("org-wm-dis-{i}")),
                                            "Dismiss",
                                            false,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Err(e) = this
                                                    .backend
                                                    .dismiss_tag_suggestion(&aid_dis, &tag_dis)
                                                {
                                                    this.set_error(e);
                                                } else {
                                                    this.organize_ui.tag_suggestions.retain(|x| {
                                                        !(x.asset_id == aid_dis && x.tag_name == tag_dis)
                                                    });
                                                }
                                                cx.notify();
                                            }),
                                        )),
                                )
                        })),
                )
            })
            // Detected Watermarks
            .child(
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
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child(format!("Detected Watermarks & Text ({})", hits.len())),
                    )
                    .when(hits.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("No watermarks extracted for these files yet. Click \"Extract Watermarks\" above or apply custom tags below."),
                        )
                    })
                    .children(hits.iter().take(40).enumerate().map(|(i, h)| {
                        let suggested = h
                            .suggested_creator_tag
                            .clone()
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| {
                                if !h.normalized_text.is_empty() {
                                    h.normalized_text.clone()
                                } else {
                                    h.raw_text.clone()
                                }
                            });
                        let hpath = h.path.clone();
                        let q2 = qid.to_string();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(Palette::canvas())
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(if !h.normalized_text.is_empty() {
                                                        h.normalized_text.clone()
                                                    } else {
                                                        h.raw_text.clone()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded_full()
                                                    .bg(Palette::ok_soft())
                                                    .text_color(Palette::ok())
                                                    .child(format!("{:.0}%", h.confidence * 100.0)),
                                            )
                                            .child({
                                                let (badge_lbl, badge_bg, badge_fg) = if h.classification == "watermark" {
                                                    ("OCR Watermark", Palette::warn_soft(), Palette::warn())
                                                } else if h.classification == "subtitle" {
                                                    ("OCR Subtitle", Palette::surface_elevated(), Palette::muted())
                                                } else {
                                                    ("OCR Text", Palette::surface_elevated(), Palette::muted())
                                                };
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(badge_bg)
                                                    .text_size(px(10.0))
                                                    .text_color(badge_fg)
                                                    .child(badge_lbl)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(format!("{} @ {:.1}s", h.path, h.timestamp_secs)),
                                    ),
                            )
                            .when(!suggested.is_empty(), |d| {
                                let lbl = format!("Tag \"{suggested}\"");
                                d.child(modal_btn(
                                    SharedString::from(format!("org-wm-tag-{i}")),
                                    lbl,
                                    true,
                                    cx.listener(move |this, _, _, cx| {
                                        let job_id = this.active_rows().and_then(|rs| {
                                            rs.iter()
                                                .find(|r| r.source_path == hpath)
                                                .map(|r| r.id.clone())
                                        });
                                        if let Some(jid) = job_id {
                                            match this.backend.tab_tag_resources_with_source(
                                                std::slice::from_ref(&jid),
                                                std::slice::from_ref(&suggested),
                                                "ocr_watermark",
                                            ) {
                                                Ok(_) => {
                                                    this.set_status(format!(
                                                        "Tagged file with \"{suggested}\"."
                                                    ));
                                                    this.refresh_organize_overview(&q2);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }
                                    }),
                                ))
                            })
                    })),
            )
            // Collection Files & Tags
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
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Collection Files & Tags ({})",
                                        format_thousands(rows.len())
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .w(px(210.0))
                                            .child(Input::new(&org.tag_input).with_size(ComponentSize::XSmall)),
                                    )
                                    .child(modal_btn(
                                        "org-wm-batch-tag",
                                        if self.selected_ids.is_empty() {
                                            "Tag All"
                                        } else {
                                            "Tag Selected"
                                        },
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            let raw =
                                                this.organize_ui.tag_input.read(cx).value().to_string();
                                            let tags: Vec<String> = raw
                                                .split(',')
                                                .map(|s| s.trim().to_string())
                                                .filter(|s| !s.is_empty())
                                                .collect();
                                            if tags.is_empty() {
                                                this.set_error("Enter one or more comma-separated tags first.");
                                                cx.notify();
                                                return;
                                            }
                                            match this.backend.tab_tag_resources(&batch_ids, &tags) {
                                                Ok(n) => {
                                                    this.set_status(format!("Applied {n} tag assignment(s)."));
                                                    this.refresh_organize_overview(&qid_batch);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .children(rows.iter().take(60).enumerate().map(|(i, j)| {
                        let tags = job_tags
                            .and_then(|m| m.get(&j.id))
                            .cloned()
                            .unwrap_or_default();
                        let jid_sel = j.id.clone();
                        let q_untag = qid.to_string();
                        div()
                            .id(SharedString::from(format!("org-wm-file-{i}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(Palette::canvas())
                            .border_1()
                            .border_color(if self.selected_job_id.as_deref() == Some(j.id.as_str()) {
                                Palette::accent_border()
                            } else {
                                Palette::border()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_job_id = Some(jid_sel.clone());
                                this.sidebar_tab = SidebarTab::JobDetails;
                                this.sidebar_open = true;
                                this.sync_inline_preview_for_selected(cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .flex_1()
                                    .child(j.filename_ref().to_string()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .flex_shrink_0()
                                    .children(tags.into_iter().enumerate().map(|(ti, t)| {
                                        let jid_u = j.id.clone();
                                        let q_u = q_untag.clone();
                                        let t_u = t.clone();
                                        let src = job_tag_sources
                                            .and_then(|m| m.get(&j.id))
                                            .and_then(|tm| tm.get(&t))
                                            .map(String::as_str)
                                            .unwrap_or("manual");
                                        let (_, pill_bg, pill_fg) = tag_origin_badge(src);
                                        let pill_label = if src == "manual" {
                                            t.clone()
                                        } else {
                                            format!("{} · {t}", tag_origin_short(src))
                                        };
                                        div()
                                            .id(SharedString::from(format!("org-wm-ut-{i}-{ti}")))
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .px(px(6.0))
                                            .py(px(1.5))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .bg(pill_bg)
                                            .text_size(px(10.5))
                                            .text_color(pill_fg)
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                if let Err(e) = this.backend.tab_untag_resource(&jid_u, &t_u) {
                                                    this.set_error(e);
                                                }
                                                this.refresh_organize_overview(&q_u);
                                                cx.notify();
                                            }))
                                            .child(pill_label)
                                            .child(lucide_icon(
                                                IconName::X,
                                                9.5,
                                                pill_fg,
                                            ))
                                    })),
                            )
                    })),
            )
            .overflow_y_scrollbar()
    }

}
