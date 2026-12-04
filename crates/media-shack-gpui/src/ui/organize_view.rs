use super::app_shell::{
    format_bitrate, format_bytes_pub, format_thousands, lucide_icon, MediaShackApp, SidebarTab,
};
use crate::backend_ext::{OrganizeOpKind, OrganizeOpProgress};
use crate::db::JobRowSummary;
use crate::duplicates::DuplicateGroup;
use crate::integrity::IntegrityCheckRecord;
use crate::intelligence::{FaceGroupRecord, FaceObservationRecord, TagSuggestionRecord};
use crate::models::{
    MoveByTagResult, QueueTab, RemovalReason, TabOrganizeOverview, TrashPreviewPlan,
};
use crate::organize::{FileOpPreviewResult, OperationHistoryRecord, RenameOptions};
use crate::ui::palette::modal_btn;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrganizeSideTab {
    Largest,
    Duplicates,
    Watermarks,
    Faces,
    Folder,
    Library,
    CatalogDups,
    Batch,
    CatalogPeople,
    Integrity,
    Tasks,
}

impl OrganizeSideTab {
    pub fn is_embedded_tool(self) -> bool {
        matches!(
            self,
            Self::Library
                | Self::CatalogDups
                | Self::Batch
                | Self::CatalogPeople
                | Self::Integrity
                | Self::Tasks
        )
    }
}

pub struct OrganizeUiState {
    pub side_tab: OrganizeSideTab,
    pub largest_scroll_handle: UniformListScrollHandle,
    pub also_sha256: bool,
    pub include_perceptual: bool,
    pub similarity_pct: f64,
    pub busy_scan: bool,
    pub busy_ai: bool,
    pub active_ops: HashMap<OrganizeOpKind, OrganizeOpProgress>,
    pub op_poll_tick: u64,
    pub dedupe_completed: bool,
    pub ocr_completed: bool,
    pub faces_completed: bool,
    pub overview: Option<TabOrganizeOverview>,
    pub overview_queue_id: Option<String>,
    pub tag_suggestions: Vec<TagSuggestionRecord>,
    pub trash_preview: Option<TrashPreviewPlan>,
    pub move_copy_only: bool,
    pub move_preserve_subfolders: bool,
    pub move_collision_policy: &'static str,
    pub move_preview: Option<MoveByTagResult>,
    pub confirm_purge_biometrics: bool,
    pub expanded_face_group_id: Option<String>,
    pub expanded_face_observations: Vec<FaceObservationRecord>,
    pub merge_face_source_id: Option<String>,
    pub catalog_dup_filter: &'static str,
    pub catalog_dup_groups: Vec<DuplicateGroup>,
    pub catalog_dup_scanned: bool,
    pub catalog_dup_keeper_by_group: HashMap<String, String>,
    pub catalog_face_groups: Vec<FaceGroupRecord>,
    pub batch_mode: &'static str,
    pub batch_copy_only: bool,
    pub batch_template_input: Entity<InputState>,
    pub batch_find_input: Entity<InputState>,
    pub batch_replace_input: Entity<InputState>,
    pub batch_dest_input: Entity<InputState>,
    pub batch_preview: Option<FileOpPreviewResult>,
    pub batch_history: Vec<OperationHistoryRecord>,
    pub integrity_history: Vec<IntegrityCheckRecord>,
    pub integrity_target_input: Entity<InputState>,
    pub tag_input: Entity<InputState>,
    pub face_label_input: Entity<InputState>,
    pub move_tag_input: Entity<InputState>,
    pub move_dest_input: Entity<InputState>,
}

impl OrganizeUiState {
    pub fn new(window: &mut Window, cx: &mut Context<MediaShackApp>) -> Self {
        let tag_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Comma-separated tags (e.g. travel, favorite)")
        });
        let face_label_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Person name (e.g. Alice)"));
        let move_tag_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Tag name to filter"));
        let move_dest_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Destination folder path"));
        let batch_template_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Template e.g. {name} or {date}_{name}")
                .default_value("{name}")
        });
        let batch_find_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find text (optional)"));
        let batch_replace_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Replace with (optional)"));
        let batch_dest_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Destination root folder for Move / Copy")
        });
        let integrity_target_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("File path for integrity check or PAR2…")
        });
        Self {
            side_tab: OrganizeSideTab::Largest,
            largest_scroll_handle: UniformListScrollHandle::new(),
            also_sha256: false,
            include_perceptual: true,
            similarity_pct: 88.0,
            busy_scan: false,
            busy_ai: false,
            active_ops: HashMap::new(),
            op_poll_tick: 0,
            dedupe_completed: false,
            ocr_completed: false,
            faces_completed: false,
            overview: None,
            overview_queue_id: None,
            tag_suggestions: Vec::new(),
            trash_preview: None,
            move_copy_only: false,
            move_preserve_subfolders: true,
            move_collision_policy: "keep_existing",
            move_preview: None,
            confirm_purge_biometrics: false,
            expanded_face_group_id: None,
            expanded_face_observations: Vec::new(),
            merge_face_source_id: None,
            catalog_dup_filter: "all",
            catalog_dup_groups: Vec::new(),
            catalog_dup_scanned: false,
            catalog_dup_keeper_by_group: HashMap::new(),
            catalog_face_groups: Vec::new(),
            batch_mode: "rename",
            batch_copy_only: false,
            batch_template_input,
            batch_find_input,
            batch_replace_input,
            batch_dest_input,
            batch_preview: None,
            batch_history: Vec::new(),
            integrity_history: Vec::new(),
            integrity_target_input,
            tag_input,
            face_label_input,
            move_tag_input,
            move_dest_input,
        }
    }
}

#[derive(Clone, Copy)]
enum StatusTone {
    Idle,
    Running,
    Done,
}

impl MediaShackApp {
    fn start_organize_op_poller(
        &mut self,
        initial: OrganizeOpProgress,
        cx: &mut Context<Self>,
    ) -> (Arc<Mutex<OrganizeOpProgress>>, Arc<AtomicBool>) {
        let shared = Arc::new(Mutex::new(initial.clone()));
        let in_flight = Arc::new(AtomicBool::new(true));
        self.organize_ui.active_ops.insert(initial.kind, initial);
        let prog_poll = shared.clone();
        let flight_poll = in_flight.clone();
        cx.spawn(async move |this, cx| {
            while flight_poll.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if !flight_poll.load(Ordering::Relaxed) {
                    break;
                }
                let snap = prog_poll.lock().ok().map(|p| p.clone());
                let res = this.update(cx, |app, cx| {
                    if let Some(s) = snap {
                        app.organize_ui.active_ops.insert(s.kind, s);
                    }
                    app.organize_ui.op_poll_tick = app.organize_ui.op_poll_tick.wrapping_add(1);
                    cx.notify();
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
        (shared, in_flight)
    }

    fn render_org_op_progress_banner(&self, prog: &OrganizeOpProgress) -> Div {
        let pct = prog.pct.unwrap_or(0.0).clamp(0.0, 100.0);
        let fill_ratio = if prog.pct.is_some() {
            (pct / 100.0).clamp(0.03, 1.0) as f32
        } else {
            let phase = ((self.organize_ui.op_poll_tick % 20) as f32) / 20.0;
            0.25 + 0.5 * (1.0 - (2.0 * phase - 1.0).abs())
        };
        let count_str = if prog.total > 0 {
            format!("{}/{}", format_thousands(prog.done), format_thousands(prog.total))
        } else {
            String::new()
        };
        let pct_str = match prog.pct {
            Some(p) => format!("{:.0}%", p.clamp(0.0, 100.0)),
            None => "Working…".to_string(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(9.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::accent_border())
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
                            .gap(px(6.0))
                            .min_w_0()
                            .flex_1()
                            .child(lucide_icon(
                                IconName::RefreshCw,
                                12.0,
                                Palette::accent_text(),
                            ))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(if prog.phase.is_empty() {
                                        prog.label.clone()
                                    } else {
                                        format!("{} · {}", prog.label, prog.phase)
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .when(!count_str.is_empty(), |d| {
                                d.child(div().text_color(Palette::muted()).child(count_str))
                            })
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child(pct_str),
                            ),
                    ),
            )
            .child(
                div()
                    .h(px(5.0))
                    .w_full()
                    .rounded_full()
                    .bg(Palette::canvas())
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(fill_ratio))
                            .rounded_full()
                            .bg(Palette::accent()),
                    ),
            )
            .when(!prog.current_file.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(Palette::muted())
                        .truncate()
                        .child(prog.current_file.clone()),
                )
            })
    }

    pub(super) fn refresh_organize_overview(&mut self, queue_id: &str) {
        if let Ok(ov) = self.backend.tab_get_organize_overview(queue_id) {
            self.organize_ui.overview = Some(ov);
            self.organize_ui.overview_queue_id = Some(queue_id.to_string());
        }
    }

    fn select_organize_side_tab(&mut self, next: OrganizeSideTab, cx: &mut Context<Self>) {
        self.organize_ui.side_tab = next;
        self.organize_ui.move_preview = None;
        let qid = self.active_queue_id();
        match next {
            OrganizeSideTab::Largest
            | OrganizeSideTab::Duplicates
            | OrganizeSideTab::Watermarks
            | OrganizeSideTab::Faces
            | OrganizeSideTab::Folder => {
                if !qid.is_empty()
                    && self.organize_ui.overview_queue_id.as_deref() != Some(qid.as_str())
                {
                    self.refresh_organize_overview(&qid);
                }
            }
            OrganizeSideTab::Library => {
                self.refresh_library_data(cx);
                return;
            }
            OrganizeSideTab::CatalogDups => {
                let kind = if self.organize_ui.catalog_dup_filter == "all" {
                    None
                } else {
                    Some(self.organize_ui.catalog_dup_filter)
                };
                if let Ok(gs) = self.backend.duplicates_list_groups(kind) {
                    self.organize_ui.catalog_dup_groups = gs;
                }
            }
            OrganizeSideTab::Batch => {
                if let Ok(hist) = self.backend.organize_list_history() {
                    self.organize_ui.batch_history = hist;
                }
            }
            OrganizeSideTab::CatalogPeople => {
                if let Ok(gs) = self.backend.faces_list_groups() {
                    self.organize_ui.catalog_face_groups = gs;
                }
            }
            OrganizeSideTab::Integrity => {
                if let Ok(hist) = self.backend.list_integrity_history(50) {
                    self.organize_ui.integrity_history = hist;
                }
            }
            OrganizeSideTab::Tasks => {
                self.refresh_tasks_and_cache(cx);
                return;
            }
        }
        cx.notify();
    }

    /// Full Tauri-parity Organize workspace: left side rail (`This Tab` + `Library & Tools`)
    /// paired with the active Organize pane on the right.
    pub(super) fn render_organize_workspace(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let qid = active_tab.as_ref().map(|t| t.id.clone()).unwrap_or_default();
        let rows = self.active_rows().cloned().unwrap_or_else(|| Arc::new(Vec::new()));
        let total_count = self.cached_active_count.max(rows.len());
        let ov = self
            .organize_ui
            .overview
            .as_ref()
            .filter(|_| self.organize_ui.overview_queue_id.as_deref() == Some(qid.as_str()));
        let groups = self
            .meta
            .as_ref()
            .and_then(|m| m.tab_dedupe_groups.get(&qid))
            .cloned()
            .unwrap_or_default();

        let org = &self.organize_ui;
        let fmt_running = |p: &OrganizeOpProgress| -> (String, StatusTone) {
            match p.pct {
                Some(pct) => (format!("{:.0}%", pct.clamp(0.0, 100.0)), StatusTone::Running),
                None => ("Running…".to_string(), StatusTone::Running),
            }
        };
        let dedupe_status = if let Some(p) = org.active_ops.get(&OrganizeOpKind::TabDuplicates) {
            fmt_running(p)
        } else if !groups.is_empty() {
            (format!("{} grp", format_thousands(groups.len())), StatusTone::Done)
        } else if org.dedupe_completed {
            ("Clean · 0".to_string(), StatusTone::Done)
        } else {
            ("Not started".to_string(), StatusTone::Idle)
        };

        let ocr_count = ov.map(|o| o.ocr_detections.len()).unwrap_or(0);
        let ocr_status = if let Some(p) = org
            .active_ops
            .get(&OrganizeOpKind::Watermarks)
            .or_else(|| org.active_ops.get(&OrganizeOpKind::TagSuggestions))
        {
            fmt_running(p)
        } else if ocr_count > 0 {
            (format!("{ocr_count} found"), StatusTone::Done)
        } else if org.ocr_completed {
            ("Clean · 0".to_string(), StatusTone::Done)
        } else {
            ("Not started".to_string(), StatusTone::Idle)
        };

        let face_count = ov.map(|o| o.face_groups.len()).unwrap_or(0);
        let face_status = if let Some(p) = org.active_ops.get(&OrganizeOpKind::Faces) {
            fmt_running(p)
        } else if face_count > 0 {
            (format!("{face_count} ppl"), StatusTone::Done)
        } else if org.faces_completed {
            ("Clean · 0".to_string(), StatusTone::Done)
        } else {
            ("Not started".to_string(), StatusTone::Idle)
        };

        let tag_count = ov.map(|o| o.available_tags.len()).unwrap_or(0);
        let folder_status = if tag_count > 0 {
            (format!("{tag_count} tags"), StatusTone::Done)
        } else {
            ("No tags".to_string(), StatusTone::Idle)
        };

        let cat_dup_status = if let Some(p) = org.active_ops.get(&OrganizeOpKind::CatalogDuplicates) {
            fmt_running(p)
        } else if org.catalog_dup_scanned || !org.catalog_dup_groups.is_empty() {
            (format!("{} grp", org.catalog_dup_groups.len()), StatusTone::Done)
        } else {
            ("Not started".to_string(), StatusTone::Idle)
        };

        let active_tasks = self
            .tasks_ui
            .tasks
            .iter()
            .filter(|t| matches!(t.state.as_str(), "queued" | "running"))
            .count();
        let tasks_status = if active_tasks > 0 {
            (format!("Running {active_tasks}"), StatusTone::Running)
        } else {
            ("Idle".to_string(), StatusTone::Idle)
        };

        let tab_items: Vec<(OrganizeSideTab, &str, IconName, Option<(String, StatusTone)>)> = vec![
            (
                OrganizeSideTab::Largest,
                "Largest Files",
                IconName::HardDrive,
                Some((format_thousands(total_count), StatusTone::Idle)),
            ),
            (
                OrganizeSideTab::Duplicates,
                "Duplicates & Similar",
                IconName::Copy,
                Some(dedupe_status),
            ),
            (
                OrganizeSideTab::Watermarks,
                "Watermarks & Tags",
                IconName::Tag,
                Some(ocr_status),
            ),
            (
                OrganizeSideTab::Faces,
                "People & Faces",
                IconName::Users,
                Some(face_status),
            ),
            (
                OrganizeSideTab::Folder,
                "Sort to Folder",
                IconName::FolderOpen,
                Some(folder_status),
            ),
        ];

        let mut tool_items: Vec<(OrganizeSideTab, &str, IconName, Option<(String, StatusTone)>)> =
            vec![
                (OrganizeSideTab::Library, "Catalog Library", IconName::Database, None),
                (
                    OrganizeSideTab::CatalogDups,
                    "Catalog Duplicates",
                    IconName::Layers,
                    Some(cat_dup_status),
                ),
                (OrganizeSideTab::Batch, "Batch Rename & AI", IconName::Pencil, None),
            ];
        if self.ui_settings.faces_enabled {
            tool_items.push((
                OrganizeSideTab::CatalogPeople,
                "Catalog People",
                IconName::Users,
                None,
            ));
        }
        tool_items.push((
            OrganizeSideTab::Integrity,
            "Integrity & PAR2",
            IconName::ShieldCheck,
            None,
        ));
        tool_items.push((
            OrganizeSideTab::Tasks,
            "Tasks & Budgets",
            IconName::ListTodo,
            Some(tasks_status),
        ));

        let side_rail = div()
            .id("org-side-rail")
            .w(px(214.0))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(8.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(2.0))
                    .pb(px(3.0))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::muted())
                    .child("THIS TAB"),
            )
            .children(tab_items.into_iter().map(|(tab, label, icon, badge)| {
                self.render_org_side_btn(tab, label, icon, badge, cx)
            }))
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(10.0))
                    .pb(px(3.0))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::muted())
                    .child("LIBRARY & TOOLS"),
            )
            .children(tool_items.into_iter().map(|(tab, label, icon, badge)| {
                self.render_org_side_btn(tab, label, icon, badge, cx)
            }))
            .overflow_y_scrollbar();

        let main_pane: AnyElement = if !org.side_tab.is_embedded_tool()
            && rows.is_empty()
            && self.loading_tab_id.is_none()
        {
            self.render_org_empty_tab_pane(active_tab.as_ref(), cx)
                .into_any_element()
        } else {
            match org.side_tab {
                OrganizeSideTab::Largest => self
                    .render_org_largest_pane(&qid, rows, ov, cx)
                    .into_any_element(),
                OrganizeSideTab::Duplicates => self
                    .render_org_duplicates_pane(&qid, &rows, &groups, ov, cx)
                    .into_any_element(),
                OrganizeSideTab::Watermarks => self
                    .render_org_watermarks_pane(&qid, &rows, ov, cx)
                    .into_any_element(),
                OrganizeSideTab::Faces => self
                    .render_org_faces_pane(&qid, ov, cx)
                    .into_any_element(),
                OrganizeSideTab::Folder => self
                    .render_org_folder_pane(&qid, ov, cx)
                    .into_any_element(),
                OrganizeSideTab::Library => self.render_library_view(cx).into_any_element(),
                OrganizeSideTab::CatalogDups => {
                    self.render_org_catalog_dups_pane(cx).into_any_element()
                }
                OrganizeSideTab::Batch => {
                    self.render_org_batch_pane(&rows, cx).into_any_element()
                }
                OrganizeSideTab::CatalogPeople => {
                    self.render_org_catalog_people_pane(cx).into_any_element()
                }
                OrganizeSideTab::Integrity => {
                    self.render_org_integrity_pane(&rows, cx).into_any_element()
                }
                OrganizeSideTab::Tasks => div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(self.render_tasks_panel_body(false, cx))
                    .into_any_element(),
            }
        };

        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap(px(10.0))
            .overflow_hidden()
            .child(side_rail)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(main_pane),
            )
    }

    fn render_org_side_btn(
        &self,
        tab: OrganizeSideTab,
        label: &'static str,
        icon: IconName,
        badge: Option<(String, StatusTone)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.organize_ui.side_tab == tab;
        div()
            .id(SharedString::from(format!("org-side-{tab:?}")))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .bg(if active {
                Palette::seg_active()
            } else {
                rgba(0x00000000)
            })
            .border_1()
            .border_color(if active {
                Palette::border_strong()
            } else {
                rgba(0x00000000)
            })
            .when(!active, |el| el.hover(|s| s.bg(Palette::hover_bg())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_organize_side_tab(tab, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .min_w_0()
                    .flex_1()
                    .child(lucide_icon(
                        icon,
                        13.0,
                        if active {
                            Palette::accent_text()
                        } else {
                            Palette::muted()
                        },
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                Palette::text()
                            } else {
                                Palette::muted()
                            })
                            .truncate()
                            .child(label),
                    ),
            )
            .when_some(badge, |el, (txt, tone)| {
                let (bg, fg) = match tone {
                    StatusTone::Running => (Palette::accent_soft(), Palette::accent_text()),
                    StatusTone::Done => (Palette::ok_soft(), Palette::ok()),
                    StatusTone::Idle => (Palette::surface_elevated(), Palette::muted()),
                };
                el.child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded_full()
                        .bg(bg)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(txt),
                )
            })
    }

    fn render_org_empty_tab_pane(
        &self,
        active_tab: Option<&QueueTab>,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = active_tab
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "this tab".to_string());
        div()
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
                    .child(lucide_icon(IconName::FolderOpen, 26.0, Palette::accent_text()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child(format!("No files attached to \"{name}\" yet")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child("Attach videos or a folder to analyze largest files, duplicates, watermarks, faces, and tag sorting — or pick a global tool under Library & Tools on the left."),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .pt(px(4.0))
                            .child(modal_btn(
                                "org-empty-folder",
                                "Browse Folder…",
                                true,
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_add_folder(cx);
                                }),
                            ))
                            .child(modal_btn(
                                "org-empty-files",
                                "Add Files…",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_add_files(cx);
                                }),
                            )),
                    ),
            )
    }

    // =========================================================================
    // THIS TAB — 1. Largest Files (virtualized uniform_list)
    // =========================================================================
    fn render_org_largest_pane(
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
        let total_bytes: u64 = rows.iter().map(|r| r.input_bytes).sum();
        let total_files = rows.len();

        let sel_ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let sel_bytes: u64 = rows
            .iter()
            .filter(|r| self.selected_ids.contains(&r.id))
            .map(|r| r.input_bytes)
            .sum();

        let qid_trash = qid.to_string();
        let sel_for_trash = sel_ids.clone();
        let rows_for_fwd = rows.clone();
        let sorted_arc = Arc::new(sorted_indices);
        let job_tags_arc: Arc<HashMap<String, Vec<String>>> = Arc::new(
            ov.map(|o| o.job_tags.clone()).unwrap_or_default(),
        );
        let item_count = sorted_arc.len();

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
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
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Largest Files in Collection · {} Total",
                                        format_bytes_pub(total_bytes)
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "Sorted largest first across {} items. Click any file to preview, check items to Trash, or forward videos to Transcode.",
                                        format_thousands(total_files)
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .when(!sel_ids.is_empty(), |d| {
                                d.child(modal_btn(
                                    "org-largest-trash-sel",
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
                                            RemovalReason::QueueSpecificItems,
                                        ) {
                                            Ok(plan) => {
                                                this.set_status(format!(
                                                    "Trash plan ready: {} eligible ({}), {} blocked.",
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
                            })
                            .child(modal_btn(
                                "org-largest-fwd",
                                "Forward Videos → Transcode",
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    for r in rows_for_fwd.iter() {
                                        if !is_image_path(&r.source_path) {
                                            this.selected_ids.insert(r.id.clone());
                                        }
                                    }
                                    this.persist_selected_ids();
                                    this.forward_menu_open = true;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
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
                                            .w_full()
                                            .h(px(62.0))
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
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_job_id = Some(jid_sel.clone());
                                                this.selected_job_index = Some(row_ix);
                                                this.sidebar_tab = SidebarTab::JobDetails;
                                                this.sidebar_open = true;
                                                this.sync_inline_preview_for_selected(cx);
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "org-lg-chk-{pos}"
                                                    )))
                                                    .w(px(15.0))
                                                    .h(px(15.0))
                                                    .rounded(px(4.0))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .border_1()
                                                    .border_color(if is_checked {
                                                        Palette::accent()
                                                    } else {
                                                        Palette::border_strong()
                                                    })
                                                    .bg(if is_checked {
                                                        Palette::accent()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        if this.selected_ids.contains(&jid_chk) {
                                                            this.selected_ids.remove(&jid_chk);
                                                        } else {
                                                            this.selected_ids
                                                                .insert(jid_chk.clone());
                                                        }
                                                        this.persist_selected_ids();
                                                        cx.notify();
                                                    }))
                                                    .when(is_checked, |c| {
                                                        c.child(lucide_icon(
                                                            IconName::Check,
                                                            10.5,
                                                            Palette::accent_fg(),
                                                        ))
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
                                                            .gap(px(6.0))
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
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(3.0))
                                                            .w_full()
                                                            .rounded_full()
                                                            .bg(Palette::canvas())
                                                            .overflow_hidden()
                                                            .child(
                                                                div()
                                                                    .h_full()
                                                                    .w(relative(ratio))
                                                                    .rounded_full()
                                                                    .bg(Palette::accent()),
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
    fn render_org_duplicates_pane(
        &self,
        qid: &str,
        rows: &[JobRowSummary],
        groups: &[crate::models::TabDedupeGroup],
        ov: Option<&TabOrganizeOverview>,
        cx: &mut Context<Self>,
    ) -> Div {
        let org = &self.organize_ui;
        let cache = ov.map(|o| &o.hash_cache);
        let cache_entries = cache.map(|c| c.entry_count).unwrap_or(0);
        let cache_hashed = cache.map(|c| c.total_hashed_bytes).unwrap_or(0);
        let cache_db = cache.map(|c| c.cache_bytes_estimate).unwrap_or(0);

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
                it.role == "trash"
                    && !it.trashed
                    && !protected_set.contains(it.path.as_str())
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
        let qid_clear = qid.to_string();
        let qid_trash = qid.to_string();
        let rec_ids_click = recommended_ids.clone();
        let sel_for_trash = sel_ids.clone();

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(8.0))
            // SQLite Hash Cache bar
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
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
                                    .child("SQLite Hash Cache:"),
                            )
                            .child(div().text_color(Palette::muted()).child(format!(
                                "{} files cached · {} indexed · {} cache DB",
                                format_thousands(cache_entries),
                                format_bytes_pub(cache_hashed),
                                format_bytes_pub(cache_db)
                            ))),
                    )
                    .child(modal_btn(
                        "org-dup-clear-cache",
                        "Delete Hash Cache",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            match this.backend.clear_hash_cache() {
                                Ok(n) => {
                                    this.set_status(format!(
                                        "Deleted {n} cached SQLite file hash entry(ies)."
                                    ));
                                    this.refresh_organize_overview(&qid_clear);
                                }
                                Err(e) => this.set_error(e),
                            }
                            cx.notify();
                        }),
                    )),
            )
            // Hero card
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
                            .gap(px(10.0))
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
                                            .child("Uses cached BLAKE3/SHA-256 + perceptual hashes in SQLite. Exact copies can be bulk-selected safely; similar clips require review before Trashing."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_shrink_0()
                                    .child(modal_btn(
                                        "org-dup-scan",
                                        if org.active_ops.contains_key(&OrganizeOpKind::TabDuplicates) {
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
                                                        )
                                                    })
                                                    .await;
                                                in_flight.store(false, Ordering::Relaxed);
                                                let _ = this.update(cx, |app, cx| {
                                                    app.organize_ui.active_ops.remove(&OrganizeOpKind::TabDuplicates);
                                                    app.organize_ui.busy_scan = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::CatalogDuplicates);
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
                                                    app.reload_meta_only(cx);
                                                });
                                            })
                                            .detach();
                                        }),
                                    ))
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(org_toggle(
                                "org-dup-sha256",
                                "Exact + SHA-256",
                                org.also_sha256,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.also_sha256 = !this.organize_ui.also_sha256;
                                    cx.notify();
                                }),
                            ))
                            .child(org_toggle(
                                "org-dup-perceptual",
                                &format!("Perceptual ({:.0}%)", org.similarity_pct),
                                org.include_perceptual,
                                cx.listener(|this, _, _, cx| {
                                    this.organize_ui.include_perceptual =
                                        !this.organize_ui.include_perceptual;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .when_some(org.active_ops.get(&OrganizeOpKind::TabDuplicates), |d, prog| {
                d.child(self.render_org_op_progress_banner(prog))
            })
            .when_some(org.trash_preview.as_ref(), |d, plan| {
                d.child(self.render_org_trash_preview_card(plan, cx))
            })
            // Duplicate groups list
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
                                .p(px(20.0))
                                .rounded(px(10.0))
                                .bg(Palette::surface())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("No duplicate groups found yet. Click \"Scan Duplicates & Similar\" above to scan this tab."),
                        )
                    })
                    .children(groups.iter().enumerate().map(|(gi, grp)| {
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
                                let jid_chk = item.job_id.clone();
                                let jid_sel = item.job_id.clone();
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
                                    .on_click(cx.listener(move |this, _, _, cx| {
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
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "org-dg-chk-{gi}-{mi}"
                                                        )))
                                                        .w(px(14.0))
                                                        .h(px(14.0))
                                                        .rounded(px(3.5))
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .border_1()
                                                        .border_color(if is_checked {
                                                            Palette::accent()
                                                        } else {
                                                            Palette::border_strong()
                                                        })
                                                        .bg(if is_checked {
                                                            Palette::accent()
                                                        } else {
                                                            rgba(0x00000000)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                if this
                                                                    .selected_ids
                                                                    .contains(&jid_chk)
                                                                {
                                                                    this.selected_ids
                                                                        .remove(&jid_chk);
                                                                } else {
                                                                    this.selected_ids
                                                                        .insert(jid_chk.clone());
                                                                }
                                                                this.persist_selected_ids();
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .when(is_checked, |c| {
                                                            c.child(lucide_icon(
                                                                IconName::Check,
                                                                10.0,
                                                                Palette::accent_fg(),
                                                            ))
                                                        }),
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
                    }))
                    .overflow_y_scrollbar(),
            )
    }

    fn render_org_trash_preview_card(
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
    fn render_org_watermarks_pane(
        &self,
        qid: &str,
        rows: &[JobRowSummary],
        ov: Option<&TabOrganizeOverview>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let org = &self.organize_ui;
        let hits = ov.map(|o| o.ocr_detections.as_slice()).unwrap_or(&[]);
        let job_tags = ov.map(|o| &o.job_tags);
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
                            .flex_col()
                            .gap(px(3.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Watermark Extraction & Tagging"),
                                    )
                                    .when_some(self.ocr_engine.as_ref(), |d, eng| {
                                        d.child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(Palette::ok_soft())
                                                .text_size(px(10.0))
                                                .text_color(Palette::ok())
                                                .child(eng.active_engine_label.clone()),
                                        )
                                    })
                                    .when_some(self.vision_engine.as_ref(), |d, eng| {
                                        d.child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(Palette::accent_soft())
                                                .text_size(px(10.0))
                                                .text_color(Palette::accent_text())
                                                .child(eng.active_engine_label.clone()),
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
                                    "Extract Watermarks"
                                },
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    if this.organize_ui.active_ops.contains_key(&OrganizeOpKind::Watermarks) {
                                        return;
                                    }
                                    this.organize_ui.busy_ai = true;
                                    let (prog_shared, in_flight) = this.start_organize_op_poller(
                                        OrganizeOpProgress::initial(
                                            OrganizeOpKind::Watermarks,
                                            "Extracting watermarks",
                                            "Running watermark OCR",
                                        ),
                                        cx,
                                    );
                                    this.set_status("Running watermark OCR across tab videos…");
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let q = qid_ocr.clone();
                                    let q2 = qid_ocr.clone();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.tab_extract_watermarks_with_progress(
                                                    &q,
                                                    Some(prog_shared),
                                                )
                                            })
                                            .await;
                                        in_flight.store(false, Ordering::Relaxed);
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.active_ops.remove(&OrganizeOpKind::Watermarks);
                                            app.organize_ui.busy_ai = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::TagSuggestions)
                                                || app.organize_ui.active_ops.contains_key(&OrganizeOpKind::Faces);
                                            app.organize_ui.ocr_completed = true;
                                            match res {
                                                Ok(n) => {
                                                    app.set_status(format!(
                                                        "Detected {n} watermark candidate(s)."
                                                    ));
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
                d.child(self.render_org_op_progress_banner(prog))
            })
            .when_some(org.active_ops.get(&OrganizeOpKind::TagSuggestions), |d, prog| {
                d.child(self.render_org_op_progress_banner(prog))
            })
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
                                                    let _ = this.backend.tab_tag_resources(
                                                        std::slice::from_ref(&jid),
                                                        std::slice::from_ref(&tag_acc),
                                                    );
                                                    this.organize_ui.tag_suggestions.retain(|x| {
                                                        !(x.path == fpath && x.tag_name == tag_acc)
                                                    });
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
                                                let _ = this
                                                    .backend
                                                    .dismiss_tag_suggestion(&aid_dis, &tag_dis);
                                                this.organize_ui.tag_suggestions.retain(|x| {
                                                    !(x.asset_id == aid_dis && x.tag_name == tag_dis)
                                                });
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
                                            .child(
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(Palette::surface_elevated())
                                                    .text_color(Palette::muted())
                                                    .child(h.classification.clone()),
                                            ),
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
                                            match this.backend.tab_tag_resources(
                                                std::slice::from_ref(&jid),
                                                std::slice::from_ref(&suggested),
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
                                        div()
                                            .id(SharedString::from(format!("org-wm-ut-{i}-{ti}")))
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .px(px(6.0))
                                            .py(px(1.5))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .bg(Palette::accent_soft())
                                            .text_size(px(10.5))
                                            .text_color(Palette::accent_text())
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                let _ = this.backend.tab_untag_resource(&jid_u, &t_u);
                                                this.refresh_organize_overview(&q_u);
                                                cx.notify();
                                            }))
                                            .child(t)
                                            .child(lucide_icon(
                                                IconName::X,
                                                9.5,
                                                Palette::accent_text(),
                                            ))
                                    })),
                            )
                    })),
            )
            .overflow_y_scrollbar()
    }

    // =========================================================================
    // THIS TAB — 4. People & Faces
    // =========================================================================
    fn render_org_faces_pane(
        &self,
        qid: &str,
        ov: Option<&TabOrganizeOverview>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.ui_settings.faces_enabled {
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
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!("People & Faces ({})", groups.len())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Local-only face clustering. Label a person to tag all matching clips, merge duplicates, or split/exclude individual observations."),
                            ),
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
                                    let (prog_shared, in_flight) = this.start_organize_op_poller(
                                        OrganizeOpProgress::initial(
                                            OrganizeOpKind::Faces,
                                            "Detecting people",
                                            "Preparing files",
                                        ),
                                        cx,
                                    );
                                    this.set_status("Detecting and clustering faces locally…");
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    let q = qid_scan.clone();
                                    let q2 = qid_scan.clone();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                backend.tab_run_face_grouping_with_progress(
                                                    &q,
                                                    Some(prog_shared),
                                                )
                                            })
                                            .await;
                                        in_flight.store(false, Ordering::Relaxed);
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.active_ops.remove(&OrganizeOpKind::Faces);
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
                                                Err(e) => app.set_error(e),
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
                d.child(self.render_org_op_progress_banner(prog))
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
                let is_expanded =
                    org.expanded_face_group_id.as_deref() == Some(fg.group_id.as_str());
                let merge_src = org.merge_face_source_id.clone();
                let is_merge_src = merge_src.as_deref() == Some(fg.group_id.as_str());
                let crop_ok = fg
                    .sample_crop_path
                    .as_ref()
                    .map(std::path::PathBuf::from)
                    .filter(|p| p.is_file());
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
                                            img(cp)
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
                                        if is_expanded { "Hide Faces" } else { "Faces" },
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
                                        "Label & Tag",
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            let lbl = this
                                                .organize_ui
                                                .face_label_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            if lbl.is_empty() {
                                                this.set_error("Enter a person name in the label field first.");
                                                cx.notify();
                                                return;
                                            }
                                            match this
                                                .backend
                                                .tab_label_face_and_tag(&q_lbl, &gid, &lbl)
                                            {
                                                Ok(n) => {
                                                    this.set_status(format!(
                                                        "Labeled \"{lbl}\" and tagged {n} clip(s)."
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
                                                            img(cp)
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
    fn render_org_folder_pane(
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
                                cx.listener(|_this, _, window, cx| {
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
                            .child(org_toggle(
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
                            .child(org_toggle(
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
                                    org_toggle(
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
                        .children(prev.items.iter().take(100).map(|it| {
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
    fn render_org_catalog_dups_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let org = &self.organize_ui;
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
                                        org.catalog_dup_groups.len()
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
                            .gap(px(6.0))
                            .children(
                                [("all", "All"), ("exact", "Exact"), ("perceptual", "Perceptual")]
                                    .into_iter()
                                    .map(|(k, lbl)| {
                                        modal_btn(
                                            SharedString::from(format!("org-cd-flt-{k}")),
                                            lbl,
                                            org.catalog_dup_filter == k,
                                            cx.listener(move |this, _, _, cx| {
                                                this.organize_ui.catalog_dup_filter = k;
                                                let kind = if k == "all" { None } else { Some(k) };
                                                if let Ok(gs) =
                                                    this.backend.duplicates_list_groups(kind)
                                                {
                                                    this.organize_ui.catalog_dup_groups = gs;
                                                }
                                                cx.notify();
                                            }),
                                        )
                                    }),
                            )
                            .child(modal_btn(
                                "org-cd-scan",
                                if org.active_ops.contains_key(&OrganizeOpKind::CatalogDuplicates) {
                                    "Scanning…"
                                } else {
                                    "Scan Duplicates & Similar"
                                },
                                true,
                                cx.listener(|this, _, _, cx| {
                                    if this.organize_ui.active_ops.contains_key(&OrganizeOpKind::CatalogDuplicates) {
                                        return;
                                    }
                                    this.organize_ui.busy_scan = true;
                                    let (prog_shared, in_flight) = this.start_organize_op_poller(
                                        OrganizeOpProgress::initial(
                                            OrganizeOpKind::CatalogDuplicates,
                                            "Catalog duplicates",
                                            "Starting scan",
                                        ),
                                        cx,
                                    );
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
                                                let sum = backend.duplicates_run_scan_with_progress(
                                                    sha,
                                                    perc,
                                                    Some(prog_shared),
                                                )?;
                                                let gs = backend
                                                    .duplicates_list_groups(kind_opt.as_deref())?;
                                                Ok::<_, String>((sum, gs))
                                            })
                                            .await;
                                        in_flight.store(false, Ordering::Relaxed);
                                        let _ = this.update(cx, |app, cx| {
                                            app.organize_ui.active_ops.remove(&OrganizeOpKind::CatalogDuplicates);
                                            app.organize_ui.busy_scan = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::TabDuplicates);
                                            app.organize_ui.catalog_dup_scanned = true;
                                            match res {
                                                Ok((sum, gs)) => {
                                                    app.set_status(format!(
                                                        "Catalog duplicates: {} exact, {} perceptual.",
                                                        sum.exact_groups_found,
                                                        sum.perceptual_pairs_found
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
                            )),
                    ),
            )
            .when_some(org.active_ops.get(&OrganizeOpKind::CatalogDuplicates), |d, prog| {
                d.child(self.render_org_op_progress_banner(prog))
            })
            .when(org.catalog_dup_groups.is_empty(), |d| {
                d.child(
                    div()
                        .p(px(20.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("No catalog duplicate groups loaded. Click \"Scan Duplicates & Similar\" above to analyze your Catalog Library."),
                )
            })
            .children(org.catalog_dup_groups.iter().enumerate().map(|(gi, grp)| {
                let selected_keeper: Option<String> = org
                    .catalog_dup_keeper_by_group
                    .get(&grp.group_id)
                    .filter(|cid| grp.members.iter().any(|m| &m.entry.asset_id == *cid))
                    .cloned()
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
                                    ),
                            )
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
    fn render_org_batch_pane(&self, _rows: &[JobRowSummary], cx: &mut Context<Self>) -> impl IntoElement {
        let org = &self.organize_ui;
        let selected_keys: Vec<String> = self
            .library_ui
            .selected_keys
            .iter()
            .cloned()
            .collect();
        let keys_preview = selected_keys.clone();
        let mode = org.batch_mode;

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
                                                if let Ok(h) =
                                                    this.backend.organize_list_history()
                                                {
                                                    this.organize_ui.batch_history = h;
                                                }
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
                                                this.set_status(format!(
                                                    "Batch preview: {} valid, {} collision(s), {} error(s).",
                                                    prev.valid_count,
                                                    prev.collision_count,
                                                    prev.error_count
                                                ));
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
                        .child(org_toggle(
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
                                                        if let Ok(h) =
                                                            this.backend.organize_list_history()
                                                        {
                                                            this.organize_ui.batch_history = h;
                                                        }
                                                    }
                                                    Err(e) => this.set_error(e),
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                            )
                            .children(prev.items.iter().take(80).map(|it| {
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
                        .when(org.batch_history.is_empty(), |d2| {
                            d2.child(
                                div()
                                    .text_color(Palette::muted())
                                    .child("No recorded batch rename/move operations yet."),
                            )
                        })
                        .children(org.batch_history.iter().enumerate().map(|(i, h)| {
                            let op_id = h.id.clone();
                            let can_undo = h.undone_at.is_none();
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
                                                    h.entries.len()
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_color(Palette::muted())
                                                .child(format!("State: {}", h.state)),
                                        ),
                                )
                                .when(can_undo, |b| {
                                    b.child(modal_btn(
                                        SharedString::from(format!("org-bm-undo-{i}")),
                                        "Undo",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            match this.backend.organize_undo(&op_id) {
                                                Ok(res) => {
                                                    this.set_status(format!(
                                                        "Undid operation: {} succeeded, {} failed.",
                                                        res.succeeded, res.failed
                                                    ));
                                                    if let Ok(hist) =
                                                        this.backend.organize_list_history()
                                                    {
                                                        this.organize_ui.batch_history = hist;
                                                    }
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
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
    fn render_org_catalog_people_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                                    img(cp)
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
    fn render_org_integrity_pane(&self, rows: &[JobRowSummary], cx: &mut Context<Self>) -> impl IntoElement {
        let org = &self.organize_ui;
        let selected_path = self
            .selected_job_id
            .as_deref()
            .and_then(|sid| rows.iter().find(|r| r.id == sid))
            .map(|r| r.source_path.clone())
            .unwrap_or_default();
        let path_par2 = selected_path.clone();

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
                            .items_center()
                            .justify_between()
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
                                            .child("Archival Integrity & PAR2 Parity"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Verify file checksums, create PAR2 recovery parity sets, and review recent integrity checks."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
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

    // =========================================================================
    // Right Sidebar Setup & Detail cards (kept for Organize sidebar parity)
    // =========================================================================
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
        let qid_scan = qid.clone();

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
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(lucide_icon(IconName::Copy, 12.5, Palette::accent_text()))
                                .child("Duplicate Scan Options"),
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
                            "org-sb-sha256",
                            "Exact + SHA-256",
                            org.also_sha256,
                            cx.listener(|this, _, _, cx| {
                                this.organize_ui.also_sha256 = !this.organize_ui.also_sha256;
                                cx.notify();
                            }),
                        ))
                        .child(org_toggle(
                            "org-sb-perceptual",
                            &format!("Perceptual ({:.0}%)", org.similarity_pct),
                            org.include_perceptual,
                            cx.listener(|this, _, _, cx| {
                                this.organize_ui.include_perceptual =
                                    !this.organize_ui.include_perceptual;
                                cx.notify();
                            }),
                        )),
                )
                .child(modal_btn(
                    "org-sb-run-dedupe",
                    if org.active_ops.contains_key(&OrganizeOpKind::TabDuplicates) {
                        "Scanning…"
                    } else {
                        "Run Duplicate Scan"
                    },
                    true,
                    cx.listener(move |this, _, _, cx| {
                        if this.organize_ui.active_ops.contains_key(&OrganizeOpKind::TabDuplicates) {
                            return;
                        }
                        this.organize_ui.busy_scan = true;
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
                                    )
                                })
                                .await;
                            in_flight.store(false, Ordering::Relaxed);
                            let _ = this.update(cx, |app, cx| {
                                app.organize_ui.active_ops.remove(&OrganizeOpKind::TabDuplicates);
                                app.organize_ui.busy_scan = app.organize_ui.active_ops.contains_key(&OrganizeOpKind::CatalogDuplicates);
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
                                app.reload_meta_only(cx);
                            });
                        })
                        .detach();
                    }),
                ))
                .when_some(org.active_ops.get(&OrganizeOpKind::TabDuplicates), |d, prog| {
                    d.child(self.render_org_op_progress_banner(prog))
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
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Assigned Tags (click × to remove)"),
                        )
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
                                        .child(lucide_icon(
                                            IconName::X,
                                            10.0,
                                            Palette::accent_text(),
                                        ))
                                })),
                        )
                        .into_any_element(),
                );
            }
        }
        cards
    }
}

fn is_image_path(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".png")
        || lower.ends_with(".webp")
        || lower.ends_with(".bmp")
        || lower.ends_with(".gif")
        || lower.ends_with(".tif")
        || lower.ends_with(".tiff")
        || lower.ends_with(".heic")
        || lower.ends_with(".heif")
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
        .bg(if on {
            Palette::accent_soft()
        } else {
            Palette::surface()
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
            Palette::muted()
        })
        .on_click(on_click)
        .child(label.to_string())
}
