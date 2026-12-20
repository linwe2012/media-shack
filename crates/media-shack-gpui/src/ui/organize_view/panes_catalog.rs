use gpui_kit::component::Sizable;
use super::{CatalogScanStatus, OrganizeSideTab, HISTORY_PAGE_SIZE};
use crate::backend_ext::{OrganizeOpKind, OrganizeOpProgress};
use crate::db::JobRowSummary;
use crate::models::TabOrganizeOverview;
use crate::organize::RenameOptions;
use crate::ui::app_shell::{format_bytes_pub, MediaShackApp, SidebarTab};
use crate::ui::components::{choice_pill, lucide_icon, modal_btn, modal_btn_when};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::Size as ComponentSize;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

impl MediaShackApp {
    // =========================================================================
    // THIS TAB — 4. People & Faces
    // =========================================================================
    pub(in crate::ui) fn render_org_faces_pane(
        &self,
        qid: &str,
        ov: Option<&TabOrganizeOverview>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.settings.ui_settings.faces_enabled {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.0))
                        .max_w(px(460.0))
                        .p(px(24.0))
                        .child(lucide_icon(IconName::Users, 26.0, Palette::accent_text()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Anonymous Face Grouping is Opt-In"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Face detection and clustering runs 100% locally on your device. Enable it below to group faces in this tab and tag people."),
                        )
                        .child(modal_btn(
                            "org-faces-enable",
                            "Enable Anonymous Face Grouping",
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.set_faces_enabled(true, cx);
                            }),
                        )),
                )
                .into_any_element();
        }

        let org = &self.organize_ui;
        let groups = ov.map(|o| o.face_groups.as_slice()).unwrap_or(&[]);
        let qid_scan = qid.to_string();
        let qid_purge = qid.to_string();

        div()
            .id("org-faces-pane-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .truncate()
                            .child(format!("People & Faces ({})", groups.len())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(modal_btn(
                                "org-faces-detect",
                                if org.active_ops.contains_key(&OrganizeOpKind::Faces) {
                                    "Grouping…"
                                } else {
                                    "Detect People"
                                },
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    if this.organize_ui.active_ops.contains_key(&OrganizeOpKind::Faces) {
                                        return;
                                    }
                                    this.organize_ui.busy_ai = true;
                                    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                                    let pause = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                                    this.organize_ui
                                        .active_op_controls
                                        .insert(OrganizeOpKind::Faces, (cancel.clone(), pause.clone()));
                                    let (prog_shared, in_flight) = this.start_organize_op_poller(
                                        OrganizeOpProgress::initial(
                                            OrganizeOpKind::Faces,
                                            "Detecting people",
                                            "Preparing files",
                                        ),
                                        cx,
                                    );
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let q = qid_scan.clone();
                                    let q2 = qid_scan.clone();
                                    let cancel_bg = cancel.clone();
                                    let pause_bg = pause.clone();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.tab_run_face_grouping_with_control(
                                                    &q,
                                                    Some(prog_shared),
                                                    Some(cancel_bg),
                                                    Some(pause_bg),
                                                )
                                            })
                                            .await;
                                        in_flight.store(false, Ordering::Relaxed);
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.active_ops.remove(&OrganizeOpKind::Faces);
                                            app.organize_ui.active_op_controls.remove(&OrganizeOpKind::Faces);
                                            app.organize_ui.busy_ai = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::Watermarks)
                                                || app.organize_ui.active_ops.contains_key(&OrganizeOpKind::TagSuggestions);
                                            app.organize_ui.faces_completed = true;
                                            match res {
                                                Ok(obs) => {
                                                    app.set_status(format!(
                                                        "Grouped {obs} face observation(s)."
                                                    ));
                                                    app.refresh_organize_overview(&q2);
                                                }
                                                Err(e) => {
                                                    app.set_error(e);
                                                    app.refresh_organize_overview(&q2);
                                                }
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            ))
                            .child(modal_btn(
                                "org-faces-purge",
                                "Purge Biometrics…",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.confirm_purge_biometrics = true;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .when_some(org.active_ops.get(&OrganizeOpKind::Faces), |d, prog| {
                d.child(self.render_org_op_progress_banner(prog, cx))
            })
            .when(org.confirm_purge_biometrics, |d| {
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::danger())
                                .child("Permanently delete all face groups, embeddings, and face crops?"),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(modal_btn(
                                    "org-faces-purge-ok",
                                    "Confirm Purge",
                                    true,
                                    cx.listener(move |this, _, _, cx| {
                                        this.organize_ui.confirm_purge_biometrics = false;
                                        this.organize_ui.expanded_face_group_id = None;
                                        this.organize_ui.expanded_face_observations.clear();
                                        this.organize_ui.merge_face_source_id = None;
                                        match this.backend.faces_purge_all_biometrics() {
                                            Ok(n) => {
                                                this.set_status(format!(
                                                    "Purged {n} biometric face record(s)."
                                                ));
                                                this.refresh_organize_overview(&qid_purge);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "org-faces-purge-no",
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child("Label name:"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&org.face_label_input).with_size(ComponentSize::XSmall)),
                    ),
            )
            .when(groups.is_empty(), |d| {
                d.child(
                    div()
                        .p(px(20.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("No face groups detected in this tab yet. Click \"Detect People\" above to scan."),
                )
            })
            .children(groups.iter().enumerate().map(|(i, fg)| {
                let gid = fg.group_id.clone();
                let gid_obs = fg.group_id.clone();
                let gid_merge = fg.group_id.clone();
                let q_lbl = qid.to_string();
                let q_merge = qid.to_string();
                let default_tag = fg
                    .label
                    .clone()
                    .unwrap_or_else(|| format!("Person #{}", i + 1));
                let is_expanded =
                    org.expanded_face_group_id.as_deref() == Some(fg.group_id.as_str());
                let merge_src = org.merge_face_source_id.clone();
                let is_merge_src = merge_src.as_deref() == Some(fg.group_id.as_str());
                let crop_ok = fg
                    .sample_crop_path
                    .as_ref()
                    .map(std::path::PathBuf::from)
                    .filter(|p| p.is_file());
                let grouped_clips: Vec<(String, String, u64)> = if is_expanded {
                    let rows_opt = self.active_rows();
                    fg.matched_job_ids
                        .iter()
                        .map(|jid| {
                            if let Some(row) = rows_opt
                                .as_ref()
                                .and_then(|rs| rs.iter().find(|r| &r.id == jid))
                            {
                                (jid.clone(), row.filename_ref().to_string(), row.input_bytes)
                            } else {
                                (jid.clone(), jid.clone(), 0)
                            }
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(if is_merge_src {
                        Palette::accent_border()
                    } else {
                        Palette::border()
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
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .when_some(crop_ok, |d, cp| {
                                        d.child(
                                            img(self.backend.image_source_for_path(cp))
                                                .w(px(36.0))
                                                .h(px(36.0))
                                                .rounded(px(6.0))
                                                .object_fit(ObjectFit::Cover),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(fg.label.clone().unwrap_or_else(|| {
                                                        format!("Person #{}", i + 1)
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "{} clips · {} observations",
                                                        fg.matched_job_ids.len(),
                                                        fg.observation_count
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(modal_btn(
                                        SharedString::from(format!("org-fp-obs-{i}")),
                                        if is_expanded { "Hide Clips" } else { "Clips & Faces" },
                                        is_expanded,
                                        cx.listener(move |this, _, _, cx| {
                                            if this.organize_ui.expanded_face_group_id.as_deref()
                                                == Some(gid_obs.as_str())
                                            {
                                                this.organize_ui.expanded_face_group_id = None;
                                                this.organize_ui.expanded_face_observations.clear();
                                            } else {
                                                this.organize_ui.expanded_face_group_id =
                                                    Some(gid_obs.clone());
                                                this.organize_ui.expanded_face_observations = this
                                                    .backend
                                                    .faces_list_observations(&gid_obs)
                                                    .unwrap_or_default();
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        SharedString::from(format!("org-fp-mrg-{i}")),
                                        if is_merge_src {
                                            "Cancel Merge"
                                        } else if merge_src.is_some() {
                                            "Merge Here"
                                        } else {
                                            "Merge"
                                        },
                                        is_merge_src,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(src) =
                                                this.organize_ui.merge_face_source_id.clone()
                                            {
                                                this.organize_ui.merge_face_source_id = None;
                                                if src != gid_merge {
                                                    match this
                                                        .backend
                                                        .faces_merge_groups(&src, &gid_merge)
                                                    {
                                                        Ok(()) => {
                                                            this.set_status("Merged face groups.");
                                                            this.refresh_organize_overview(&q_merge);
                                                        }
                                                        Err(e) => this.set_error(e),
                                                    }
                                                }
                                            } else {
                                                this.organize_ui.merge_face_source_id =
                                                    Some(gid_merge.clone());
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        SharedString::from(format!("org-fp-lbl-{i}")),
                                        "Tag Clips",
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            let typed = this
                                                .organize_ui
                                                .face_label_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let lbl = if typed.is_empty() {
                                                default_tag.clone()
                                            } else {
                                                typed
                                            };
                                            match this
                                                .backend
                                                .tab_label_face_and_tag(&q_lbl, &gid, &lbl)
                                            {
                                                Ok(n) => {
                                                    this.set_status(format!(
                                                        "Tagged {n} grouped clip(s) as \"{lbl}\"."
                                                    ));
                                                    this.refresh_organize_overview(&q_lbl);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .when(is_expanded, |b| {
                        let q_obs = qid.to_string();
                        let gid_reload = fg.group_id.clone();
                        b.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .pl(px(12.0))
                                .when(!grouped_clips.is_empty(), |c| {
                                    c.child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child(format!("Grouped Videos ({})", grouped_clips.len())),
                                    )
                                    .children(grouped_clips.into_iter().enumerate().map(
                                        |(ci, (cid, cname, cbytes))| {
                                            let cid_sel = cid.clone();
                                            div()
                                                .id(SharedString::from(format!("org-fp-clip-{i}-{ci}")))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(Palette::canvas())
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.selected_job_id = Some(cid_sel.clone());
                                                    this.sidebar_tab = SidebarTab::JobDetails;
                                                    this.sidebar_open = true;
                                                    this.sync_inline_preview_for_selected(cx);
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .text_color(Palette::text())
                                                        .truncate()
                                                        .flex_1()
                                                        .child(cname),
                                                )
                                                .when(cbytes > 0, |r| {
                                                    r.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_color(Palette::muted())
                                                            .child(format_bytes_pub(cbytes)),
                                                    )
                                                })
                                        },
                                    ))
                                })
                                .children(org.expanded_face_observations.iter().enumerate().map(
                                    |(oi, obs)| {
                                        let oid_sp = obs.id.clone();
                                        let oid_ex = obs.id.clone();
                                        let q_sp = q_obs.clone();
                                        let q_ex = q_obs.clone();
                                        let gr_sp = gid_reload.clone();
                                        let gr_ex = gid_reload.clone();
                                        let ocrop = obs
                                            .crop_path
                                            .as_ref()
                                            .map(std::path::PathBuf::from)
                                            .filter(|p| p.is_file());
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .bg(Palette::canvas())
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .min_w_0()
                                                    .when_some(ocrop, |d2, cp| {
                                                        d2.child(
                                                            img(self.backend.image_source_for_path(cp))
                                                                .w(px(28.0))
                                                                .h(px(28.0))
                                                                .rounded(px(4.0))
                                                                .object_fit(ObjectFit::Cover),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .text_color(Palette::muted())
                                                            .truncate()
                                                            .child(format!(
                                                                "{} @ {:.1}s",
                                                                obs.path, obs.timestamp_secs
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(4.0))
                                                    .flex_shrink_0()
                                                    .child(modal_btn(
                                                        SharedString::from(format!(
                                                            "org-fp-sp-{i}-{oi}"
                                                        )),
                                                        "Split",
                                                        false,
                                                        cx.listener(move |this, _, _, cx| {
                                                            match this
                                                                .backend
                                                                .faces_split_observation(&oid_sp)
                                                            {
                                                                Ok(_) => {
                                                                    this.set_status("Split face observation into new group.");
                                                                    this.organize_ui
                                                                        .expanded_face_observations =
                                                                        this.backend
                                                                            .faces_list_observations(
                                                                                &gr_sp,
                                                                            )
                                                                            .unwrap_or_default();
                                                                    this.refresh_organize_overview(
                                                                        &q_sp,
                                                                    );
                                                                }
                                                                Err(e) => this.set_error(e),
                                                            }
                                                            cx.notify();
                                                        }),
                                                    ))
                                                    .child(modal_btn(
                                                        SharedString::from(format!(
                                                            "org-fp-ex-{i}-{oi}"
                                                        )),
                                                        "Exclude",
                                                        false,
                                                        cx.listener(move |this, _, _, cx| {
                                                            match this
                                                                .backend
                                                                .faces_exclude_observation(&oid_ex)
                                                            {
                                                                Ok(()) => {
                                                                    this.set_status("Excluded face observation.");
                                                                    this.organize_ui
                                                                        .expanded_face_observations =
                                                                        this.backend
                                                                            .faces_list_observations(
                                                                                &gr_ex,
                                                                            )
                                                                            .unwrap_or_default();
                                                                    this.refresh_organize_overview(
                                                                        &q_ex,
                                                                    );
                                                                }
                                                                Err(e) => this.set_error(e),
                                                            }
                                                            cx.notify();
                                                        }),
                                                    )),
                                            )
                                    },
                                )),
                        )
                    })
            }))
            .overflow_y_scrollbar()
            .into_any_element()
    }

    // =========================================================================
    // THIS TAB — 5. Sort to Folder (Move / Copy by Tag)
    // =========================================================================
    pub(in crate::ui) fn render_org_folder_pane(
        &self,
        qid: &str,
        ov: Option<&TabOrganizeOverview>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let org = &self.organize_ui;
        let tags = ov.map(|o| o.available_tags.as_slice()).unwrap_or(&[]);
        let qid_prev = qid.to_string();
        let qid_exec = qid.to_string();
        let cur_tag = org.move_tag_input.read(cx).value().trim().to_string();

        div()
            .id("org-folder-pane-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Sort to Folder by Tag"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Move or copy all files in this tab matching a tag into a destination folder with dry-run collision and cross-volume preview."),
                            ),
                    )
                    .when(!tags.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Tab tags:"),
                                )
                                .children(tags.iter().enumerate().map(|(i, t)| {
                                    let on = cur_tag == *t;
                                    let t_click = t.clone();
                                    div()
                                        .id(SharedString::from(format!("org-fld-tag-{i}")))
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded_full()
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
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let val = t_click.clone();
                                            this.organize_ui.move_tag_input.update(cx, |s, cx| {
                                                s.set_value(val, window, cx);
                                            });
                                            this.organize_ui.move_preview = None;
                                            cx.notify();
                                        }))
                                        .child(t.clone())
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(220.0))
                                    .child(Input::new(&org.move_tag_input).with_size(ComponentSize::XSmall)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&org.move_dest_input).with_size(ComponentSize::XSmall)),
                            )
                            .child(modal_btn(
                                "org-fld-browse",
                                "Browse…",
                                false,
                                cx.listener(|this, _, window, cx| {
                                    if this.block_test_file_access(cx) {
                                        return;
                                    }
                                    let rx = cx.prompt_for_paths(PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: false,
                                        prompt: Some("Select Target Folder for Sort by Tag".into()),
                                    });
                                    let win_handle = window.window_handle();
                                    cx.spawn(async move |this, cx| {
                                        let Ok(Ok(Some(paths))) = rx.await else { return };
                                        let Some(first) = paths.first() else { return };
                                        let s = first.to_string_lossy().to_string();
                                        let _ = cx.update_window(win_handle, |_, window, cx| {
                                            let _ = this.update(cx, |app, cx| {
                                                app.organize_ui.move_dest_input.update(
                                                    cx,
                                                    |st, cx| st.set_value(s, window, cx),
                                                );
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
                            .items_center()
                            .gap(px(6.0))
                            .child(choice_pill(
                                "org-fld-copy",
                                "Copy Only",
                                org.move_copy_only,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.move_copy_only =
                                        !this.organize_ui.move_copy_only;
                                    this.organize_ui.move_preview = None;
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "org-fld-sub",
                                "Preserve Subfolders",
                                org.move_preserve_subfolders,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.move_preserve_subfolders =
                                        !this.organize_ui.move_preserve_subfolders;
                                    this.organize_ui.move_preview = None;
                                    cx.notify();
                                }),
                            ))
                            .children(
                                [
                                    ("keep_existing", "Collision: Keep Existing"),
                                    ("number", "Collision: Number"),
                                    ("skip", "Collision: Skip"),
                                ]
                                .into_iter()
                                .map(|(pol, lbl)| {
                                    choice_pill(
                                        match pol {
                                            "number" => "org-fld-col-num",
                                            "skip" => "org-fld-col-skip",
                                            _ => "org-fld-col-keep",
                                        },
                                        lbl,
                                        org.move_collision_policy == pol,
                                        cx.listener(move |this, _, _, cx| {
                                            this.organize_ui.move_collision_policy = pol;
                                            this.organize_ui.move_preview = None;
                                            cx.notify();
                                        }),
                                    )
                                }),
                            )
                            .child(modal_btn(
                                "org-fld-preview",
                                "Preview Matching Files",
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    let tag = this
                                        .organize_ui
                                        .move_tag_input
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_string();
                                    let dst = this
                                        .organize_ui
                                        .move_dest_input
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_string();
                                    match this.backend.tab_move_by_tag(
                                        &qid_prev,
                                        &tag,
                                        &dst,
                                        this.organize_ui.move_copy_only,
                                        true,
                                        this.organize_ui.move_preserve_subfolders,
                                        this.organize_ui.move_collision_policy,
                                        None,
                                    ) {
                                        Ok(res) => {
                                            this.set_status(format!(
                                                "Preview: {} file(s) matched \"{}\".",
                                                res.items.len(),
                                                res.tag
                                            ));
                                            this.organize_ui.move_preview = Some(res);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .when_some(org.move_preview.as_ref(), |d, prev| {
                let page = self.organize_review_page("move-preview", prev.plan_id.as_deref().unwrap_or_default(), prev.items.len(), 100, cx);
                let valid_cnt = prev.items.iter().filter(|it| it.valid).count();
                let pid = prev.plan_id.clone();
                let tag = prev.tag.clone();
                let dst = prev.dest_dir.clone();
                let copy_o = prev.copy_only;
                let sub = prev.preserve_subfolders;
                let pol = org.move_collision_policy;
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::accent_border())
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
                                        .child(format!(
                                            "Preview ({} file(s) matched \"{}\") · {} ready",
                                            prev.items.len(),
                                            prev.tag,
                                            valid_cnt
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(6.0))
                                        .when(valid_cnt > 0 && pid.is_some(), |b| {
                                            b.child(modal_btn(
                                                "org-fld-exec",
                                                format!(
                                                    "{} {} Matching File(s)",
                                                    if copy_o { "Copy" } else { "Move" },
                                                    valid_cnt
                                                ),
                                                true,
                                                cx.listener(move |this, _, _, cx| {
                                                    match this.backend.tab_move_by_tag(
                                                        &qid_exec,
                                                        &tag,
                                                        &dst,
                                                        copy_o,
                                                        false,
                                                        sub,
                                                        pol,
                                                        pid.as_deref(),
                                                    ) {
                                                        Ok(res) => {
                                                            this.organize_ui.move_preview = None;
                                                            this.set_status(format!(
                                                                "{} {} file(s) successfully.",
                                                                if copy_o { "Copied" } else { "Moved" },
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
                                            "org-fld-dismiss",
                                            "Dismiss",
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.organize_ui.move_preview = None;
                                                cx.notify();
                                            }),
                                        )),
                                ),
                        )
                        .children(page.controls)
                        .children(prev.items[page.rows].iter().map(|it| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .bg(Palette::canvas())
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(it.filename.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .truncate()
                                                .child(format!("→ {}", it.new_path)),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .text_color(Palette::muted())
                                                .child(format_bytes_pub(it.size_bytes)),
                                        )
                                        .when(it.cross_volume, |b| {
                                            b.child(
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(Palette::warn_soft())
                                                    .text_color(Palette::warn())
                                                    .child("Cross-vol"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(if it.valid {
                                                    Palette::ok_soft()
                                                } else {
                                                    Palette::danger_soft()
                                                })
                                                .text_color(if it.valid {
                                                    Palette::ok()
                                                } else {
                                                    Palette::danger()
                                                })
                                                .child(if it.valid {
                                                    "Ready".to_string()
                                                } else {
                                                    it.error
                                                        .clone()
                                                        .unwrap_or_else(|| "Skipped".to_string())
                                                }),
                                        ),
                                )
                        })),
                )
            })
            .overflow_y_scrollbar()
    }

    // =========================================================================
    // LIBRARY & TOOLS — Catalog Duplicates
    // =========================================================================
    // At most one read and one queued refresh. Finishing a scan must
    // use the filter the person sees now, not the one used to start it.
    pub(in crate::ui) fn refresh_catalog_duplicate_groups(&mut self, cx: &mut Context<Self>) {
        if self.organize_ui.catalog_dup_loading {
            self.organize_ui.catalog_dup_queued = true;
            return;
        }
        self.organize_ui.catalog_dup_loading = true;
        let filter = self.organize_ui.catalog_dup_filter;
        let backend = self.backend.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                backend.duplicates_list_groups((filter != "all").then_some(filter))
            }).await;
            let _ = this.update(cx, |app, cx| {
                let org = &mut app.organize_ui;
                org.catalog_dup_loading = false;
                if std::mem::take(&mut org.catalog_dup_queued) || filter != org.catalog_dup_filter {
                    app.refresh_catalog_duplicate_groups(cx);
                    return;
                }
                match result {
                    Ok(groups) => {
                        org.catalog_dup_error = None;
                        org.catalog_dup_loaded_filter = filter;
                        org.catalog_compare.reconcile(&groups);
                        org.catalog_dup_groups = groups;
                    }
                    Err(e) => {
                        org.catalog_compare.close();
                        org.catalog_dup_error = Some(e);
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    pub(in crate::ui) fn render_org_catalog_dups_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let org = &self.organize_ui;
        let running = org.active_ops.contains_key(&OrganizeOpKind::CatalogDuplicates);
        let groups = if org.catalog_dup_filter == org.catalog_dup_loaded_filter && org.catalog_dup_error.is_none() {
            org.catalog_dup_groups.as_slice()
        } else {
            &[]
        };
        let note = match &org.catalog_dup_status {
            CatalogScanStatus::Sampled => Some("Large image sets were sampled. Some similar images may be missing.".to_string()),
            CatalogScanStatus::Stopped => Some("Scan stopped. Scan again to finish.".to_string()),
            CatalogScanStatus::Failed(error) => Some(format!("Could not scan duplicates: {error}")),
            _ => None,
        };
        div()
            .id("org-cdup-pane-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Catalog Duplicates ({} group(s))",
                                        groups.len()
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Scan across all indexed Catalog Library roots for exact (BLAKE3/SHA-256) and perceptual duplicates."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(
                                [("all", "All"), ("exact", "Exact"), ("equivalent_stream", "Streams"),
                                 ("perceptual", "Perceptual"), ("partial_overlap", "Partial")]
                                    .into_iter()
                                    .map(|(k, lbl)| {
                                        choice_pill(
                                            SharedString::from(format!("org-cd-flt-{k}")),
                                            lbl,
                                            org.catalog_dup_filter == k,
                                            cx.listener(move |this, _, _, cx| {
                                                this.organize_ui.catalog_dup_filter = k;
                                                this.refresh_catalog_duplicate_groups(cx);
                                            }),
                                        )
                                    }),
                            )
                            .child(modal_btn_when(
                                "org-cd-scan",
                                "Scan Duplicates & Similar",
                                true,
                                running.then_some("A duplicate scan is already running."),
                                cx.listener(|this, _, _, cx| {
                                    if this.organize_ui.active_ops.contains_key(&OrganizeOpKind::CatalogDuplicates) {
                                        return;
                                    }
                                    this.organize_ui.catalog_dup_status = CatalogScanStatus::Idle;
                                    this.organize_ui.busy_scan = true;
                                    let cancel_flag = Arc::new(AtomicBool::new(false));
                                    let pause_flag = Arc::new(AtomicBool::new(false));
                                    this.organize_ui.active_op_controls.insert(
                                        OrganizeOpKind::CatalogDuplicates,
                                        (cancel_flag.clone(), pause_flag.clone()),
                                    );
                                    let (prog_shared, in_flight) = this.start_organize_op_poller(
                                        OrganizeOpProgress::initial(
                                            OrganizeOpKind::CatalogDuplicates,
                                            "Catalog duplicates",
                                            "Starting scan",
                                        ),
                                        cx,
                                    );
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let sha = this.organize_ui.also_sha256;
                                    let perc = this.organize_ui.include_perceptual;
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.duplicates_run_scan_with_progress(
                                                    sha, perc, Some(prog_shared), Some(cancel_flag), Some(pause_flag),
                                                )
                                            })
                                            .await;
                                        in_flight.store(false, Ordering::Relaxed);
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.active_ops.remove(&OrganizeOpKind::CatalogDuplicates);
                                            app.organize_ui.active_op_controls.remove(&OrganizeOpKind::CatalogDuplicates);
                                            app.organize_ui.busy_scan = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::TabDuplicates);
                                            app.organize_ui.catalog_dup_status = match res {
                                                Ok(sum) if sum.canceled => CatalogScanStatus::Stopped,
                                                Ok(sum) if sum.reduced_coverage_buckets > 0 => CatalogScanStatus::Sampled,
                                                Ok(_) => CatalogScanStatus::Complete,
                                                Err(e) => CatalogScanStatus::Failed(e),
                                            };
                                            app.refresh_catalog_duplicate_groups(cx);
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            )),
                    ),
            )
            .when_some(org.active_ops.get(&OrganizeOpKind::CatalogDuplicates), |d, prog| {
                d.child(self.render_org_op_progress_banner(prog, cx))
            })
            .when_some(note, |d, message| {
                d.child(div().text_xs().text_color(Palette::text()).child(message))
            })
            .when_some(org.catalog_dup_error.clone(), |d, error| {
                d.child(div().flex().flex_wrap().items_center().gap(px(8.0))
                    .child(div().text_xs().text_color(Palette::text()).child(format!("Could not load groups: {error}")))
                    .child(modal_btn_when("org-cd-retry", "Retry", false,
                        org.catalog_dup_loading.then_some("Refreshing duplicate groups…"),
                        cx.listener(|this, _, _, cx| this.refresh_catalog_duplicate_groups(cx)))))
            })
            .when(groups.is_empty() && org.catalog_dup_error.is_none(), |d| {
                let empty = if org.catalog_dup_loading {
                    "Loading duplicate groups…"
                } else if running {
                    "Checking for duplicates…"
                } else if org.catalog_dup_filter != "all" {
                    "No groups match this filter. Choose All to see other match types."
                } else {
                    "No duplicate groups yet. Scan the library to check for matches."
                };
                d.child(div().p(px(20.0)).text_xs().text_color(Palette::muted()).child(empty))
            })
            .children(groups.iter().enumerate().map(|(gi, grp)| {
                let quality_scores =
                    super::duplicate_compare::score_duplicate_members(&grp.members);
                let selected_keeper: Option<String> = org
                    .catalog_dup_keeper_by_group
                    .get(&grp.group_id)
                    .filter(|cid| grp.members.iter().any(|m| &m.entry.asset_id == *cid))
                    .cloned()
                    .or_else(|| {
                        quality_scores
                            .iter()
                            .find(|s| s.recommended)
                            .map(|s| s.asset_id.clone())
                    })
                    .or_else(|| {
                        grp.members
                            .iter()
                            .find(|m| m.suggested_keep)
                            .map(|m| m.entry.asset_id.clone())
                    })
                    .or_else(|| grp.members.first().map(|m| m.entry.asset_id.clone()));
                let other_ids: Vec<String> = grp
                    .members
                    .iter()
                    .filter(|m| selected_keeper.as_deref() != Some(m.entry.asset_id.as_str()))
                    .map(|m| m.entry.asset_id.clone())
                    .collect();
                let merge_target = if other_ids.is_empty() {
                    None
                } else {
                    selected_keeper.clone()
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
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
                                    .child(format!(
                                        "{} · {:.0}% · {} files",
                                        grp.match_kind,
                                        grp.confidence * 100.0,
                                        grp.members.len()
                                    )),
                            )
                            .flex_wrap()
                            .when_some(merge_target, |b, keeper| {
                                let others = other_ids.clone();
                                b.child(modal_btn(
                                    SharedString::from(format!("org-cd-mtag-{gi}")),
                                    "Merge Tags → Selected Keeper",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        match this.backend.duplicates_merge_tags(&others, &keeper) {
                                            Ok(n) => this.set_status(format!(
                                                "Merged {n} tag(s) into selected keeper."
                                            )),
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                            }),
                    )
                    .when_some(self.duplicate_comparison_controls(grp, gi, cx), |d, controls| d.child(controls))
                    .children(grp.members.iter().enumerate().map(|(mi, m)| {
                        let is_keeper =
                            selected_keeper.as_deref() == Some(m.entry.asset_id.as_str());
                        let gid = grp.group_id.clone();
                        let aid = m.entry.asset_id.clone();
                        div()
                            .id(SharedString::from(format!("org-cd-m-{gi}-{mi}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(if is_keeper {
                                Palette::accent_soft()
                            } else {
                                Palette::canvas()
                            })
                            .border_1()
                            .border_color(if is_keeper {
                                Palette::accent_border()
                            } else {
                                Palette::border()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.organize_ui
                                    .catalog_dup_keeper_by_group
                                    .insert(gid.clone(), aid.clone());
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(if is_keeper {
                                                Palette::accent()
                                            } else {
                                                Palette::surface_elevated()
                                            })
                                            .text_color(if is_keeper {
                                                Palette::accent_fg()
                                            } else {
                                                Palette::muted()
                                            })
                                            .child(if is_keeper { "Keeper" } else { "Pick" }),
                                    )
                                    .child(
                                        div()
                                            .text_color(Palette::text())
                                            .truncate()
                                            .child(m.entry.path.clone()),
                                    )
                                    .when_some(quality_scores.get(mi), |d, qs| {
                                        d.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .flex_shrink_0()
                                                .child(
                                                    div()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(if qs.recommended {
                                                            Palette::ok_soft()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if qs.recommended {
                                                            Palette::ok()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(format!("{} pts", qs.score)),
                                                )
                                                .when(qs.recommended, |d| {
                                                    d.child(
                                                        div()
                                                            .px(px(5.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(Palette::ok_soft())
                                                            .text_color(Palette::ok())
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child("Recommended"),
                                                    )
                                                })
                                                .children(qs.badges.iter().take(3).map(|b| {
                                                    let (bg, fg) = match b.tone {
                                                        super::duplicate_compare::QualityBadgeTone::Good => {
                                                            (Palette::ok_soft(), Palette::ok())
                                                        }
                                                        super::duplicate_compare::QualityBadgeTone::Warn => {
                                                            (Palette::warn_soft(), Palette::warn())
                                                        }
                                                        super::duplicate_compare::QualityBadgeTone::Danger => {
                                                            (Palette::danger_soft(), Palette::danger())
                                                        }
                                                        super::duplicate_compare::QualityBadgeTone::Neutral => {
                                                            (Palette::surface_elevated(), Palette::muted())
                                                        }
                                                    };
                                                    div()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(bg)
                                                        .text_color(fg)
                                                        .child(b.label.clone())
                                                })),
                                        )
                                    }),
                            )
                            .when_some(self.duplicate_pair_buttons(grp, m, mi, cx), |d, buttons| d.child(buttons))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(Palette::muted())
                                    .child(format_bytes_pub(m.entry.size_bytes)),
                            )
                    }))
            }))
            .overflow_y_scrollbar()
    }

    // =========================================================================
    // LIBRARY & TOOLS — Batch Rename, Move/Copy & History/Undo
    // =========================================================================
    pub(in crate::ui) fn render_org_batch_pane(
        &self,
        _rows: &[JobRowSummary],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let org = &self.organize_ui;
        let selected_keys: Vec<String> = self.library_ui.selected_file_keys();
        let keys_preview = selected_keys.clone();
        let mode = org.batch_mode;
        let pages = org.batch_history.len().div_ceil(HISTORY_PAGE_SIZE);
        let history_page = org.history_page.min(pages.saturating_sub(1));
        let history_disabled = if org.history_loading { Some("Refreshing history") }
            else if org.history_error.is_some() { Some("Refresh history to continue") }
            else { org.history_undo_id.is_some().then_some("Undo in progress") };

        div()
            .id("org-batch-pane-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded_full()
                                    .bg(Palette::accent_soft())
                                    .text_xs()
                                    .text_color(Palette::accent_text())
                                    .child(format!(
                                        "{} file(s) selected from Library",
                                        selected_keys.len()
                                    )),
                            )
                            .children(
                                [
                                    ("rename", "Batch Rename"),
                                    ("move", "Move / Copy"),
                                    ("history", "History & Undo"),
                                ]
                                .into_iter()
                                .map(|(m, lbl)| {
                                    modal_btn(
                                        SharedString::from(format!("org-bm-{m}")),
                                        lbl,
                                        mode == m,
                                        cx.listener(move |this, _, _, cx| {
                                            this.organize_ui.batch_mode = m;
                                            if m == "history" {
                                                this.refresh_operation_history(cx);
                                            }
                                            cx.notify();
                                        }),
                                    )
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .when(selected_keys.is_empty() && mode != "history", |d| {
                                d.child(modal_btn(
                                    "org-bm-open-lib",
                                    "Select Files in Catalog Library",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_organize_side_tab(OrganizeSideTab::Library, cx);
                                    }),
                                ))
                            })
                            .when(mode != "history", |d| {
                                d.child(modal_btn(
                                    "org-bm-preview",
                                    "Preview Changes",
                                    true,
                                    cx.listener(move |this, _, _, cx| {
                                        if keys_preview.is_empty() {
                                            this.set_error("Select files in Catalog Library first.");
                                            cx.notify();
                                            return;
                                        }
                                        let res = if this.organize_ui.batch_mode == "move" {
                                            let dest = this
                                                .organize_ui
                                                .batch_dest_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let tmpl = this
                                                .organize_ui
                                                .batch_template_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            this.backend.organize_preview_move_copy(
                                                &keys_preview,
                                                &dest,
                                                if tmpl.is_empty() || tmpl == "{name}" {
                                                    None
                                                } else {
                                                    Some(tmpl.as_str())
                                                },
                                                this.organize_ui.batch_copy_only,
                                            )
                                        } else {
                                            let tmpl = this
                                                .organize_ui
                                                .batch_template_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let find = this
                                                .organize_ui
                                                .batch_find_input
                                                .read(cx)
                                                .value()
                                                .to_string();
                                            let repl = this
                                                .organize_ui
                                                .batch_replace_input
                                                .read(cx)
                                                .value()
                                                .to_string();
                                            let opts = RenameOptions {
                                                template: if tmpl.is_empty() {
                                                    "{name}".to_string()
                                                } else {
                                                    tmpl
                                                },
                                                find_text: if find.is_empty() {
                                                    None
                                                } else {
                                                    Some(find)
                                                },
                                                replace_text: if repl.is_empty() {
                                                    None
                                                } else {
                                                    Some(repl)
                                                },
                                                ..RenameOptions::default()
                                            };
                                            this.backend
                                                .organize_preview_rename(&keys_preview, &opts)
                                        };
                                        match res {
                                            Ok(prev) => {
                                                this.organize_ui.batch_preview = Some(prev);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }),
                                ))
                            }),
                    ),
            )
            .when(mode == "rename", |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&org.batch_template_input).with_size(ComponentSize::XSmall)),
                        )
                        .child(
                            div()
                                .w(px(180.0))
                                .child(Input::new(&org.batch_find_input).with_size(ComponentSize::XSmall)),
                        )
                        .child(
                            div()
                                .w(px(180.0))
                                .child(Input::new(&org.batch_replace_input).with_size(ComponentSize::XSmall)),
                        ),
                )
            })
            .when(mode == "move", |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&org.batch_dest_input).with_size(ComponentSize::XSmall)),
                        )
                        .child(choice_pill(
                            "org-bm-copy",
                            "Copy Only",
                            org.batch_copy_only,
                            cx.listener(|this, _, _, cx| {
                                this.organize_ui.batch_copy_only = !this.organize_ui.batch_copy_only;
                                cx.notify();
                            }),
                        )),
                )
            })
            .when(mode != "history", |d| {
                d.when_some(org.batch_preview.as_ref(), |d2, prev| {
                    let pid = prev.plan_id.clone();
                    let page = self.organize_review_page("batch-preview", prev.plan_id.as_deref().unwrap_or_default(), prev.items.len(), 80, cx);
                let valid_cnt = prev.valid_count;
                    d2.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .p(px(12.0))
                            .rounded(px(10.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::accent_border())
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
                                            .child(format!(
                                                "Dry-Run Plan · {} valid · {} collision(s) · {} error(s)",
                                                prev.valid_count,
                                                prev.collision_count,
                                                prev.error_count
                                            )),
                                    )
                                    .when_some(pid.filter(|_| valid_cnt > 0), |b, plan_id| {
                                        b.child(modal_btn(
                                            "org-bm-exec",
                                            "Execute Operation",
                                            true,
                                            cx.listener(move |this, _, _, cx| {
                                                let sum = if this.organize_ui.batch_mode == "move" {
                                                    "Batch move/copy"
                                                } else {
                                                    "Batch rename"
                                                };
                                                match this
                                                    .backend
                                                    .organize_execute_batch(&plan_id, sum)
                                                {
                                                    Ok(res) => {
                                                        this.organize_ui.batch_preview = None;
                                                        this.set_status(format!(
                                                            "Executed batch operation: {} succeeded, {} failed.",
                                                            res.succeeded, res.failed
                                                        ));
                                                        this.refresh_operation_history(cx);
                                                    }
                                                    Err(e) => this.set_error(e),
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                            )
                            .children(page.controls)
                            .children(prev.items[page.rows].iter().map(|it| {
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(Palette::canvas())
                                    .child(
                                        div()
                                            .text_color(Palette::text())
                                            .truncate()
                                            .flex_1()
                                            .child(format!("{} → {}", it.old_path, it.new_path)),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(if it.validation_error.is_some() || it.collision {
                                                Palette::danger()
                                            } else {
                                                Palette::ok()
                                            })
                                            .child(
                                                it.validation_error.clone().unwrap_or_else(|| {
                                                    if it.collision {
                                                        "Collision".to_string()
                                                    } else {
                                                        "Ready".to_string()
                                                    }
                                                }),
                                            ),
                                    )
                            })),
                    )
                })
            })
            .when(mode == "history", |d| {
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
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(format!(
                                    "Operation History ({})",
                                    org.batch_history.len()
                                )),
                        )
                        .when(pages > 1, |d2| {
                            d2.child(div().flex().items_center().gap(px(8.0))
                                .child(modal_btn_when(
                                    "org-history-prev", "Previous", false,
                                    (history_page == 0).then_some("First page"),
                                    cx.listener(move |this, _, _, cx| {
                                        this.organize_ui.history_page = history_page.saturating_sub(1);
                                        cx.notify();
                                    }),
                                ))
                                .child(format!("Page {} of {pages}", history_page + 1))
                                .child(modal_btn_when(
                                    "org-history-next", "Next", false,
                                    (history_page + 1 >= pages).then_some("Last page"),
                                    cx.listener(move |this, _, _, cx| {
                                        this.organize_ui.history_page = (history_page + 1).min(pages - 1);
                                        cx.notify();
                                    }),
                                )))
                        })
                        .when_some(org.history_result.as_ref(), |d2, result| {
                            d2.child(div().id("org-history-results").max_h(px(112.0))
                                .child(result.clone()).overflow_y_scrollbar())
                        })
                        .when_some(org.history_error.as_ref(), |d2, error| {
                            d2.child(error.clone()).child(modal_btn_when(
                                "org-history-retry", "Retry", false,
                                org.history_loading.then_some("Refreshing history"),
                                cx.listener(|this, _, _, cx| this.refresh_operation_history(cx)),
                            ))
                        })
                        .when(org.history_loading, |d2| d2.child("Refreshing history…"))
                        .when(org.batch_history.is_empty() && !org.history_loading && org.history_error.is_none(), |d2| {
                            d2.child(
                                div()
                                    .text_color(Palette::muted())
                                    .child("No recorded batch rename/move operations yet."),
                            )
                        })
                        .children(org.batch_history.iter().skip(history_page * HISTORY_PAGE_SIZE)
                            .take(HISTORY_PAGE_SIZE).map(|h| {
                            let op_id = h.id.clone();
                            let can_undo = h.pending_count > 0;
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(Palette::canvas())
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child(format!(
                                                    "{} · {} ({} files)",
                                                    h.op_type,
                                                    h.summary,
                                                    h.entry_count
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_color(Palette::muted())
                                                .child(if h.pending_count > 0 && h.pending_count < h.entry_count {
                                                    format!("{} · {} left", h.state, h.pending_count)
                                                } else { h.state.clone() }),
                                        ),
                                )
                                .when(can_undo, |b| {
                                    b.child(modal_btn_when(
                                        SharedString::from(format!("org-bm-undo-{op_id}")),
                                        if org.history_undo_id.as_ref() == Some(&op_id) { "Undoing…" } else { "Undo" },
                                        false,
                                        history_disabled,
                                        cx.listener(move |this, _, _, cx| this.undo_operation_from_history(op_id.clone(), cx)),
                                    ))
                                })
                        })),
                )
            })
            .overflow_y_scrollbar()
    }

    // =========================================================================
    // LIBRARY & TOOLS — Catalog People
    // =========================================================================
    pub(in crate::ui) fn render_org_catalog_people_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let org = &self.organize_ui;
        div()
            .id("org-cat-ppl-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child(format!(
                                "Catalog People ({} group(s))",
                                org.catalog_face_groups.len()
                            )),
                    )
                    .child(modal_btn(
                        "org-cp-refresh",
                        "Refresh",
                        false,
                        cx.listener(|this, _, _, cx| {
                            if let Ok(gs) = this.backend.faces_list_groups() {
                                this.organize_ui.catalog_face_groups = gs;
                            }
                            cx.notify();
                        }),
                    )),
            )
            .when(org.catalog_face_groups.is_empty(), |d| {
                d.child(
                    div()
                        .p(px(20.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("No catalog face groups yet. Run \"Detect People\" in a tab or scan faces from Catalog Library."),
                )
            })
            .children(org.catalog_face_groups.iter().enumerate().map(|(i, fg)| {
                let crop_ok = fg
                    .sample_crop_path
                    .as_ref()
                    .map(std::path::PathBuf::from)
                    .filter(|p| p.is_file());
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .p(px(10.0))
                    .rounded(px(9.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .when_some(crop_ok, |d, cp| {
                                d.child(
                                    img(self.backend.image_source_for_path(cp))
                                        .w(px(32.0))
                                        .h(px(32.0))
                                        .rounded(px(6.0))
                                        .object_fit(ObjectFit::Cover),
                                )
                            })
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(
                                        fg.label
                                            .clone()
                                            .unwrap_or_else(|| format!("Person #{}", i + 1)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_color(Palette::muted())
                            .child(format!(
                                "{} media · {} observations",
                                fg.media_count, fg.observation_count
                            )),
                    )
            }))
            .overflow_y_scrollbar()
    }

    // =========================================================================
    // LIBRARY & TOOLS — Integrity & PAR2
    // =========================================================================
    pub(in crate::ui) fn render_org_integrity_pane(
        &self,
        rows: &[JobRowSummary],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let org = &self.organize_ui;
        let selected_path = self
            .selected_job_id
            .as_deref()
            .and_then(|sid| rows.iter().find(|r| r.id == sid))
            .map(|r| r.source_path.clone())
            .unwrap_or_default();
        let path_par2 = selected_path.clone();
        let path_sidecar = selected_path.clone();
        let path_embed = selected_path.clone();
        let selected_tags: Vec<String> = self
            .selected_job_id
            .as_deref()
            .and_then(|sid| {
                self.organize_ui
                    .overview
                    .as_ref()
                    .and_then(|ov| ov.job_tags.get(sid))
            })
            .cloned()
            .unwrap_or_default();
        let qid_meta = self.active_queue_id();

        div()
            .id("org-int-pane-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(10.0))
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
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Archival Integrity, PAR2 Parity & ExifTool Metadata"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Verify checksums, create PAR2 recovery parity sets, import sidecars, or write embedded metadata via ExifTool."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(modal_btn(
                                        "org-int-par2",
                                        "Create PAR2 Parity (10%)",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            let typed = this
                                                .organize_ui
                                                .integrity_target_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let target = if !typed.is_empty() {
                                                typed
                                            } else {
                                                path_par2.clone()
                                            };
                                            if target.is_empty() {
                                                this.set_error("Enter a file path or select a file first.");
                                                cx.notify();
                                                return;
                                            }
                                            match this.backend.create_par2_parity(&target, 10) {
                                                Ok(msg) => this.set_status(msg),
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "org-int-import-sidecar",
                                        "Import Sidecar",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            let typed = this
                                                .organize_ui
                                                .integrity_target_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let target = if !typed.is_empty() {
                                                typed
                                            } else {
                                                path_sidecar.clone()
                                            };
                                            if target.is_empty() {
                                                this.set_error("Enter a file path or select a file first.");
                                                cx.notify();
                                                return;
                                            }
                                            let backend = this.backend.clone();
                                            let q = qid_meta.clone();
                                            this.set_status("Importing sidecar metadata…");
                                            cx.notify();
                                            cx.spawn(async move |this, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move {
                                                        backend.metadata_import_sidecar(
                                                            &target,
                                                            crate::backend_ext::ConflictPolicy::Merge,
                                                        )
                                                    })
                                                    .await;
                                                let _ = this.update(cx, |app, cx| {
                                                    match res {
                                                        Ok(rep) => {
                                                            app.set_status(format!(
                                                                "Imported sidecar ({}): {}",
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
                                        "org-int-write-embedded",
                                        "Write Embedded (ExifTool)",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            let typed = this
                                                .organize_ui
                                                .integrity_target_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let target = if !typed.is_empty() {
                                                typed
                                            } else {
                                                path_embed.clone()
                                            };
                                            if target.is_empty() {
                                                this.set_error("Enter a file path or select a file first.");
                                                cx.notify();
                                                return;
                                            }
                                            let backend = this.backend.clone();
                                            let tags_bg = selected_tags.clone();
                                            this.set_status("Writing embedded metadata via ExifTool…");
                                            cx.notify();
                                            cx.spawn(async move |this, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move {
                                                        backend.metadata_write_embedded(
                                                            &target, &tags_bg, None, None,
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
                                    ))
                                    .child(modal_btn(
                                        "org-int-refresh",
                                        "Refresh History",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            if let Ok(hist) = this.backend.list_integrity_history(50)
                                            {
                                                this.organize_ui.integrity_history = hist;
                                            }
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .child(Input::new(&org.integrity_target_input).with_size(ComponentSize::XSmall)),
            )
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
                    .text_xs()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child(format!(
                                "Integrity Check History ({})",
                                org.integrity_history.len()
                            )),
                    )
                    .when(org.integrity_history.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(Palette::muted())
                                .child("No integrity verification records yet."),
                        )
                    })
                    .children(org.integrity_history.iter().map(|rec| {
                        let ok = rec.status == "valid";
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(Palette::canvas())
                            .child(
                                div()
                                    .text_color(Palette::text())
                                    .truncate()
                                    .flex_1()
                                    .child(rec.path.clone()),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded_full()
                                    .bg(if ok {
                                        Palette::ok_soft()
                                    } else {
                                        Palette::warn_soft()
                                    })
                                    .text_color(if ok {
                                        Palette::ok()
                                    } else {
                                        Palette::warn()
                                    })
                                    .child(rec.status.clone()),
                            )
                    })),
            )
            .overflow_y_scrollbar()
    }

}
