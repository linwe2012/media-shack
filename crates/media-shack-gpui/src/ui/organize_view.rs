use super::app_shell::{format_bytes_pub, lucide_icon, MediaShackApp};
use crate::db::JobRowSummary;
use crate::duplicates::DuplicateGroup;
use crate::intelligence::{FaceObservationRecord, TagSuggestionRecord};
use crate::models::{
    MoveByTagResult, QueueTab, RemovalReason, TabOrganizeOverview, TrashPreviewPlan,
};
use crate::ui::palette::modal_btn;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub struct OrganizeUiState {
    pub also_sha256: bool,
    pub include_perceptual: bool,
    pub similarity_pct: f64,
    pub busy_scan: bool,
    pub busy_ai: bool,
    pub overview: Option<TabOrganizeOverview>,
    pub overview_queue_id: Option<String>,
    pub tag_suggestions: Vec<TagSuggestionRecord>,
    pub trash_preview: Option<TrashPreviewPlan>,
    pub move_copy_only: bool,
    pub move_preserve_subfolders: bool,
    pub move_preview: Option<MoveByTagResult>,
    pub confirm_purge_biometrics: bool,
    pub expanded_face_group_id: Option<String>,
    pub expanded_face_observations: Vec<FaceObservationRecord>,
    pub merge_face_source_id: Option<String>,
    pub catalog_dup_filter: &'static str,
    pub catalog_dup_groups: Vec<DuplicateGroup>,
    pub catalog_dup_keeper_by_group: std::collections::HashMap<String, String>,
    pub tag_input: Entity<InputState>,
    pub face_label_input: Entity<InputState>,
    pub move_tag_input: Entity<InputState>,
    pub move_dest_input: Entity<InputState>,
}

impl OrganizeUiState {
    pub fn new(window: &mut Window, cx: &mut Context<MediaShackApp>) -> Self {
        let tag_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Comma-separated tags (e.g. travel, favorite)"));
        let face_label_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Person name (e.g. Alice)"));
        let move_tag_input = cx.new(|cx| InputState::new(window, cx).placeholder("Tag name to filter"));
        let move_dest_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Destination folder path"));
        Self {
            also_sha256: false,
            include_perceptual: true,
            similarity_pct: 88.0,
            busy_scan: false,
            busy_ai: false,
            overview: None,
            overview_queue_id: None,
            tag_suggestions: Vec::new(),
            trash_preview: None,
            move_copy_only: false,
            move_preserve_subfolders: true,
            move_preview: None,
            confirm_purge_biometrics: false,
            expanded_face_group_id: None,
            expanded_face_observations: Vec::new(),
            merge_face_source_id: None,
            catalog_dup_filter: "all",
            catalog_dup_groups: Vec::new(),
            catalog_dup_keeper_by_group: std::collections::HashMap::new(),
            tag_input,
            face_label_input,
            move_tag_input,
            move_dest_input,
        }
    }
}

impl MediaShackApp {
    pub(super) fn refresh_organize_overview(&mut self, queue_id: &str) {
        if let Ok(ov) = self.backend.tab_get_organize_overview(queue_id) {
            self.organize_ui.overview = Some(ov);
            self.organize_ui.overview_queue_id = Some(queue_id.to_string());
        }
    }

    pub(super) fn render_organize_setup_real(
        &self,
        el: Stateful<Div>,
        active_tab: Option<QueueTab>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(tab) = active_tab else {
            return el;
        };
        let qid = tab.id.clone();
        let groups = self
            .meta
            .as_ref()
            .and_then(|m| m.tab_dedupe_groups.get(&tab.id))
            .cloned()
            .unwrap_or_default();
        let org = &self.organize_ui;
        let sel_ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let trash_candidates: Vec<String> = groups
            .iter()
            .flat_map(|g| {
                g.items
                    .iter()
                    .enumerate()
                    .filter(|(i, it)| !it.trashed && (*i > 0 || it.role == "trash"))
                    .map(|(_, it)| it.job_id.clone())
            })
            .collect();

        let qid_scan = qid.clone();
        let qid_ocr = qid.clone();
        let qid_sug = qid.clone();
        let qid_face = qid.clone();
        let qid_mv_prev = qid.clone();
        let qid_mv_exec = qid.clone();
        let qid_trash_prev = qid.clone();

        el
            // 1. Deduplication & Guarded OS Trash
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
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(IconName::Copy, 12.5, Palette::accent_text()))
                                    .child("Duplicate Scan & Guarded Trash"),
                            )
                            .child(
                                div()
                                    .text_color(Palette::accent_text())
                                    .child(format!("{} group(s)", groups.len())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(org_toggle(
                                "org-sha256",
                                "Exact + SHA-256",
                                org.also_sha256,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.also_sha256 = !this.organize_ui.also_sha256;
                                    cx.notify();
                                }),
                            ))
                            .child(org_toggle(
                                "org-perceptual",
                                &format!("Perceptual ({:.0}%)", org.similarity_pct),
                                org.include_perceptual,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.include_perceptual = !this.organize_ui.include_perceptual;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(modal_btn(
                                "org-run-dedupe",
                                if org.busy_scan { "Scanning…" } else { "Run Duplicate Scan" },
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    if this.organize_ui.busy_scan {
                                        return;
                                    }
                                    this.organize_ui.busy_scan = true;
                                    this.set_status("Scanning files for exact & perceptual duplicates…");
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let q = qid_scan.clone();
                                    let sha = this.organize_ui.also_sha256;
                                    let perc = this.organize_ui.include_perceptual;
                                    let sim = this.organize_ui.similarity_pct;
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.run_tab_dedupe_scan(&q, sha, perc, Some(sim))
                                            })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.busy_scan = false;
                                            match res {
                                                Ok(gs) => app.set_status(format!(
                                                    "Duplicate scan complete: {} group(s) found.",
                                                    gs.len()
                                                )),
                                                Err(e) => app.set_error(e),
                                            }
                                            app.reload_meta_only(cx);
                                        });
                                    })
                                    .detach();
                                }),
                            ))
                            .child(modal_btn(
                                "org-catalog-dedupe",
                                "Catalog-Wide Scan",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    if this.organize_ui.busy_scan {
                                        return;
                                    }
                                    this.organize_ui.busy_scan = true;
                                    this.set_status("Running catalog-wide duplicate scan…");
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let sha = this.organize_ui.also_sha256;
                                    let perc = this.organize_ui.include_perceptual;
                                    let kind_opt = match this.organize_ui.catalog_dup_filter {
                                        "exact" => Some("exact".to_string()),
                                        "perceptual" => Some("perceptual".to_string()),
                                        _ => None,
                                    };
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                let sum = backend.duplicates_run_scan(sha, perc)?;
                                                let gs = backend.duplicates_list_groups(kind_opt.as_deref())?;
                                                Ok::<_, String>((sum, gs))
                                            })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.busy_scan = false;
                                            match res {
                                                Ok((sum, gs)) => {
                                                    app.set_status(format!(
                                                        "Catalog duplicates: {} exact group(s), {} perceptual pair(s).",
                                                        sum.exact_groups_found, sum.perceptual_pairs_found
                                                    ));
                                                    app.organize_ui.catalog_dup_groups = gs;
                                                }
                                                Err(e) => app.set_error(e),
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            ))
                            .when(!trash_candidates.is_empty(), |d| {
                                let t_ids = trash_candidates.clone();
                                d.child(modal_btn(
                                    "org-prev-trash",
                                    "Preview Trash Plan",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        match this.backend.preview_tab_trash(
                                            Some(&qid_trash_prev),
                                            &t_ids,
                                            RemovalReason::QueueDuplicateGroup,
                                        ) {
                                            Ok(plan) => {
                                                this.set_status(format!(
                                                    "Trash plan ready: {} eligible ({}), {} protected/blocked.",
                                                    plan.eligible_count,
                                                    format_bytes_pub(plan.total_bytes),
                                                    plan.blocked_count
                                                ));
                                                this.organize_ui.trash_preview = Some(plan);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                            }),
                    )
                    .when_some(org.trash_preview.as_ref(), |d, plan| {
                        let pid = plan.plan_id.clone();
                        let eligible = plan.eligible_count;
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::warn())
                                .text_xs()
                                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(Palette::warn()).child(format!(
                                    "Dry-Run Trash Plan: {} file(s) · {} · {} blocked",
                                    plan.eligible_count,
                                    format_bytes_pub(plan.total_bytes),
                                    plan.blocked_count
                                )))
                                .when_some(plan.trash_support_error.as_ref(), |d2, err| {
                                    d2.child(div().text_color(Palette::danger()).child(err.clone()))
                                })
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(6.0))
                                        .when(eligible > 0 && plan.trash_supported, |d2| {
                                            d2.child(modal_btn(
                                                "org-exec-trash",
                                                "Move Eligible to OS Trash",
                                                true,
                                                cx.listener(move |this, _, _, cx| {
                                                    match this.backend.execute_tab_trash_plan(&pid) {
                                                        Ok(res) => {
                                                            this.organize_ui.trash_preview = None;
                                                            this.set_status(format!(
                                                                "Moved {} duplicate copy(ies) to OS Trash ({} failed).",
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
                                            "org-cancel-trash",
                                            "Dismiss",
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.organize_ui.trash_preview = None;
                                                cx.notify();
                                            }),
                                        )),
                                ),
                        )
                    })
                    .when(!org.catalog_dup_groups.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child(format!("Catalog Duplicate Groups ({})", org.catalog_dup_groups.len())),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap(px(4.0))
                                                .children([("all", "All"), ("exact", "Exact"), ("perceptual", "Perceptual")].into_iter().map(|(k, lbl)| {
                                                    let on = org.catalog_dup_filter == k;
                                                    modal_btn(
                                                        SharedString::from(format!("org-cdup-flt-{k}")),
                                                        lbl,
                                                        on,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.organize_ui.catalog_dup_filter = k;
                                                            let kind = if k == "all" { None } else { Some(k) };
                                                            if let Ok(gs) = this.backend.duplicates_list_groups(kind) {
                                                                this.organize_ui.catalog_dup_groups = gs;
                                                            }
                                                            cx.notify();
                                                        }),
                                                    )
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("org-cdup-scroll")
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .max_h(px(240.0))
                                        .children(org.catalog_dup_groups.iter().enumerate().map(|(gi, grp)| {
                                            let selected_keeper: Option<String> = org
                                                .catalog_dup_keeper_by_group
                                                .get(&grp.group_id)
                                                .filter(|cid| grp.members.iter().any(|m| &m.entry.asset_id == *cid))
                                                .cloned()
                                                .or_else(|| grp.members.iter().find(|m| m.suggested_keep).map(|m| m.entry.asset_id.clone()))
                                                .or_else(|| grp.members.first().map(|m| m.entry.asset_id.clone()));
                                            let other_ids: Vec<String> = grp
                                                .members
                                                .iter()
                                                .filter(|m| selected_keeper.as_deref() != Some(m.entry.asset_id.as_str()))
                                                .map(|m| m.entry.asset_id.clone())
                                                .collect();
                                            let merge_target = if other_ids.is_empty() { None } else { selected_keeper.clone() };
                                            let group_id_for_pick = grp.group_id.clone();
                                            div()
                                                .id(SharedString::from(format!("org-cdup-g-{gi}")))
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.0))
                                                .p(px(6.0))
                                                .rounded(px(6.0))
                                                .bg(Palette::surface_elevated())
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
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Palette::text())
                                                                .truncate()
                                                                .child(format!(
                                                                    "{} · {:.0}% · {} files",
                                                                    grp.match_kind,
                                                                    grp.confidence * 100.0,
                                                                    grp.members.len()
                                                                )),
                                                        )
                                                        .when_some(merge_target, |b, keeper| {
                                                            let others = other_ids.clone();
                                                            b.child(modal_btn(
                                                                SharedString::from(format!("org-cdup-mtag-{gi}")),
                                                                "Merge Tags → Selected Keeper",
                                                                false,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    match this.backend.duplicates_merge_tags(&others, &keeper) {
                                                                        Ok(n) => this.set_status(format!("Merged {n} tag(s) into selected keeper.")),
                                                                        Err(e) => this.set_error(e),
                                                                    }
                                                                    cx.notify();
                                                                }),
                                                            ))
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.0))
                                                        .children(grp.members.iter().enumerate().map(|(mi, m)| {
                                                            let is_keeper = selected_keeper.as_deref() == Some(m.entry.asset_id.as_str());
                                                            let gid = group_id_for_pick.clone();
                                                            let aid = m.entry.asset_id.clone();
                                                            div()
                                                                .id(SharedString::from(format!("org-cdup-m-{gi}-{mi}")))
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(6.0))
                                                                .px(px(6.0))
                                                                .py(px(3.0))
                                                                .rounded(px(4.0))
                                                                .cursor_pointer()
                                                                .bg(if is_keeper { Palette::accent_soft() } else { Palette::canvas() })
                                                                .border_1()
                                                                .border_color(if is_keeper { Palette::accent_border() } else { Palette::border() })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.organize_ui.catalog_dup_keeper_by_group.insert(gid.clone(), aid.clone());
                                                                    cx.notify();
                                                                }))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(5.0))
                                                                        .min_w_0()
                                                                        .flex_1()
                                                                        .child(
                                                                            div()
                                                                                .flex_shrink_0()
                                                                                .px(px(5.0))
                                                                                .py(px(1.0))
                                                                                .rounded(px(4.0))
                                                                                .bg(if is_keeper { Palette::accent() } else { Palette::surface_elevated() })
                                                                                .text_color(if is_keeper { Palette::canvas() } else { Palette::muted() })
                                                                                .child(if is_keeper { "Keeper" } else { "Pick" }),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_color(Palette::text())
                                                                                .truncate()
                                                                                .child(m.entry.path.clone()),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(4.0))
                                                                        .flex_shrink_0()
                                                                        .text_color(Palette::muted())
                                                                        .when(m.suggested_keep, |s| {
                                                                            s.child(
                                                                                div()
                                                                                    .px(px(4.0))
                                                                                    .py(px(1.0))
                                                                                    .rounded(px(4.0))
                                                                                    .bg(Palette::ok_soft())
                                                                                    .text_color(Palette::ok())
                                                                                    .child("Suggested"),
                                                                            )
                                                                        })
                                                                        .child(format_bytes_pub(m.entry.size_bytes)),
                                                                )
                                                        })),
                                                )
                                        }))
                                        .overflow_y_scrollbar(),
                                ),
                        )
                    }),
            )
            // 2. Tagging, Watermark OCR & People / Faces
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
                            .text_color(Palette::text())
                            .child(lucide_icon(IconName::Tag, 12.5, Palette::accent_text()))
                            .child("Tags, OCR Watermarks & People"),
                    )
                    .child(Input::new(&org.tag_input).with_size(ComponentSize::XSmall))
                    .child({
                        let assign_ids = if sel_ids.is_empty() {
                            self.selected_job_id.clone().into_iter().collect()
                        } else {
                            sel_ids.clone()
                        };
                        let q_ref = qid.clone();
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .when(!assign_ids.is_empty(), |d| {
                                d.child(modal_btn(
                                    "org-assign-tags",
                                    "Apply Tags",
                                    true,
                                    cx.listener(move |this, _, _, cx| {
                                        let raw = this.organize_ui.tag_input.read(cx).value().to_string();
                                        let tags: Vec<String> = raw
                                            .split(',')
                                            .map(|s| s.trim().to_string())
                                            .filter(|s| !s.is_empty())
                                            .collect();
                                        match this.backend.tab_tag_resources(&assign_ids, &tags) {
                                            Ok(n) => {
                                                this.set_status(format!("Tagged {n} assignment(s)."));
                                                this.refresh_organize_overview(&q_ref);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                            })
                            .child(modal_btn(
                                "org-ocr-scan",
                                if org.busy_ai { "Running…" } else { "Extract Watermarks" },
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if this.organize_ui.busy_ai {
                                        return;
                                    }
                                    this.organize_ui.busy_ai = true;
                                    this.set_status("Running watermark OCR across tab videos…");
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let q = qid_ocr.clone();
                                    let q2 = qid_ocr.clone();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move { backend.tab_extract_watermarks(&q) })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.busy_ai = false;
                                            match res {
                                                Ok(hits) => {
                                                    app.set_status(format!("Detected {hits} watermark candidate(s)."));
                                                    app.refresh_organize_overview(&q2);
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
                                "org-learn-tags",
                                "Learn Tags",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if this.organize_ui.busy_ai {
                                        return;
                                    }
                                    this.organize_ui.busy_ai = true;
                                    let backend = this.backend.clone();
                                    let q = qid_sug.clone();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move { backend.tab_suggest_tags(&q, true) })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.busy_ai = false;
                                            match res {
                                                Ok(sugs) => {
                                                    app.set_status(format!("Generated {} learned tag suggestion(s).", sugs.len()));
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
                                "org-group-faces",
                                "Group Faces",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if this.organize_ui.busy_ai {
                                        return;
                                    }
                                    this.organize_ui.busy_ai = true;
                                    let backend = this.backend.clone();
                                    let q = qid_face.clone();
                                    let q2 = qid_face.clone();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move { backend.tab_run_face_grouping(&q) })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.busy_ai = false;
                                            match res {
                                                Ok(obs) => {
                                                    app.set_status(format!("Grouped {obs} face observation(s)."));
                                                    app.refresh_organize_overview(&q2);
                                                }
                                                Err(e) => app.set_error(e),
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            ))
                    })
                    .when(!org.tag_suggestions.is_empty(), |d| {
                        let q_t = qid.clone();
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(4.0))
                                .children(org.tag_suggestions.iter().take(6).enumerate().map(|(i, sug)| {
                                    let tag_n = sug.tag_name.clone();
                                    let f_path = sug.path.clone();
                                    let q2 = q_t.clone();
                                    div()
                                        .id(SharedString::from(format!("org-sug-{i}")))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(rows) = this.active_rows() {
                                                if let Some(j) = rows.iter().find(|r| r.source_path == f_path) {
                                                    let _ = this.backend.tab_tag_resources(&[j.id.clone()], &[tag_n.clone()]);
                                                    this.refresh_organize_overview(&q2);
                                                    cx.notify();
                                                }
                                            }
                                        }))
                                        .child(format!("+ {} ({:.0}%)", sug.tag_name, sug.score * 100.0))
                                })),
                        )
                    }),
            )
            // 3. Move / Copy by Tag with Dry-Run Preview
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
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
                            .text_color(Palette::text())
                            .child(lucide_icon(IconName::FolderOpen, 12.5, Palette::accent_text()))
                            .child("Move / Copy by Tag"),
                    )
                    .child(Input::new(&org.move_tag_input).with_size(ComponentSize::XSmall))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().flex_1().child(Input::new(&org.move_dest_input).with_size(ComponentSize::XSmall)))
                            .child(modal_btn(
                                "org-mv-browse",
                                "Browse…",
                                false,
                                cx.listener(|_this, _, window, cx| {
                                    let rx = cx.prompt_for_paths(PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: false,
                                        prompt: Some("Select Target Folder for Move by Tag".into()),
                                    });
                                    let win_handle = window.window_handle();
                                    cx.spawn(async move |this, cx| {
                                        let Ok(Ok(Some(paths))) = rx.await else { return };
                                        let Some(first) = paths.first() else { return };
                                        let s = first.to_string_lossy().to_string();
                                        let _ = cx.update_window(win_handle, |_, window, cx| {
                                            let _ = this.update(cx, |app, cx| {
                                                app.organize_ui.move_dest_input.update(cx, |st, cx| {
                                                    st.set_value(s, window, cx);
                                                });
                                                cx.notify();
                                            });
                                        });
                                    })
                                    .detach();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(org_toggle(
                                "org-mv-copy",
                                "Copy Only",
                                org.move_copy_only,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.move_copy_only = !this.organize_ui.move_copy_only;
                                    cx.notify();
                                }),
                            ))
                            .child(org_toggle(
                                "org-mv-sub",
                                "Preserve Subfolders",
                                org.move_preserve_subfolders,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.move_preserve_subfolders =
                                        !this.organize_ui.move_preserve_subfolders;
                                    cx.notify();
                                }),
                            ))
                            .child(modal_btn(
                                "org-mv-preview",
                                "Preview Plan",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    let tag = this.organize_ui.move_tag_input.read(cx).value().trim().to_string();
                                    let dst = this.organize_ui.move_dest_input.read(cx).value().trim().to_string();
                                    match this.backend.tab_move_by_tag(
                                        &qid_mv_prev,
                                        &tag,
                                        &dst,
                                        this.organize_ui.move_copy_only,
                                        true,
                                        this.organize_ui.move_preserve_subfolders,
                                        "keep_existing",
                                        None,
                                    ) {
                                        Ok(res) => {
                                            this.set_status(format!("Move preview: {} item(s).", res.items.len()));
                                            this.organize_ui.move_preview = Some(res);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .when_some(org.move_preview.as_ref(), |d, prev| {
                        let pid = prev.plan_id.clone();
                        let tag = prev.tag.clone();
                        let dst = prev.dest_dir.clone();
                        let copy_o = prev.copy_only;
                        let sub = prev.preserve_subfolders;
                        let valid_cnt = prev.items.iter().filter(|it| it.valid).count();
                        let col_cnt = prev.items.iter().filter(|it| it.collision).count();
                        let xvol_cnt = prev.items.iter().filter(|it| it.cross_volume).count();
                        let err_cnt = prev.items.iter().filter(|it| it.error.is_some()).count();
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .p(px(10.0))
                                .rounded(px(8.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(if col_cnt > 0 || err_cnt > 0 || xvol_cnt > 0 {
                                    Palette::warn()
                                } else {
                                    Palette::accent_border()
                                })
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
                                                .text_color(Palette::text())
                                                .child(format!(
                                                    "Move/Copy Plan · tag '{}' · {valid_cnt} valid · {col_cnt} collision(s) · {xvol_cnt} cross-vol",
                                                    prev.tag
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .when(valid_cnt > 0 && pid.is_some(), |b| {
                                                    let pid_exec = pid.clone();
                                                    let tag_exec = tag.clone();
                                                    let dst_exec = dst.clone();
                                                    b.child(modal_btn(
                                                        "org-mv-exec",
                                                        "Execute Reviewed Move/Copy",
                                                        true,
                                                        cx.listener(move |this, _, _, cx| {
                                                            match this.backend.tab_move_by_tag(
                                                                &qid_mv_exec,
                                                                &tag_exec,
                                                                &dst_exec,
                                                                copy_o,
                                                                false,
                                                                sub,
                                                                "keep_existing",
                                                                pid_exec.as_deref(),
                                                            ) {
                                                                Ok(res) => {
                                                                    this.organize_ui.move_preview = None;
                                                                    this.set_status(format!(
                                                                        "Executed move/copy: {} succeeded.",
                                                                        res.moved_count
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
                                                    "org-mv-cancel",
                                                    "Cancel",
                                                    false,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.organize_ui.move_preview = None;
                                                        cx.notify();
                                                    }),
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("org-mv-preview-list")
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .max_h(px(180.0))
                                        .children(prev.items.iter().enumerate().map(|(idx, it)| {
                                            div()
                                                .id(SharedString::from(format!("org-mv-it-{idx}")))
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .bg(Palette::surface_elevated())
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
                                                                .child(format!("{} → {}", it.old_path, it.new_path)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(4.0))
                                                                .flex_shrink_0()
                                                                .when(it.cross_volume, |b| {
                                                                    b.child(
                                                                        div()
                                                                            .px(px(5.0))
                                                                            .py(px(1.0))
                                                                            .rounded(px(4.0))
                                                                            .bg(Palette::warn_soft())
                                                                            .text_color(Palette::warn())
                                                                            .child("Cross-volume"),
                                                                    )
                                                                })
                                                                .when(it.collision, |b| {
                                                                    b.child(
                                                                        div()
                                                                            .px(px(5.0))
                                                                            .py(px(1.0))
                                                                            .rounded(px(4.0))
                                                                            .bg(Palette::danger_soft())
                                                                            .text_color(Palette::danger())
                                                                            .child("Collision"),
                                                                    )
                                                                })
                                                                .when(!it.valid, |b| {
                                                                    b.child(
                                                                        div()
                                                                            .px(px(5.0))
                                                                            .py(px(1.0))
                                                                            .rounded(px(4.0))
                                                                            .bg(Palette::danger_soft())
                                                                            .text_color(Palette::danger())
                                                                            .child("Invalid"),
                                                                    )
                                                                }),
                                                        ),
                                                )
                                                .when_some(it.error.as_ref(), |b, err| {
                                                    b.child(div().text_color(Palette::danger()).child(err.clone()))
                                                })
                                        }))
                                        .overflow_y_scrollbar(),
                                ),
                        )
                    }),
            )
    }

    pub(super) fn render_organize_detail_real(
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
                        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(Palette::text()).child("Assigned Tags (click × to remove)"))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(4.0))
                                .children(job_tags.into_iter().enumerate().map(|(i, t)| {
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
                                            let _ = this.backend.tab_untag_resource(&j2, &t2);
                                            this.refresh_organize_overview(&q2);
                                            cx.notify();
                                        }))
                                        .child(t)
                                        .child(lucide_icon(IconName::X, 10.0, Palette::accent_text()))
                                })),
                        )
                        .into_any_element(),
                );
            }

            if !ov.face_groups.is_empty() {
                let q_f = qid.clone();
                let q_purge = qid.clone();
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
                                        .child(lucide_icon(IconName::Users, 12.5, Palette::accent_text()))
                                        .child(format!("Detected People ({})", ov.face_groups.len())),
                                )
                                .child(modal_btn(
                                    "fg-purge-bio",
                                    "Purge Biometrics…",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.organize_ui.confirm_purge_biometrics = true;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .when(self.organize_ui.confirm_purge_biometrics, |d| {
                            let qp = q_purge.clone();
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::danger_soft())
                                    .border_1()
                                    .border_color(Palette::danger())
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::danger())
                                            .child("Permanently purge all face groups, embeddings, and crops?"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(modal_btn(
                                                "fg-purge-confirm",
                                                "Confirm Purge",
                                                true,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.organize_ui.confirm_purge_biometrics = false;
                                                    this.organize_ui.expanded_face_group_id = None;
                                                    this.organize_ui.expanded_face_observations.clear();
                                                    this.organize_ui.merge_face_source_id = None;
                                                    match this.backend.faces_purge_all_biometrics() {
                                                        Ok(n) => {
                                                            this.set_status(format!("Purged {n} biometric face record(s) and crops."));
                                                            this.refresh_organize_overview(&qp);
                                                        }
                                                        Err(e) => this.set_error(e),
                                                    }
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(modal_btn(
                                                "fg-purge-cancel",
                                                "Cancel",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.organize_ui.confirm_purge_biometrics = false;
                                                    cx.notify();
                                                }),
                                            )),
                                    ),
                            )
                        })
                        .child(Input::new(&self.organize_ui.face_label_input).with_size(ComponentSize::XSmall))
                        .child(
                            div()
                                .id("fg-list-scroll")
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .max_h(px(260.0))
                                .children(ov.face_groups.iter().enumerate().map(|(i, fg)| {
                                    let gid = fg.group_id.clone();
                                    let gid_obs = fg.group_id.clone();
                                    let gid_merge = fg.group_id.clone();
                                    let q2 = q_f.clone();
                                    let q_merge = q_f.clone();
                                    let is_expanded = self.organize_ui.expanded_face_group_id.as_deref() == Some(fg.group_id.as_str());
                                    let merge_src = self.organize_ui.merge_face_source_id.clone();
                                    let is_merge_src = merge_src.as_deref() == Some(fg.group_id.as_str());
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .bg(Palette::canvas())
                                        .text_xs()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .text_color(Palette::text())
                                                        .child(format!(
                                                            "{} ({} clips)",
                                                            fg.label.clone().unwrap_or_else(|| format!("Person #{}", i + 1)),
                                                            fg.matched_job_ids.len()
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .child(modal_btn(
                                                            SharedString::from(format!("fg-obs-{i}")),
                                                            if is_expanded { "Hide" } else { "Faces" },
                                                            is_expanded,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if this.organize_ui.expanded_face_group_id.as_deref() == Some(gid_obs.as_str()) {
                                                                    this.organize_ui.expanded_face_group_id = None;
                                                                    this.organize_ui.expanded_face_observations.clear();
                                                                } else {
                                                                    this.organize_ui.expanded_face_group_id = Some(gid_obs.clone());
                                                                    this.organize_ui.expanded_face_observations = this
                                                                        .backend
                                                                        .faces_list_observations(&gid_obs)
                                                                        .unwrap_or_default();
                                                                }
                                                                cx.notify();
                                                            }),
                                                        ))
                                                        .child(modal_btn(
                                                            SharedString::from(format!("fg-mrg-{i}")),
                                                            if is_merge_src {
                                                                "Cancel Merge"
                                                            } else if merge_src.is_some() {
                                                                "Merge Here"
                                                            } else {
                                                                "Merge"
                                                            },
                                                            is_merge_src,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Some(src) = this.organize_ui.merge_face_source_id.clone() {
                                                                    this.organize_ui.merge_face_source_id = None;
                                                                    if src != gid_merge {
                                                                        match this.backend.faces_merge_groups(&src, &gid_merge) {
                                                                            Ok(()) => {
                                                                                this.set_status("Merged face groups.");
                                                                                this.refresh_organize_overview(&q_merge);
                                                                            }
                                                                            Err(e) => this.set_error(e),
                                                                        }
                                                                    }
                                                                } else {
                                                                    this.organize_ui.merge_face_source_id = Some(gid_merge.clone());
                                                                }
                                                                cx.notify();
                                                            }),
                                                        ))
                                                        .child(modal_btn(
                                                            SharedString::from(format!("fg-lbl-{i}")),
                                                            "Label",
                                                            false,
                                                            cx.listener(move |this, _, _, cx| {
                                                                let lbl = this.organize_ui.face_label_input.read(cx).value().to_string();
                                                                match this.backend.tab_label_face_and_tag(&q2, &gid, &lbl) {
                                                                    Ok(n) => {
                                                                        this.set_status(format!("Labeled face and tagged {n} clip(s)."));
                                                                        this.refresh_organize_overview(&q2);
                                                                    }
                                                                    Err(e) => this.set_error(e),
                                                                }
                                                                cx.notify();
                                                            }),
                                                        )),
                                                ),
                                        )
                                        .when(is_expanded, |b| {
                                            let q_obs = q_f.clone();
                                            let gid_reload = fg.group_id.clone();
                                            b.child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(3.0))
                                                    .pl(px(8.0))
                                                    .children(self.organize_ui.expanded_face_observations.iter().enumerate().map(|(oi, obs)| {
                                                        let oid_sp = obs.id.clone();
                                                        let oid_ex = obs.id.clone();
                                                        let q_sp = q_obs.clone();
                                                        let q_ex = q_obs.clone();
                                                        let gr_sp = gid_reload.clone();
                                                        let gr_ex = gid_reload.clone();
                                                        let crop_ok = obs.crop_path.as_ref().map(std::path::PathBuf::from).filter(|p| p.is_file());
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(5.0))
                                                            .px(px(6.0))
                                                            .py(px(3.0))
                                                            .rounded(px(5.0))
                                                            .bg(Palette::surface_elevated())
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.0))
                                                                    .min_w_0()
                                                                    .when_some(crop_ok, |d2, cp| {
                                                                        d2.child(img(cp).w(px(24.0)).h(px(24.0)).rounded(px(4.0)).object_fit(ObjectFit::Cover))
                                                                    })
                                                                    .child(div().text_color(Palette::muted()).truncate().child(format!("{} @ {:.1}s", obs.path, obs.timestamp_secs))),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .gap(px(4.0))
                                                                    .flex_shrink_0()
                                                                    .child(modal_btn(
                                                                        SharedString::from(format!("fg-sp-{i}-{oi}")),
                                                                        "Split",
                                                                        false,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            match this.backend.faces_split_observation(&oid_sp) {
                                                                                Ok(_) => {
                                                                                    this.set_status("Split face observation into new group.");
                                                                                    this.organize_ui.expanded_face_observations = this.backend.faces_list_observations(&gr_sp).unwrap_or_default();
                                                                                    this.refresh_organize_overview(&q_sp);
                                                                                }
                                                                                Err(e) => this.set_error(e),
                                                                            }
                                                                            cx.notify();
                                                                        }),
                                                                    ))
                                                                    .child(modal_btn(
                                                                        SharedString::from(format!("fg-ex-{i}-{oi}")),
                                                                        "Exclude",
                                                                        false,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            match this.backend.faces_exclude_observation(&oid_ex) {
                                                                                Ok(()) => {
                                                                                    this.set_status("Excluded face observation.");
                                                                                    this.organize_ui.expanded_face_observations = this.backend.faces_list_observations(&gr_ex).unwrap_or_default();
                                                                                    this.refresh_organize_overview(&q_ex);
                                                                                }
                                                                                Err(e) => this.set_error(e),
                                                                            }
                                                                            cx.notify();
                                                                        }),
                                                                    )),
                                                            )
                                                    })),
                                            )
                                        })
                                }))
                                .overflow_y_scrollbar(),
                        )
                        .into_any_element(),
                );
            }
        }
        cards
    }
}

fn org_toggle(
    id: &'static str,
    label: &str,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_xs()
        .bg(if on { Palette::accent_soft() } else { Palette::surface() })
        .border_1()
        .border_color(if on { Palette::accent_border() } else { Palette::border() })
        .text_color(if on { Palette::accent_text() } else { Palette::muted() })
        .on_click(on_click)
        .child(label.to_string())
}
