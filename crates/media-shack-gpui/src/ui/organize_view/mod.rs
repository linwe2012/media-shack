mod duplicate_compare;
mod panes_catalog;
mod panes_media;
mod sidebar_panels;

use crate::ui::app_shell::{format_thousands, MediaShackApp};
use crate::backend_ext::{OrganizeOpKind, OrganizeOpProgress};
use crate::duplicates::DuplicateGroup;
use crate::integrity::IntegrityCheckRecord;
use crate::intelligence::{FaceGroupRecord, FaceObservationRecord};
use media_shack_core::app_service::organize_ai::TagSuggestionReport;
use crate::models::{MoveByTagResult, QueueTab, TabOrganizeOverview, TrashPreviewPlan};
use crate::organize::{FileOpPreviewResult, OperationHistorySummary};
use crate::ui::components::{empty_media_actions, lucide_icon, modal_btn, progress_bar, sidebar_card, CTRL_H_MD, CTRL_RADIUS_MD};
use crate::ui::slider::{MediaSlider, MediaSliderEvent};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::scroll::ScrollableElement;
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

enum CatalogScanStatus {
    Idle,
    Complete,
    Sampled,
    Stopped,
    Failed(String),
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

pub(in crate::ui) const HISTORY_PAGE_SIZE: usize = 50;

pub struct OrganizeUiState {
    review_pages: HashMap<(String, &'static str), (String, usize)>,
    pub side_tab: OrganizeSideTab,
    pub sidebar_collapsed: bool,
    pub largest_scroll_handle: UniformListScrollHandle,
    pub also_sha256: bool,
    pub include_perceptual: bool,
    pub similarity_pct: f64,
    pub similarity_slider: Entity<MediaSlider>,
    pub similario_settings: media_shack_core::duplicates::SimilarioSettings,
    pub duration_tol_slider: Entity<MediaSlider>,
    pub busy_scan: bool,
    pub busy_ai: bool,
    pub active_ops: HashMap<OrganizeOpKind, OrganizeOpProgress>,
    pub active_op_controls: HashMap<OrganizeOpKind, (Arc<AtomicBool>, Arc<AtomicBool>)>,
    pub op_poll_tick: u64,
    pub dedupe_completed: bool,
    pub ocr_completed: bool,
    pub faces_completed: bool,
    pub overview: Option<TabOrganizeOverview>,
    pub overview_queue_id: Option<String>,
    pub tag_reports: HashMap<String, TagSuggestionReport>,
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
    catalog_dup_status: CatalogScanStatus,
    catalog_compare: duplicate_compare::CatalogCompare,
    catalog_dup_loaded_filter: &'static str,
    catalog_dup_loading: bool,
    catalog_dup_queued: bool,
    catalog_dup_error: Option<String>,
    pub catalog_dup_keeper_by_group: HashMap<String, String>,
    pub catalog_face_groups: Vec<FaceGroupRecord>,
    pub batch_mode: &'static str,
    pub batch_copy_only: bool,
    pub batch_template_input: Entity<InputState>,
    pub batch_find_input: Entity<InputState>,
    pub batch_replace_input: Entity<InputState>,
    pub batch_dest_input: Entity<InputState>,
    pub batch_preview: Option<FileOpPreviewResult>,
    pub batch_history: Vec<OperationHistorySummary>,
    pub history_page: usize,
    pub history_revision: u64,
    pub history_loading: bool,
    pub history_error: Option<String>,
    pub history_undo_id: Option<String>,
    pub history_result: Option<String>,
    pub integrity_history: Vec<IntegrityCheckRecord>,
    pub integrity_target_input: Entity<InputState>,
    pub tag_input: Entity<InputState>,
    pub custom_vocab_input: Entity<InputState>,
    pub face_label_input: Entity<InputState>,
    pub move_tag_input: Entity<InputState>,
    pub move_dest_input: Entity<InputState>,
    pub vision_downloading: bool,
    pub vision_download_error: Option<String>,
    pub face_downloading: bool,
    pub face_download_error: Option<String>,
}

impl OrganizeUiState {
    pub fn new(
        initial_similario: media_shack_core::duplicates::SimilarioSettings,
        initial_custom_vocab: Vec<String>,
        window: &mut Window,
        cx: &mut Context<MediaShackApp>,
    ) -> Self {
        let tag_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Comma-separated tags (e.g. travel, favorite)")
        });
        let custom_vocab_default = initial_custom_vocab.join(", ");
        let custom_vocab_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Keywords to auto-tag (e.g. cosplay, guitar, neon)")
                .default_value(custom_vocab_default)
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
        let similarity_slider = cx.new(|_| MediaSlider::new(50.0, 99.0, 1.0, 88.0));
        cx.subscribe(&similarity_slider, |this, _, ev: &MediaSliderEvent, cx| {
            let MediaSliderEvent::Change(val) = *ev;
            this.organize_ui.similarity_pct = (val as f64).round().clamp(50.0, 99.0);
            cx.notify();
        })
        .detach();
        let dur_init = initial_similario.duration_tolerance_pct.clamp(5.0, 100.0) as f32;
        let duration_tol_slider = cx.new(|_| MediaSlider::new(5.0, 100.0, 5.0, dur_init));
        cx.subscribe(
            &duration_tol_slider,
            |this, _, ev: &MediaSliderEvent, cx| {
                let MediaSliderEvent::Change(val) = *ev;
                this.organize_ui.similario_settings.duration_tolerance_pct =
                    (val as f64).round().clamp(5.0, 100.0);
                if let Err(e) = this
                    .backend
                    .set_similario_settings(&this.organize_ui.similario_settings)
                {
                    this.set_error(e);
                }
                cx.notify();
            },
        )
        .detach();
        Self {
            review_pages: HashMap::new(),
            side_tab: OrganizeSideTab::Largest,
            sidebar_collapsed: false,
            largest_scroll_handle: UniformListScrollHandle::new(),
            also_sha256: false,
            include_perceptual: true,
            similarity_pct: 88.0,
            similarity_slider,
            similario_settings: initial_similario,
            duration_tol_slider,
            busy_scan: false,
            busy_ai: false,
            active_ops: HashMap::new(),
            active_op_controls: HashMap::new(),
            op_poll_tick: 0,
            dedupe_completed: false,
            ocr_completed: false,
            faces_completed: false,
            overview: None,
            overview_queue_id: None,
            tag_reports: HashMap::new(),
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
            catalog_dup_status: CatalogScanStatus::Idle,
            catalog_compare: duplicate_compare::CatalogCompare::new(window, cx),
            catalog_dup_loaded_filter: "all",
            catalog_dup_loading: false,
            catalog_dup_queued: false,
            catalog_dup_error: None,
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
            history_page: 0,
            history_revision: 0,
            history_loading: false,
            history_error: None,
            history_undo_id: None,
            history_result: None,
            integrity_history: Vec::new(),
            integrity_target_input,
            tag_input,
            custom_vocab_input,
            face_label_input,
            move_tag_input,
            move_dest_input,
            vision_downloading: false,
            vision_download_error: None,
            face_downloading: false,
            face_download_error: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum StatusTone {
    Idle,
    Running,
    Done,
}

pub(super) fn tag_origin_badge(source: &str) -> (&'static str, Rgba, Rgba) {
    match source {
        "ocr_watermark" => ("OCR Watermark", Palette::warn_soft(), Palette::warn()),
        "ocr_text" => ("OCR Text", Palette::surface_elevated(), Palette::muted()),
        "ai_vision" | "ai_vision_accepted" => {
            ("Visual AI", Palette::accent_soft(), Palette::accent_text())
        }
        "ai_suggested" => ("Learned", Palette::ok_soft(), Palette::ok()),
        "face_group" => ("Face", Palette::accent_soft(), Palette::accent_text()),
        _ => ("Manual", Palette::surface_elevated(), Palette::muted()),
    }
}

pub(super) fn tag_origin_short(source: &str) -> &'static str {
    match source {
        "ocr_watermark" => "OCR",
        "ocr_text" => "Text",
        "ai_vision" | "ai_vision_accepted" => "Visual AI",
        "ai_suggested" => "Learned",
        "face_group" => "Face",
        _ => "Manual",
    }
}

impl MediaShackApp {
    pub(in crate::ui) fn start_organize_op_poller(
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
            let mut last_overview_rev: u64 = 0;
            let mut last_overview_refresh = std::time::Instant::now();
            while flight_poll.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if !flight_poll.load(Ordering::Relaxed) {
                    break;
                }
                let snap = prog_poll.lock().ok().map(|p| p.clone());
                let should_refresh_overview = snap.as_ref().is_some_and(|s| {
                    s.kind == OrganizeOpKind::Watermarks
                        && s.items_completed_rev > last_overview_rev
                        && last_overview_refresh.elapsed() >= Duration::from_millis(800)
                });
                if should_refresh_overview {
                    if let Some(ref s) = snap {
                        last_overview_rev = s.items_completed_rev;
                    }
                    last_overview_refresh = std::time::Instant::now();
                }
                let res = this.update(cx, |app, cx| {
                    if let Some(s) = snap {
                        app.organize_ui.active_ops.insert(s.kind, s);
                    }
                    if should_refresh_overview {
                        let qid = app.active_queue_id();
                        if !qid.is_empty() {
                            app.refresh_organize_overview(&qid);
                        }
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

    pub(in crate::ui) fn render_org_op_progress_banner(
        &self,
        prog: &OrganizeOpProgress,
        cx: &mut Context<Self>,
    ) -> Div {
        let kind = prog.kind;
        let has_controls = self.organize_ui.active_op_controls.contains_key(&kind);
        let is_paused = self
            .organize_ui
            .active_op_controls
            .get(&kind)
            .map(|(_, p)| p.load(Ordering::Relaxed))
            .unwrap_or(prog.paused);
        let pct = prog.pct.unwrap_or(0.0).clamp(0.0, 100.0);
        let fill_ratio = if prog.pct.is_some() {
            (pct / 100.0).clamp(0.03, 1.0) as f32
        } else {
            let phase = ((self.organize_ui.op_poll_tick % 20) as f32) / 20.0;
            0.25 + 0.5 * (1.0 - (2.0 * phase - 1.0).abs())
        };
        let count_str = if prog.total > 0 {
            format!(
                "{}/{}",
                format_thousands(prog.done),
                format_thousands(prog.total)
            )
        } else {
            String::new()
        };
        let completed = if prog.completed_items > 0 {
            prog.completed_items
        } else {
            prog.done
        };
        let elapsed = if prog.active_elapsed_secs > 0.0 {
            prog.active_elapsed_secs
        } else {
            prog.started_at.elapsed().as_secs_f64()
        };
        let (speed_str, eta_str) =
            if !is_paused && completed >= 1 && elapsed >= 0.25 && prog.total > 0 {
                let rate = completed as f64 / elapsed;
                let spd = if rate >= 1.0 {
                    format!("{rate:.1} files/s")
                } else {
                    format!("{:.1} files/min", rate * 60.0)
                };
                let rem = prog.total.saturating_sub(completed);
                let eta = if rem > 0 && rate > 0.0 {
                    let secs = (rem as f64 / rate).round() as u64;
                    if secs >= 3600 {
                        format!("ETA {}h {:02}m", secs / 3600, (secs % 3600) / 60)
                    } else if secs >= 60 {
                        format!("ETA {}m {:02}s", secs / 60, secs % 60)
                    } else {
                        format!("ETA {secs}s")
                    }
                } else {
                    String::new()
                };
                (spd, eta)
            } else {
                (String::new(), String::new())
            };
        let pct_str = if is_paused {
            "Paused".to_string()
        } else {
            match prog.pct {
                Some(p) => format!("{:.0}%", p.clamp(0.0, 100.0)),
                None => "Working…".to_string(),
            }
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
            .border_color(if is_paused {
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
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .flex_1()
                            .child(lucide_icon(
                                if is_paused {
                                    IconName::Pause
                                } else {
                                    IconName::RefreshCw
                                },
                                12.0,
                                if is_paused {
                                    Palette::warn()
                                } else {
                                    Palette::accent_text()
                                },
                            ))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(if is_paused {
                                        format!("{} · Paused", prog.label)
                                    } else if prog.phase.is_empty() {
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
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .when(!count_str.is_empty(), |d| {
                                d.child(div().text_color(Palette::muted()).child(count_str))
                            })
                            .when(prog.cached_count > 0, |d| {
                                d.child(
                                    div()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded_full()
                                        .bg(Palette::ok_soft())
                                        .text_size(px(10.0))
                                        .text_color(Palette::ok())
                                        .child(format!(
                                            "{} cached",
                                            format_thousands(prog.cached_count)
                                        )),
                                )
                            })
                            .when(!speed_str.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_color(Palette::muted())
                                        .child(format!("· {speed_str}")),
                                )
                            })
                            .when(!eta_str.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_color(Palette::muted())
                                        .child(format!("· {eta_str}")),
                                )
                            })
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_paused {
                                        Palette::warn()
                                    } else {
                                        Palette::accent_text()
                                    })
                                    .child(pct_str),
                            )
                            .when(has_controls, |d| {
                                let op_noun = match kind {
                                    OrganizeOpKind::Watermarks => "AI tag extraction",
                                    OrganizeOpKind::Faces => "face scan",
                                    _ => "duplicate scan",
                                };
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("org-op-pause-{kind:?}")))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::text())
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some((_, pause)) =
                                                this.organize_ui.active_op_controls.get(&kind)
                                            {
                                                let next = !pause.load(Ordering::Relaxed);
                                                pause.store(next, Ordering::Relaxed);
                                                if let Some(op) =
                                                    this.organize_ui.active_ops.get_mut(&kind)
                                                {
                                                    op.paused = next;
                                                }
                                                cx.notify();
                                            }
                                        }))
                                        .child(if is_paused { "Resume" } else { "Pause" }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("org-op-stop-{kind:?}")))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::danger())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some((cancel, pause)) =
                                                this.organize_ui.active_op_controls.get(&kind)
                                            {
                                                cancel.store(true, Ordering::Relaxed);
                                                pause.store(false, Ordering::Relaxed);
                                                this.set_status(format!("Stopping {op_noun}…"));
                                                cx.notify();
                                            }
                                        }))
                                        .child("Stop"),
                                )
                            }),
                    ),
            )
            .child(progress_bar(
                fill_ratio,
                5.0,
                if is_paused {
                    Palette::warn()
                } else {
                    Palette::accent()
                },
            ))
            .when(!prog.current_file.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(Palette::muted())
                        .truncate()
                        .child(prog.current_file.clone()),
                )
            })
            .when(!prog.live_feed.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .pt(px(5.0))
                        .mt(px(2.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .children(prog.live_feed.iter().take(5).map(|entry| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .text_size(px(10.5))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_color(Palette::muted())
                                                .truncate()
                                                .child(entry.filename.clone()),
                                        )
                                        .when(entry.from_cache, |el| {
                                            el.child(
                                                div()
                                                    .px(px(4.0))
                                                    .py(px(0.5))
                                                    .rounded(px(4.0))
                                                    .bg(Palette::ok_soft())
                                                    .text_size(px(9.5))
                                                    .text_color(Palette::ok())
                                                    .flex_shrink_0()
                                                    .child("Cached"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .flex_wrap()
                                        .justify_end()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .when(entry.tags.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(Palette::muted())
                                                    .child("No tags"),
                                            )
                                        })
                                        .children(entry.tags.iter().take(5).map(|t| {
                                            let (_, bg, fg) = tag_origin_badge(&t.kind);
                                            let short = tag_origin_short(&t.kind);
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(999.0))
                                                .bg(bg)
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(fg)
                                                .child(format!("{short} · {}", t.name))
                                        })),
                                )
                        })),
                )
            })
    }

    pub(in crate::ui) fn refresh_organize_overview(&mut self, queue_id: &str) {
        if let Ok(ov) = self.backend.tab_get_organize_overview(queue_id) {
            self.organize_ui.overview = Some(ov);
            self.organize_ui.overview_queue_id = Some(queue_id.to_string());
        }
    }

    pub(in crate::ui) fn select_organize_side_tab(&mut self, next: OrganizeSideTab, cx: &mut Context<Self>) {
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
            OrganizeSideTab::CatalogDups => self.refresh_catalog_duplicate_groups(cx),
            OrganizeSideTab::Batch => self.refresh_operation_history(cx),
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
    pub(in crate::ui) fn render_organize_workspace(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let qid = active_tab
            .as_ref()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        let rows = self
            .active_rows()
            .cloned()
            .unwrap_or_else(|| Arc::new(Vec::new()));
        let total_count = self.filter.cached_active_count.max(rows.len());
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
                Some(pct) => (
                    format!("{:.0}%", pct.clamp(0.0, 100.0)),
                    StatusTone::Running,
                ),
                None => ("Running…".to_string(), StatusTone::Running),
            }
        };
        let dedupe_status = if let Some(p) = org.active_ops.get(&OrganizeOpKind::TabDuplicates) {
            fmt_running(p)
        } else if !groups.is_empty() {
            (
                format!("{} grp", format_thousands(groups.len())),
                StatusTone::Done,
            )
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

        let cat_dup_status = if let Some(p) = org.active_ops.get(&OrganizeOpKind::CatalogDuplicates)
        {
            fmt_running(p)
        } else if matches!(org.catalog_dup_status, CatalogScanStatus::Stopped) {
            ("Stopped".to_string(), StatusTone::Idle)
        } else if matches!(org.catalog_dup_status, CatalogScanStatus::Failed(_)) {
            ("Failed".to_string(), StatusTone::Idle)
        } else if !matches!(org.catalog_dup_status, CatalogScanStatus::Idle) || !org.catalog_dup_groups.is_empty() {
            (
                format!("{} grp", org.catalog_dup_groups.len()),
                StatusTone::Done,
            )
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

        type SideTabItem<'a> = (
            OrganizeSideTab,
            &'a str,
            IconName,
            Option<(String, StatusTone)>,
        );
        let tab_items: Vec<SideTabItem<'_>> = vec![
            (
                OrganizeSideTab::Largest,
                "Largest",
                IconName::HardDrive,
                Some((format_thousands(total_count), StatusTone::Idle)),
            ),
            (
                OrganizeSideTab::Duplicates,
                "Duplicates",
                IconName::Copy,
                Some(dedupe_status),
            ),
            (
                OrganizeSideTab::Watermarks,
                "Watermarks",
                IconName::Tag,
                Some(ocr_status),
            ),
            (
                OrganizeSideTab::Faces,
                "People",
                IconName::Users,
                Some(face_status),
            ),
            (
                OrganizeSideTab::Folder,
                "Sort Folder",
                IconName::FolderOpen,
                Some(folder_status),
            ),
        ];

        let mut tool_items: Vec<SideTabItem<'_>> = vec![
            (
                OrganizeSideTab::Library,
                "Library",
                IconName::Database,
                None,
            ),
            (
                OrganizeSideTab::CatalogDups,
                "Catalog Duplicates",
                IconName::Layers,
                Some(cat_dup_status),
            ),
            (
                OrganizeSideTab::Batch,
                "Batch Rename",
                IconName::Pencil,
                None,
            ),
        ];
        if self.settings.ui_settings.faces_enabled {
            tool_items.push((
                OrganizeSideTab::CatalogPeople,
                "People",
                IconName::Users,
                None,
            ));
        }
        tool_items.push((
            OrganizeSideTab::Integrity,
            "Integrity",
            IconName::ShieldCheck,
            None,
        ));
        tool_items.push((
            OrganizeSideTab::Tasks,
            "Tasks",
            IconName::ListTodo,
            Some(tasks_status),
        ));

        let sidebar_collapsed = self.organize_ui.sidebar_collapsed;
        let collapse_toggle = div()
            .id("org-side-collapse-toggle")
            .flex()
            .items_center()
            .justify_center()
            .when(sidebar_collapsed, |el| el.w_full().h(px(28.0)))
            .when(!sidebar_collapsed, |el| el.w(px(22.0)).h(px(22.0)))
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(Palette::hover_bg()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.organize_ui.sidebar_collapsed = !this.organize_ui.sidebar_collapsed;
                cx.notify();
            }))
            .child(lucide_icon(
                if sidebar_collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronLeft
                },
                13.0,
                Palette::muted(),
            ));

        let side_rail = div()
            .id("org-side-rail")
            .w(if sidebar_collapsed {
                px(48.0)
            } else {
                px(214.0)
            })
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(if sidebar_collapsed { px(6.0) } else { px(8.0) })
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .child(if sidebar_collapsed {
                div().pb(px(2.0)).child(collapse_toggle)
            } else {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(8.0))
                    .pr(px(2.0))
                    .pt(px(2.0))
                    .pb(px(3.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::muted())
                            .child("THIS TAB"),
                    )
                    .child(collapse_toggle)
            })
            .children(tab_items.into_iter().map(|(tab, label, icon, badge)| {
                self.render_org_side_btn(tab, label, icon, badge, cx)
            }))
            .child(if sidebar_collapsed {
                div()
                    .h(px(1.0))
                    .mx(px(4.0))
                    .my(px(4.0))
                    .bg(Palette::border())
            } else {
                div()
                    .px(px(8.0))
                    .pt(px(10.0))
                    .pb(px(3.0))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::muted())
                    .child("LIBRARY & TOOLS")
            })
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
                OrganizeSideTab::Faces => {
                    self.render_org_faces_pane(&qid, ov, cx).into_any_element()
                }
                OrganizeSideTab::Folder => {
                    self.render_org_folder_pane(&qid, ov, cx).into_any_element()
                }
                OrganizeSideTab::Library => self.render_library_view(cx).into_any_element(),
                OrganizeSideTab::CatalogDups => {
                    self.render_org_catalog_dups_pane(cx).into_any_element()
                }
                OrganizeSideTab::Batch => self.render_org_batch_pane(&rows, cx).into_any_element(),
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

    pub(in crate::ui) fn render_org_side_btn(
        &self,
        tab: OrganizeSideTab,
        label: &'static str,
        icon: IconName,
        badge: Option<(String, StatusTone)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.organize_ui.side_tab == tab;
        let collapsed = self.organize_ui.sidebar_collapsed;
        let icon_color = if active {
            Palette::accent_text()
        } else {
            Palette::muted()
        };
        let base = div()
            .id(SharedString::from(format!("org-side-{tab:?}")))
            .relative()
            .flex()
            .items_center()
            .when(collapsed, |el| el.justify_center().px(px(0.0)).py(px(7.0)))
            .when(!collapsed, |el| {
                el.justify_between().gap(px(6.0)).px(px(8.0)).py(px(6.0))
            })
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
            }));

        if collapsed {
            let dot_color = badge.as_ref().and_then(|(_, tone)| match tone {
                StatusTone::Running => Some(Palette::accent_text()),
                StatusTone::Done => Some(Palette::ok()),
                StatusTone::Idle => None,
            });
            base.child(lucide_icon(icon, 15.0, icon_color))
                .when_some(dot_color, |el, color| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .right(px(5.0))
                            .w(px(5.0))
                            .h(px(5.0))
                            .rounded_full()
                            .bg(color),
                    )
                })
        } else {
            base.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .min_w_0()
                    .flex_1()
                    .child(lucide_icon(icon, 13.0, icon_color))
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
    }

    pub(in crate::ui) fn render_org_empty_tab_pane(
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
                    .child(empty_media_actions(
                        "org-empty-folder",
                        "org-empty-files",
                        cx.listener(|this, _, _, cx| {
                            this.trigger_add_folder(cx);
                        }),
                        cx.listener(|this, _, _, cx| {
                            this.trigger_add_files(cx);
                        }),
                    )),
            )
    }

}

struct HoverTooltip {
    text: SharedString,
}

impl Render for HoverTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(260.0))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(7.0))
            .bg(Palette::surface_elevated())
            .border_1()
            .border_color(Palette::border_strong())
            .shadow_md()
            .text_xs()
            .text_color(Palette::text())
            .child(self.text.clone())
    }
}

pub(super) fn org_label_with_hint(
    id: &'static str,
    label: &'static str,
    hint: &'static str,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(5.0))
        .cursor_default()
        .tooltip(move |_window, cx| cx.new(|_| HoverTooltip { text: hint.into() }).into())
        .child(div().text_color(Palette::muted()).child(label))
        .child(
            div()
                .w(px(14.0))
                .h(px(14.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(Palette::surface_elevated())
                .border_1()
                .border_color(Palette::border())
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Palette::muted())
                .child("?"),
        )
}

pub(super) fn org_sb_tags_card(tags: &[String]) -> Div {
    sidebar_card()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Palette::text())
                .child(format!("Tags in This Tab ({})", tags.len())),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.0))
                .when(tags.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(Palette::muted())
                            .child(
                            "No tags yet — extract watermarks, group faces, or add tags manually.",
                        ),
                    )
                })
                .children(tags.iter().map(|t| {
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(Palette::accent_soft())
                        .text_size(px(10.5))
                        .text_color(Palette::accent_text())
                        .child(t.clone())
                })),
        )
}

impl MediaShackApp {
    pub(in crate::ui) fn start_model_download_poll_timer(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            let still_active = this
                .update(cx, |app, cx| {
                    let active = app.settings.ocr_downloading
                        || app.organize_ui.vision_downloading
                        || app.organize_ui.face_downloading
                        || app.settings.resource_downloading.is_some();
                    app.notify_settings_view(cx);
                    cx.notify();
                    active
                })
                .unwrap_or(false);
            if !still_active {
                break;
            }
        })
        .detach();
    }

    pub(in crate::ui) fn render_model_download_btn(
        id: impl Into<ElementId>,
        kind: &str,
        downloading: bool,
        primary: bool,
        idle_label: &'static str,
        active_label: &'static str,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Div {
        if !downloading {
            return div().child(modal_btn(id, idle_label, primary, on_click));
        }
        fn fmt_dl_bytes(b: u64) -> String {
            const MB: f64 = 1024.0 * 1024.0;
            const KB: f64 = 1024.0;
            if (b as f64) >= MB {
                format!("{:.1} MB", b as f64 / MB)
            } else if (b as f64) >= KB {
                format!("{:.0} KB", b as f64 / KB)
            } else {
                format!("{b} B")
            }
        }
        let prog = crate::intelligence::get_model_download_progress(kind).filter(|p| p.active);
        let fill_frac = prog
            .as_ref()
            .and_then(|p| p.percent)
            .map(|pct| (pct / 100.0).clamp(0.03, 1.0) as f32)
            .unwrap_or(0.12);
        let pct_part = prog
            .as_ref()
            .and_then(|p| p.percent)
            .map(|pct| format!("{pct:.0}%"))
            .unwrap_or_else(|| "…".to_string());
        let detail = prog.map(|p| {
            let file_part = if p.file_count > 1 {
                format!("{} ({}/{})", p.file_label, p.file_index, p.file_count)
            } else {
                p.file_label
            };
            let bytes_part = match p.total_bytes {
                Some(total) => format!(
                    "{} / {}",
                    fmt_dl_bytes(p.downloaded_bytes),
                    fmt_dl_bytes(total)
                ),
                None => fmt_dl_bytes(p.downloaded_bytes),
            };
            format!("{file_part} · {bytes_part}")
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .w_full()
            .child(
                div()
                    .id(id.into())
                    .relative()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .h(px(CTRL_H_MD))
                    .px(px(12.0))
                    .rounded(px(CTRL_RADIUS_MD))
                    .bg(Palette::surface_elevated())
                    .border_1()
                    .border_color(Palette::accent())
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::text())
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(relative(fill_frac))
                            .bg(Palette::accent_soft()),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .w_full()
                            .child(div().min_w_0().truncate().child(active_label))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(Palette::accent())
                                    .child(pct_part),
                            ),
                    ),
            )
            .when_some(detail, |col, txt| {
                col.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(Palette::muted())
                        .truncate()
                        .child(txt),
                )
            })
    }
}

impl MediaShackApp {
    fn organize_review_page(
        &self,
        id: &'static str,
        revision: &str,
        total: usize,
        size: usize,
        cx: &mut Context<Self>,
    ) -> crate::ui::components::review::ReviewPage {
        let key = (self.active_queue_id(), id);
        let requested = self.organize_ui.review_pages.get(&key)
            .filter(|(saved, _)| saved == revision)
            .map(|(_, page)| *page)
            .unwrap_or_default();
        let revision = revision.to_owned();
        crate::ui::components::review::review_page(
            id, total, requested, size, cx, move |app, page| {
                app.organize_ui.review_pages.insert(key.clone(), (revision.clone(), page));
            },
        )
    }
}
