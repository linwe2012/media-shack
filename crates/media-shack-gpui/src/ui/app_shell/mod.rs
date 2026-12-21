mod chrome;
mod context_menu;
mod edit_view;
pub(in crate::ui) mod encode_setup;
mod encode_strip;
pub(in crate::ui) mod filters;
mod helpers;
mod import_ops;
mod inline_preview;
mod navigation;
mod table_views;
#[cfg(all(test, feature = "queue-benchmark", debug_assertions))]
mod navigation_render_tests;
#[cfg(all(test, feature = "queue-benchmark", debug_assertions))]
mod workflow_render_tests;
mod playground_view;
mod posters;
mod settings_view;
mod sidebar;
pub(in crate::ui) mod state;
mod tab_setup_sync;
mod tools_modal;
mod workspace_views;

#[cfg(test)]
pub(crate) use helpers::reorder_visible_swap;
pub(in crate::ui) use helpers::{
    encoding_progress_pct, format_bitrate, format_bytes_pub, format_duration_pub, format_thousands, shell_tooltip,
};
pub(in crate::ui) use state::SidebarTab;

use self::edit_view::EditUiState;
use self::playground_view::PlaygroundUiState;
use self::helpers::apply_face_consent_toggle;
use self::state::*;
use crate::backend::{
    AppUiSettings, Backend, BackendEvent, OptionalToolsInfo, UiMetaSnapshot,
};
use crate::db::JobRowSummary;
use crate::models::{
    CompatOverrides, EncodeRecipe, JobProgressEvent, JobStatus, QueueTab, TabJobSummary, TabType, VideoCodec,
};

fn tab_summary_changed(prev: Option<&TabJobSummary>, next: Option<&TabJobSummary>) -> bool {
    match (prev, next) {
        (None, None) => false,
        (Some(_), None) | (None, Some(_)) => true,
        (Some(a), Some(b)) => {
            a.total_count != b.total_count
                || a.total_bytes != b.total_bytes
                || a.encoding_count != b.encoding_count
                || a.active_count != b.active_count
                || a.queued_count != b.queued_count
                || a.queued_bytes != b.queued_bytes
                || a.done_count != b.done_count
                || a.done_bytes != b.done_bytes
                || a.active_bytes != b.active_bytes
        }
    }
}
use crate::mpv_player::{MpvPlayer, MpvStatus};
use crate::ui::library_view::LibraryUiState;
use crate::ui::organize_view::OrganizeUiState;
use crate::ui::preview_modal::{InlinePreviewCompareState, PreviewCompareState};
use crate::ui::queue_view::QueuePageState;
use crate::ui::repair_view::RepairUiState;
use crate::ui::slider::{MediaSlider, MediaSliderEvent, SliderScale};

pub(in crate::ui) fn crf_markers_for_codec(is_av1: bool) -> Vec<f32> {
    if is_av1 {
        vec![20.0, 24.0, 27.0, 30.0, 34.0]
    } else {
        vec![16.0, 18.0, 20.0, 22.0, 24.0]
    }
}
use crate::ui::tasks_view::TasksUiState;
use crate::ui::theme::Palette;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};

gpui_kit::actions!(
    media_shack,
    [ToggleCommandPalette, OpenSettings, ToggleSidebar]
);

/// Registers application-wide GPUI keybindings for `MediaShack` key context.
pub fn bind_app_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-p", ToggleCommandPalette, Some("MediaShack")),
        KeyBinding::new("ctrl-p", ToggleCommandPalette, Some("MediaShack")),
        KeyBinding::new("cmd-,", OpenSettings, Some("MediaShack")),
        KeyBinding::new("ctrl-,", OpenSettings, Some("MediaShack")),
        KeyBinding::new("cmd-\\", ToggleSidebar, Some("MediaShack")),
        KeyBinding::new("ctrl-\\", ToggleSidebar, Some("MediaShack")),
    ]);
}
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct MediaShackApp {
    #[cfg(all(test, feature = "queue-benchmark"))]
    pub(in crate::ui) force_queue_render_for_benchmark: bool,
    pub(in crate::ui) backend: Arc<Backend>,
    /// Lightweight metadata snapshot (<1 ms, zero `jobs` rows).
    pub(in crate::ui) meta: Option<UiMetaSnapshot>,
    pub(super) last_jobs_revision: u64,
    /// Per-tab in-memory scalar row cache (~15–20 MB per 100k rows; zero JSON blobs).
    /// Switching back to an already-opened tab hits RAM directly with zero SQLite queries.
    pub(in crate::ui) tab_rows_cache: HashMap<String, Arc<Vec<JobRowSummary>>>,
    pub(in crate::ui) loading_tab_id: Option<String>,
    navigation: navigation::Navigation,
    pub(in crate::ui) tab_rows_load_gen: HashMap<String, u64>,
    pub(super) last_load_ms: f64,
    pub(super) last_from_cache: bool,
    pub(in crate::ui) selected_job_id: Option<String>,
    pub(in crate::ui) selected_job_index: Option<usize>,
    pub(in crate::ui) selected_ids: HashSet<String>,
    pub(super) tab_strip_scroll_handle: ScrollHandle,
    pub(super) dragging_tab_id: Option<String>,
    pub(super) tab_drag_drop_target: Option<(String, bool)>,
    pub(super) last_taskbar_progress: crate::ui::taskbar_progress::TaskbarProgressState,
    pub(super) is_generating_stress: bool,
    pub(super) is_rescanning: bool,
    pub(super) rescan_progress_text: Option<String>,
    pub(super) delta_rescan_cancel: Option<Arc<AtomicBool>>,
    pub(super) lineage_expanded_tabs: HashSet<String>,
    pub(super) lineage_popover_open: bool,
    pub(super) armed_remove_source: Option<(String, std::time::Instant)>,
    pub(in crate::ui) sidebar_open: bool,
    pub(in crate::ui) sidebar_tab: SidebarTab,
    pub(in crate::ui) library_view_active: bool,
    pub(in crate::ui) tasks_modal_open: bool,
    pub(in crate::ui) last_checked_anchor: Option<String>,
    pub(super) tab_drive_status: Option<media_shack_core::platform::TabDriveStatus>,
    pub(super) tab_drive_status_queue_id: Option<String>,
    pub(super) tab_drive_checking: bool,
    _slider_subs: Vec<Subscription>,
    pub(in crate::ui) forward_targets: Option<Vec<String>>,
    pub(super) forwarding: Option<filters::ForwardPending>,
    pub(super) reloading_ffprobe_tab: bool,
    pub(super) import_progress: Option<crate::backend::ImportProgressSnapshot>,
    staged_imports: HashMap<String, import_ops::StagedImportUiState>,
    pub(super) import_cancel: Option<Arc<AtomicBool>>,
    pub(super) import_poll_tick: usize,
    pub(in crate::ui) status_message: Option<String>,
    pub(in crate::ui) status_is_error: bool,
    status_notice_id: u64,
    status_notice_arm: bool,
    status_notice_fading: bool,
    workspace_refresh_issue: Option<String>,
    pub(in crate::ui) message_center_open: bool,
    pub(in crate::ui) message_center_filter: MessageCenterFilter,
    pub(in crate::ui) message_history: Vec<AppMessageEntry>,
    pub(in crate::ui) next_message_id: u64,
    pub(in crate::ui) confirm_quit_open: bool,
    pub(super) win_close_hovered: bool,
    pub(in crate::ui) context_menu: Option<context_menu::ContextMenuState>,
    pub(in crate::ui) filter: FilterState,
    table_views: table_views::TableViews,
    pub(in crate::ui) transcode: TranscodeState,
    pub(in crate::ui) preview: PreviewState,
    pub(in crate::ui) settings: SettingsState,
    pub(in crate::ui) palette: PaletteState,
    pub(in crate::ui) repair_ui: RepairUiState,
    pub(in crate::ui) organize_ui: OrganizeUiState,
    pub(in crate::ui) library_ui: LibraryUiState,
    pub(in crate::ui) tasks_ui: TasksUiState,
    pub(in crate::ui) queue_ui: QueuePageState,
    pub(in crate::ui) edit_ui: EditUiState,
    pub(in crate::ui) playground_ui: PlaygroundUiState,
}

/// Lightweight initial workspace state gathered off the UI thread before
/// hydrating `MediaShackApp`, keeping window creation non-blocking.
pub struct StartupBootBundle {
    pub backend: Arc<Backend>,
    pub ui_settings: AppUiSettings,
    pub initial_llm_api_key: String,
    pub initial_meta: Option<UiMetaSnapshot>,
    pub initial_similario: media_shack_core::duplicates::SimilarioSettings,
    pub initial_custom_vocab: Vec<String>,
    pub initial_ui_filters: Option<serde_json::Value>,
    pub initial_selected_ids: HashSet<String>,
}

impl StartupBootBundle {
    pub fn collect(backend: Arc<Backend>) -> Self {
        let mut ui_settings = backend.load_ui_settings();
        if let Ok(db_faces) = backend.faces_get_enabled() {
            ui_settings.faces_enabled = db_faces;
        }
        let mut initial_llm_api_key = String::new();
        if let Ok(llm_cfg) = backend.llm_get_config() {
            ui_settings.llm_enabled = llm_cfg.enabled;
            if !llm_cfg.provider.is_empty() {
                ui_settings.llm_provider = llm_cfg.provider;
            }
            if !llm_cfg.endpoint_url.is_empty() {
                ui_settings.llm_endpoint = llm_cfg.endpoint_url;
            }
            if !llm_cfg.model_name.is_empty() {
                ui_settings.llm_model = llm_cfg.model_name;
            }
            if let Some(k) = llm_cfg.api_key {
                initial_llm_api_key = k;
            }
        }
        let initial_meta = backend.ui_meta_snapshot().ok();
        let initial_qid = initial_meta
            .as_ref()
            .map(|m| m.active_queue_id.clone())
            .unwrap_or_default();
        let initial_selected_ids = if initial_qid.is_empty() {
            HashSet::new()
        } else {
            backend.load_checked_jobs(&initial_qid)
        };
        let initial_similario = backend.get_similario_settings();
        let initial_custom_vocab = backend.get_visual_tag_custom_vocab();
        let initial_ui_filters = backend.get_ui_filters().ok();
        Self {
            backend: backend.clone(),
            ui_settings,
            initial_llm_api_key,
            initial_meta,
            initial_similario,
            initial_custom_vocab,
            initial_ui_filters,
            initial_selected_ids,
        }
    }
}


impl MediaShackApp {
    pub fn new(backend: Arc<Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::from_boot_bundle(StartupBootBundle::collect(backend), window, cx)
    }

    pub fn from_boot_bundle(
        bundle: StartupBootBundle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let StartupBootBundle {
            backend,
            ui_settings,
            initial_llm_api_key,
            initial_meta,
            initial_similario,
            initial_custom_vocab,
            initial_ui_filters,
            initial_selected_ids,
        } = bundle;

        let mut ui_settings = ui_settings;
        // Resolve legacy or transferred preferences before the first render.
        // Persist the effective option on the next normal settings save.
        ui_settings.window_material = crate::ui::theme::WindowMaterials::current()
            .effective(&ui_settings.window_material)
            .to_string();
        ui_settings.interface_font =
            crate::ui::typography::select(&ui_settings.interface_font, cx).to_string();
        Palette::set_theme_mode(&ui_settings.theme, Some(cx));
        Palette::set_accent_key(&ui_settings.accent, Some(cx));
        Palette::set_window_material(
            &ui_settings.window_material,
            ui_settings.titlebar_alpha,
            ui_settings.bg_alpha,
        );
        Palette::set_glass_style(&ui_settings.glass_style);
        Palette::apply_window_appearance(window, cx);
        let optional_tools = OptionalToolsInfo::default();
        let ocr_engine = None;
        let vision_engine = None;
        let face_engine = None;
        let cache_overview = None;
        let initial_jobs_revision = initial_meta.as_ref().map(|m| m.jobs_revision).unwrap_or(0);
        let initial_crf = initial_meta
            .as_ref()
            .and_then(|m| {
                m.queues
                    .iter()
                    .find(|q| q.id == m.active_queue_id)
                    .or_else(|| m.queues.first())
            })
            .map(|q| {
                (
                    q.recipe.crf,
                    q.recipe.codec.crf_range().1,
                    q.recipe.codec == VideoCodec::Av1,
                    q.recipe.film_grain.unwrap_or(0),
                )
            })
            .unwrap_or((20, 51, false, 0));
        let (initial_crf, initial_crf_max, initial_is_av1, initial_fgs) = initial_crf;

        let mpv_status = MpvStatus::pending();
        let mpv_player = None;

        let crf_slider = cx.new(|_| {
            MediaSlider::new(0.0, initial_crf_max as f32, 1.0, initial_crf as f32)
                .with_scale(SliderScale::Piecewise)
                .with_markers(crf_markers_for_codec(initial_is_av1))
        });
        let fgs_slider = cx.new(|_| {
            MediaSlider::new(0.0, 50.0, 1.0, initial_fgs as f32)
                .with_scale(SliderScale::Piecewise)
                .with_markers(vec![0.0, 4.0, 8.0, 15.0, 25.0, 40.0])
        });
        let job_edit_crf_slider = cx.new(|_| {
            MediaSlider::new(0.0, 51.0, 1.0, 20.0)
                .with_scale(SliderScale::Piecewise)
                .with_markers(crf_markers_for_codec(false))
        });
        let job_edit_fgs_slider = cx.new(|_| {
            MediaSlider::new(0.0, 50.0, 1.0, 0.0)
                .with_scale(SliderScale::Piecewise)
                .with_markers(vec![0.0, 4.0, 8.0, 15.0, 25.0, 40.0])
        });
        let titlebar_alpha_slider = cx.new(|_| {
            MediaSlider::new(0.0, 100.0, 1.0, ui_settings.titlebar_alpha as f32)
                .with_scale(SliderScale::Linear)
                .with_markers(vec![40.0, 60.0, 80.0, 100.0])
        });
        let bg_alpha_slider = cx.new(|_| {
            MediaSlider::new(0.0, 100.0, 1.0, ui_settings.bg_alpha as f32)
                .with_scale(SliderScale::Linear)
                .with_markers(vec![40.0, 60.0, 80.0, 100.0])
        });
        let preview_seek_slider = cx.new(|_| MediaSlider::new_compact(0.0, 60.0, 0.1, 0.0));
        let compare_seek_slider = cx.new(|_| MediaSlider::new_compact(0.0, 60.0, 0.1, 0.0));
        let inline_compare_seek_slider =
            cx.new(|_| MediaSlider::new_compact(0.0, 60.0, 0.1, 0.0));
        let playground_seek_slider = cx.new(|_| MediaSlider::new_compact(0.0, 5.0, 0.05, 0.0));

        let sub_crf = cx.subscribe(&crf_slider, |this, _, event: &MediaSliderEvent, cx| {
            if this.transcode.syncing_setup_controls {
                return;
            }
            let MediaSliderEvent::Change(val) = *event;
            this.set_active_tab_crf(val.round() as u32, false, true, cx);
        });
        let sub_fgs = cx.subscribe(&fgs_slider, |this, _, event: &MediaSliderEvent, cx| {
            if this.transcode.syncing_setup_controls {
                return;
            }
            let MediaSliderEvent::Change(val) = *event;
            this.set_active_tab_fgs(val.round() as u8, false, true, cx);
        });
        let sub_je_crf = cx.subscribe(&job_edit_crf_slider, |this, _, event: &MediaSliderEvent, cx| {
            if this.transcode.syncing_setup_controls {
                return;
            }
            let MediaSliderEvent::Change(val) = *event;
            let (min_c, max_c) = this.transcode.job_edit_recipe.codec.crf_range();
            let clamped = (val.round() as u32).clamp(min_c, max_c);
            if this.transcode.job_edit_recipe.crf != clamped {
                this.transcode.job_edit_recipe.crf = clamped;
                this.transcode.job_edit_recipe.preset_name = None;
                cx.notify();
            }
        });
        let sub_je_fgs = cx.subscribe(&job_edit_fgs_slider, |this, _, event: &MediaSliderEvent, cx| {
            if this.transcode.syncing_setup_controls {
                return;
            }
            let MediaSliderEvent::Change(val) = *event;
            let clamped = (val.round() as u8).clamp(0, 50);
            let next_fg = if clamped > 0 { Some(clamped) } else { None };
            if this.transcode.job_edit_recipe.film_grain != next_fg {
                this.transcode.job_edit_recipe.film_grain = next_fg;
                this.transcode.job_edit_recipe.preset_name = None;
                cx.notify();
            }
        });
        let sub_tb = cx.subscribe_in(
            &titlebar_alpha_slider,
            window,
            |this, _, event: &MediaSliderEvent, window, cx| {
                let MediaSliderEvent::Change(val) = *event;
                let pct = val.round().clamp(0.0, 100.0) as u8;
                if this.settings.ui_settings.titlebar_alpha != pct {
                    this.settings.ui_settings.titlebar_alpha = pct;
                    Palette::set_window_material(
                        &this.settings.ui_settings.window_material,
                        this.settings.ui_settings.titlebar_alpha,
                        this.settings.ui_settings.bg_alpha,
                    );
                    Palette::apply_window_appearance(window, cx);
                    this.persist_settings();
                    this.notify_settings_view(cx);
                    cx.notify();
                }
            },
        );
        let sub_bg = cx.subscribe_in(
            &bg_alpha_slider,
            window,
            |this, _, event: &MediaSliderEvent, window, cx| {
                let MediaSliderEvent::Change(val) = *event;
                let pct = val.round().clamp(0.0, 100.0) as u8;
                if this.settings.ui_settings.bg_alpha != pct {
                    this.settings.ui_settings.bg_alpha = pct;
                    Palette::set_window_material(
                        &this.settings.ui_settings.window_material,
                        this.settings.ui_settings.titlebar_alpha,
                        this.settings.ui_settings.bg_alpha,
                    );
                    Palette::apply_window_appearance(window, cx);
                    this.persist_settings();
                    this.notify_settings_view(cx);
                    cx.notify();
                }
            },
        );
        let sub_seek = cx.subscribe(
            &preview_seek_slider,
            |this, _, event: &MediaSliderEvent, cx| {
                let MediaSliderEvent::Change(val) = *event;
                let target_secs = f64::from(val);
                let job = this
                    .selected_job_index
                    .and_then(|ix| this.active_rows()?.get(ix))
                    .or_else(|| {
                        let first_ix = *this.filter.cached_filtered_indices.first()?;
                        this.active_rows()?.get(first_ix)
                    })
                    .cloned();
                if let Some(job) = job {
                    if !job.source_path.starts_with("mock://") {
                        let dur = if this.preview.preview_job_id.as_deref() == Some(job.id.as_str())
                            && this.preview.preview_duration_secs > 0.0
                        {
                            this.preview.preview_duration_secs
                        } else {
                            job.duration_secs.unwrap_or(60.0).max(1.0)
                        };
                        this.seek_inline_preview(job.id, job.source_path, target_secs, dur, cx);
                    }
                }
            },
        );
        let sub_compare_seek = cx.subscribe(
            &compare_seek_slider,
            |this, _, event: &MediaSliderEvent, cx| {
                let MediaSliderEvent::Change(val) = *event;
                let max_d = this.preview.compare_state.max_duration_secs.max(1.0);
                let target_ts = f64::from(val).clamp(0.0, max_d);
                this.preview.compare_state.timestamp_secs = target_ts;
                if this.preview.compare_state.live_mode {
                    if let Some(jid) = this.preview.compare_state.job_id.clone() {
                        this.request_live_seek_async(jid, Some(target_ts), cx);
                    }
                } else {
                    this.fetch_sample_comparison_frames(cx);
                }
                cx.notify();
            },
        );
        let sub_inline_compare_seek = cx.subscribe(
            &inline_compare_seek_slider,
            |this, _, event: &MediaSliderEvent, cx| {
                let MediaSliderEvent::Change(val) = *event;
                let max_d = this.preview.inline_compare.max_duration_secs.max(1.0);
                let target_ts = f64::from(val).clamp(0.0, max_d);
                this.preview.inline_compare.timestamp_secs = target_ts;
                this.fetch_inline_delta_frames(cx);
                cx.notify();
            },
        );
        let sub_pg_seek = cx.subscribe(
            &playground_seek_slider,
            |this, _, event: &MediaSliderEvent, cx| {
                let MediaSliderEvent::Change(val) = *event;
                let max_d = this.playground_ui.duration.max(0.5);
                let target_ts = f64::from(val).clamp(0.0, max_d);
                this.playground_ui.current_time = target_ts;
                this.playground_decode_all_at(target_ts, cx);
                cx.notify();
            },
        );
        let initial_progress = initial_meta
            .as_ref()
            .and_then(|s| s.active_progress.clone());
        let initial_progresses: HashMap<String, JobProgressEvent> = initial_meta
            .as_ref()
            .map(|s| {
                s.active_progresses
                    .iter()
                    .map(|p| (p.job_id.clone(), p.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let tab_rows_cache = HashMap::new();
        let last_load_ms = 0.0;

        let backend_poll = backend.clone();
        let mut task_ticks: u8 = 0;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let events = backend_poll.drain_events();
            task_ticks = (task_ticks + 1) % 15;
            if events.is_empty() {
                if task_ticks == 0 && this.update(cx, |app, cx| {
                    if app.tasks_ui.should_poll() && !app.tasks_ui.refreshing {
                        app.refresh_background_tasks(cx);
                    }
                }).is_err() { break; }
                continue;
            }
            let mut needs_meta = false;
            let mut needs_tasks = false;
            let mut needs_catalog = false;
            let mut retired_catalog_keys = Vec::new();
            let mut retired_catalog_locations = Vec::new();
            let mut migration = None;
            let mut forward_summary = None;
            let mut latest_progress: Option<JobProgressEvent> = None;
            for ev in events {
                match ev {
                    BackendEvent::SnapshotChanged => needs_meta = true,
                    BackendEvent::JobProgress(p) => latest_progress = Some(p),
                    BackendEvent::Other(name, payload) if name == "forward_summary" => {
                        forward_summary = payload.get("message").and_then(|s| s.as_str()).map(str::to_owned);
                    }
                    BackendEvent::Other(name, payload) if name == "cache_migration" => {
                        migration = Some(payload);
                    }
                    BackendEvent::Other(name, payload) if name == "catalog_changed" => {
                        needs_catalog = true;
                        if let Some(ids) = payload.get("retired_location_ids").and_then(|ids| ids.as_array()) {
                            retired_catalog_locations.extend(ids.iter().filter_map(|id| id.as_str().map(str::to_owned)));
                        }
                        if let Some(keys) = payload.get("retired_file_keys").and_then(|keys| keys.as_array()) {
                            retired_catalog_keys.extend(keys.iter().filter_map(|key| key.as_str().map(str::to_owned)));
                        }
                    }
                    BackendEvent::Other(name, _) => {
                        if name == "task_updated"
                            || name == "tasks_updated"
                            || name == "tasks_changed"
                            || name == "catalog_updated"
                        {
                            needs_tasks = true;
                        }
                    }
                }
            }
            let update_res = this.update(cx, |app, cx| {
                if let Some(message) = forward_summary {
                    app.set_status(message);
                    cx.notify();
                }
                for id in &retired_catalog_locations {
                    app.library_ui.selected_keys.remove(id);
                    app.library_ui.selected_location_files.remove(id);
                    if app.library_ui.last_checked_anchor.as_ref() == Some(id) {
                        app.library_ui.last_checked_anchor = None;
                    }
                }
                if app.library_ui.active_location.as_ref().is_some_and(|id| retired_catalog_locations.contains(id))
                    || app.library_ui.active_key.as_ref().is_some_and(|key| retired_catalog_keys.contains(key))
                {
                    app.library_ui.active_location = None;
                    app.library_ui.active_key = None;
                    app.library_ui.active_detail = None;
                }
                if needs_catalog && !app.settings.settings_open {
                    use crate::ui::organize_view::OrganizeSideTab;
                    if app.library_view_active {
                        app.library_ui.stats = app.backend.catalog_get_stats().ok();
                        app.run_library_query(cx);
                    } else if app.active_tab().is_some_and(|tab| tab.tab_type == TabType::Organize) {
                        match app.organize_ui.side_tab {
                            OrganizeSideTab::Library => {
                                app.library_ui.stats = app.backend.catalog_get_stats().ok();
                                app.run_library_query(cx);
                            }
                            OrganizeSideTab::CatalogDups => app.refresh_catalog_duplicate_groups(cx),
                            _ => {}
                        }
                    }
                }
                let refreshed_meta = if needs_meta {
                    match app.backend.ui_meta_snapshot() {
                        Ok(meta) => Some(meta),
                        Err(error) => { app.report_workspace_refresh_issue(error); None }
                    }
                } else {
                    None
                };
                if let Some(mut m) = refreshed_meta {
                    app.workspace_refresh_issue = None;
                    app.transcode.tab_setup_sync.reconcile_meta(&mut m);
                    app.navigation.reconcile(&mut m);
                    app.staged_imports.retain(|qid, _| m.queues.iter().any(|q| &q.id == qid));
                    app.organize_ui.tag_reports.retain(|qid, _| m.queues.iter().any(|q| &q.id == qid));
                    let active_qid = m.active_queue_id.clone();
                    let active_is_encoding = m
                        .tab_job_summaries
                        .get(&active_qid)
                        .map(|s| s.active_count > 0)
                        .unwrap_or(false);
                    // Invalidate the active tab cache if its count, summary metrics, or active encoding
                    // state changed (including idle transitions like active_count 1 -> 0, retry, cancel,
                    // or replace-original). If the active tab is currently loading asynchronously, let
                    // that load finish instead of spawning a duplicate `force = true` 100k SQLite query.
                    let already_loading =
                        app.loading_tab_id.as_deref() == Some(active_qid.as_str());
                    let prev_summaries = app.meta.as_ref().map(|prev| &prev.tab_job_summaries);
                    let prev_active_is_encoding = prev_summaries
                        .and_then(|s| s.get(&active_qid))
                        .map(|s| s.active_count > 0)
                        .unwrap_or(false);
                    let summary_changed = tab_summary_changed(
                        prev_summaries.and_then(|s| s.get(&active_qid)),
                        m.tab_job_summaries.get(&active_qid),
                    );
                    let stale_inactive_tabs: Vec<String> = app
                        .tab_rows_cache
                        .keys()
                        .filter(|qid| qid.as_str() != active_qid.as_str())
                        .filter(|qid| {
                            tab_summary_changed(
                                prev_summaries.and_then(|s| s.get(qid.as_str())),
                                m.tab_job_summaries.get(qid.as_str()),
                            )
                        })
                        .cloned()
                        .collect();
                    for stale_qid in stale_inactive_tabs {
                        app.tab_rows_cache.remove(&stale_qid);
                    }
                    let rev_changed = m.jobs_revision != app.last_jobs_revision;
                    app.last_jobs_revision = m.jobs_revision;
                    let count_changed = app
                        .tab_rows_cache
                        .get(&active_qid)
                        .map(|rows| {
                            let expected = m
                                .tab_job_summaries
                                .get(&active_qid)
                                .map(|s| s.total_count)
                                .unwrap_or(0);
                            rows.len() != expected
                        })
                        .unwrap_or(!already_loading);
                    app.transcode.active_progress = m.active_progress.clone();
                    app.transcode.active_progresses = m
                        .active_progresses
                        .iter()
                        .map(|p| (p.job_id.clone(), p.clone()))
                        .collect();
                    app.sync_encode_run_order();
                    let filter_meta_changed = app.meta.as_ref().is_none_or(|prev| {
                        let prev_mode = prev
                            .queues
                            .iter()
                            .find(|q| q.id == prev.active_queue_id)
                            .map(|q| q.tab_type);
                        let next_mode = m
                            .queues
                            .iter()
                            .find(|q| q.id == m.active_queue_id)
                            .map(|q| q.tab_type);
                        prev.active_queue_id != m.active_queue_id
                            || prev_mode != next_mode
                            || prev.job_decisions != m.job_decisions
                            || prev.protected_sources != m.protected_sources
                    });
                    app.meta = Some(m);
                    if !app.transcode.tab_setup_sync.has_unsynced(&active_qid) {
                        app.sync_crf_slider_from_active_tab(cx);
                    }
                    app.sync_live_speed_history_from_meta();
                    if app.transcode.queue_view_active
                        || app.queue_ui.queued_jobs_cache.contains_key(&active_qid)
                    {
                        app.ensure_queue_jobs_loaded(&active_qid, true, cx);
                    }
                    let need_row_reload = count_changed
                        || summary_changed
                        || rev_changed
                        || (active_is_encoding && !prev_active_is_encoding);
                    if !already_loading && need_row_reload {
                        app.ensure_tab_rows_loaded(&active_qid, true, cx);
                        if let Some(detail_id) = app.transcode.detail_job_id.clone() {
                            app.reload_detail_job(&detail_id, cx);
                        }
                    } else if !already_loading {
                        if filter_meta_changed {
                            app.rebuild_filtered_cache();
                        }
                        if !app.preview.poster_warmed_tabs.contains(&active_qid) {
                            app.ensure_posters_warmed_for_active_tab(cx);
                        }
                    }
                }
                if let Some(prog) = latest_progress {
                    app.record_live_speed_point(&prog);
                    if matches!(
                        prog.status,
                        JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                    ) {
                        app.transcode.active_progresses
                            .insert(prog.job_id.clone(), prog.clone());
                    } else {
                        app.transcode.active_progresses.remove(&prog.job_id);
                    }
                    app.sync_encode_run_order();
                    app.transcode.active_progress = Some(prog);
                }
                if let Some(event) = migration {
                    needs_tasks = true;
                    let state = event["state"].as_str().unwrap_or_default();
                    if matches!(state, "completed" | "failed" | "canceled") {
                        app.preview.poster_cache_paths.clear();
                        app.preview.poster_last_visible_range = 0..0;
                        app.preview.preview_job_id = None;
                        app.preview.storyboard_frames = None;
                    }
                    app.notify_settings_view(cx);
                }
                if needs_tasks || (task_ticks == 0 && app.tasks_ui.should_poll() && !app.tasks_ui.refreshing) {
                    app.refresh_background_tasks(cx);
                }
                cx.notify();
            });
            if update_res.is_err() {
                break;
            }
        })
        .detach();

        let initial_preview_muted = ui_settings.preview_muted;

        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search files, paths, regex…"));
        let app_weak = cx.entity().downgrade();
        let palette_view =
            cx.new(|cx| crate::ui::palette::CommandPaletteView::new(app_weak.clone(), window, cx));
        let settings_view =
            cx.new(|cx| self::settings_view::SettingsView::new(app_weak.clone(), window, cx));
        let rename_tab_input = cx.new(|cx| InputState::new(window, cx).placeholder("Tab name"));
        let rename_video_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("New filename"));
        let save_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Name…"));
        let init_tab_opt = initial_meta.as_ref().and_then(|m| {
            m.queues
                .iter()
                .find(|q| q.id == m.active_queue_id)
                .or_else(|| m.queues.first())
        });
        let init_tmpl = init_tab_opt
            .and_then(|t| t.output_config.path_template.clone())
            .unwrap_or_default();
        let init_rxf = init_tab_opt
            .and_then(|t| t.output_config.regex_find.clone())
            .unwrap_or_default();
        let init_rxr = init_tab_opt
            .and_then(|t| t.output_config.regex_replace.clone())
            .unwrap_or_default();
        let init_custom_flags = init_tab_opt
            .and_then(|t| t.recipe.custom_flags.clone())
            .unwrap_or_default();
        let custom_flags_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(r#"e.g. -vf "scale=-2:1080" -c:a aac -b:a 128k"#)
                .default_value(init_custom_flags)
        });
        let output_tmpl_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Default: ${stem}.${tag}.${ext}")
                .default_value(init_tmpl)
        });
        let regex_find_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Regex find on stem (optional)")
                .default_value(init_rxf)
        });
        let regex_replace_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Regex replace (optional)")
                .default_value(init_rxr)
        });
        let llm_endpoint_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://localhost:11434")
                .default_value(ui_settings.llm_endpoint.clone())
        });
        let llm_model_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("qwen2.5:7b")
                .default_value(ui_settings.llm_model.clone())
        });
        let llm_api_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("API key (optional)")
                .default_value(initial_llm_api_key)
        });
        let ocr_alias_from_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("OCR alias (e.g. @user_old)"));
        let ocr_alias_to_input = cx
            .new(|cx| InputState::new(window, cx).placeholder("Canonical creator (e.g. UserName)"));
        let job_edit_dest_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Destination output path"));
        let job_edit_custom_flags_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(r#"e.g. -vf "scale=-2:1080" -c:a aac -b:a 128k"#)
        });
        let job_edit_preset_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Preset name…"));
        let batch_resolve_dest_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Optional target folder override"));
        let text_rule_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Include path or text in video (Enter to add)…")
        });
        let playground_picker_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter by filename or codec…")
        });
        let playground_preset_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("e.g. HEVC Anime Sharp CRF 19")
        });
        let playground_preset_flags_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Optional extra ffmpeg/encoder flags…")
        });

        let playground_quality_inputs = [VideoCodec::Hevc, VideoCodec::Av1].map(|codec| {
            let (baseline, sweep) = codec.playground_quality();
            [
                cx.new(|cx| InputState::new(window, cx).placeholder("CRF").default_value(baseline.to_string())),
                cx.new(|cx| InputState::new(window, cx).placeholder("Comma-separated CRFs")
                    .default_value(sweep.map(|v| v.to_string()).join(", "))),
            ]
        });
        for (index, codec) in [VideoCodec::Hevc, VideoCodec::Av1].into_iter().enumerate() {
            for sweep in [false, true] {
                cx.subscribe(&playground_quality_inputs[index][usize::from(sweep)], move |this, input, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.playground_ui.update_quality_draft(codec, sweep, input.read(cx).value().to_string());
                        this.playground_save_config();
                        cx.notify();
                    }
                }).detach();
            }
        }

        let organize_ui = OrganizeUiState::new(initial_similario, initial_custom_vocab, window, cx);
        let library_ui = LibraryUiState::new(window, cx);

        let sub_text_rule = cx.subscribe_in(
            &text_rule_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_text_filter_rule(window, cx);
                }
            },
        );

        let sub_pg_picker_search = cx.subscribe(
            &playground_picker_search_input,
            |this, _inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.playground_ui.picker_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            },
        );
        let sub_pg_preset_name = cx.subscribe(
            &playground_preset_name_input,
            |this, _inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                } else if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.playground_save_preset_modal(cx);
                }
            },
        );

        let sub_search = cx.subscribe(&search_input, |this, inp, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let next_q = inp.read(cx).value().to_string();
                if this.filter.search_query != next_q {
                    this.filter.search_query = next_q;
                    this.persist_ui_filters();
                    this.rebuild_filtered_cache();
                    cx.notify();
                }
            }
        });

        let sub_ren = cx.subscribe(&rename_tab_input, |this, inp, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                if let Some(qid) = this.palette.rename_tab_id.clone() {
                    let name = inp.read(cx).value().to_string();
                    if let Err(e) = this.backend.rename_queue_tab(&qid, &name) {
                        this.set_error(e);
                    } else {
                        this.palette.rename_tab_id = None;
                        this.reload_meta_only(cx);
                    }
                    cx.notify();
                }
            }
        });
        let sub_ren_video = cx.subscribe(&rename_video_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.commit_rename_video(cx);
            }
        });
        let sub_lib_search =
            cx.subscribe(&library_ui.search_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.run_library_query(cx);
                }
            });
        let sub_custom_flags =
            cx.subscribe(&custom_flags_input, |this, inp, ev: &InputEvent, cx| {
                if this.transcode.syncing_setup_controls {
                    return;
                }
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let active_qid = this.active_queue_id();
                    if active_qid.is_empty() || this.transcode.setup_inputs_queue_id != active_qid {
                        return;
                    }
                    let raw = inp.read(cx).value().trim().to_string();
                    let next_val = if raw.is_empty() { None } else { Some(raw) };
                    if this
                        .active_tab()
                        .is_some_and(|tab| tab.recipe.custom_flags != next_val)
                    {
                        this.mutate_active_tab_async(false, cx, |next| {
                            next.recipe.custom_flags = next_val;
                            next.recipe.preset_name = None;
                        });
                    }
                }
            });

        let initial_setup_inputs_queue_id = initial_meta
            .as_ref()
            .and_then(|m| {
                m.queues
                    .iter()
                    .find(|q| q.id == m.active_queue_id)
                    .or_else(|| m.queues.first())
            })
            .map(|q| q.id.clone())
            .unwrap_or_default();

        let mut app = Self {
            #[cfg(all(test, feature = "queue-benchmark"))]
            force_queue_render_for_benchmark: false,
            backend: backend.clone(),
            meta: initial_meta,
            last_jobs_revision: initial_jobs_revision,
            tab_rows_cache,
            loading_tab_id: None,
            navigation: navigation::Navigation::default(),
            tab_rows_load_gen: HashMap::new(),
            last_load_ms,
            last_from_cache: false,
            selected_job_id: None,
            selected_job_index: None,
            selected_ids: initial_selected_ids,
            tab_strip_scroll_handle: ScrollHandle::new(),
            dragging_tab_id: None,
            tab_drag_drop_target: None,
            last_taskbar_progress: crate::ui::taskbar_progress::TaskbarProgressState::None,
            is_generating_stress: false,
            is_rescanning: false,
            rescan_progress_text: None,
            delta_rescan_cancel: None,
            lineage_expanded_tabs: HashSet::new(),
            lineage_popover_open: false,
            armed_remove_source: None,
            sidebar_open: true,
            sidebar_tab: SidebarTab::Setup,
            library_view_active: false,
            tasks_modal_open: false,
            last_checked_anchor: None,
            tab_drive_status: None,
            tab_drive_status_queue_id: None,
            tab_drive_checking: false,
            _slider_subs: vec![
                sub_crf,
                sub_fgs,
                sub_je_crf,
                sub_je_fgs,
                sub_tb,
                sub_bg,
                sub_seek,
                sub_compare_seek,
                sub_inline_compare_seek,
                sub_pg_seek,
                sub_pg_picker_search,
                sub_pg_preset_name,
                sub_search,
                sub_text_rule,
                sub_ren,
                sub_ren_video,
                sub_lib_search,
                sub_custom_flags,
            ],
            forward_targets: None,
            forwarding: None,
            reloading_ffprobe_tab: false,
            import_progress: None,
            staged_imports: HashMap::new(),
            import_cancel: None,
            import_poll_tick: 0,
            status_message: None,
            status_is_error: false,
            status_notice_id: 0,
            status_notice_arm: false,
            status_notice_fading: false,
            workspace_refresh_issue: None,
            message_center_open: false,
            message_center_filter: MessageCenterFilter::All,
            message_history: Vec::new(),
            next_message_id: 1,
            confirm_quit_open: false,
            win_close_hovered: false,
            context_menu: None,
            filter: FilterState::initial(search_input, text_rule_input, cx.focus_handle()),
            table_views: Default::default(),
            transcode: TranscodeState {
                active_progress: initial_progress,
                active_progresses: initial_progresses,
                encode_run_order: HashMap::new(),
                next_encode_run_seq: 1,
                running_encodes_popover_open: false,
                dismissed_paused_banner_tabs: HashSet::new(),
                dismissed_pending_probes_banner_tabs: HashSet::new(),
                dismissed_drive_offline_banner_tabs: HashSet::new(),
                view_display_mode: ViewDisplayMode::List,
                show_row_num_col: true,
                show_preview_col: true,
                show_codec_col: true,
                show_res_col: true,
                show_dur_col: true,
                show_size_col: true,
                show_bitrate_col: true,
                show_status_col: true,
                video_col_widths: Default::default(),
                video_resizing_col: None,
                columns_menu_open: false,
                metric_bar_kind: MetricBarKind::Size,
                metric_bar_menu_open: false,
                gallery_card_size: GalleryCardSize::Medium,
                gallery_viewport_width: 0.0,
                scroll_handle: UniformListScrollHandle::new(),
                gallery_scroll_handle: UniformListScrollHandle::new(),
                crf_slider,
                fgs_slider,
                job_edit_crf_slider,
                job_edit_fgs_slider,
                tab_setup_sync: tab_setup_sync::TabSetupSync::new(),
                syncing_setup_controls: false,
                setup_inputs_queue_id: initial_setup_inputs_queue_id,
                tune_menu_open: false,
                aq_menu_open: false,
                custom_flags_menu_open: false,
                setup_advanced_open: false,
                setup_command_open: false,
                setup_help_open: HashSet::new(),
                enc_actions_menu_open: false,
                confirm_delete_preset_id: None,
                custom_flags_input,
                output_tmpl_input,
                regex_find_input,
                regex_replace_input,
                stats_view_active: false,
                stats_top_by_bitrate: false,
                queue_view_active: false,
                queue_checked_ids: HashSet::new(),
                queue_checked_anchor: None,
                preflight_report: None,
                preflight_in_flight: false,
                video_reviews_in_flight: Default::default(),
                queue_launch_in_flight: false,
                file_verifications: Default::default(),
                preparing_removal: false,
                applying_waiting: false,
                job_edit_id: None,
                job_edit_dest_input,
                job_edit_custom_flags_input,
                job_edit_recipe: EncodeRecipe::archive_balanced_default(),
                job_edit_compat_overrides: CompatOverrides::default(),
                job_edit_file_name: String::new(),
                job_edit_status_label: String::new(),
                job_edit_orig_dest: String::new(),
                job_edit_can_apply: true,
                job_edit_can_requeue: false,
                job_edit_requeue_block_reason: None,
                job_edit_is_listed: false,
                job_edit_source_path: String::new(),
                job_edit_source_rel_path: String::new(),
                job_edit_auto_dest: true,
                job_edit_confirm_dup_requeue: false,
                job_edit_preset_name_input,
                job_edit_preset_editor_open: false,
                job_edit_preset_overwrite_id: None,
                job_edit_confirm_delete_preset_id: None,
                job_edit_custom_flags_menu_open: false,
                job_edit_collapsed_sections: HashSet::new(),
                job_edit_help: None,
                job_edit_help_focus: std::array::from_fn(|_| cx.focus_handle()),
                job_edit_scroll_handle: ScrollHandle::new(),
                batch_resolve_scroll_handle: ScrollHandle::new(),
                batch_review_scroll_handle: ScrollHandle::new(),
                modal_scroll_focus_pending: false,
                batch_compat_fixing: false,
                detail_job_id: None,
                copy_review: None,
                detail_job_record: None,
                pending_cleanup_consent: None,
                skip_confirm_replace_original_session: false,
                skip_confirm_replace_larger_session: false,
                replace_larger_modal: None,
                batch_review_modal: None,
                batch_review_in_flight: false,
                replace_in_flight_sources: HashSet::new(),
                probe_reload_in_flight_job_ids: HashSet::new(),
                batch_resolve_open: false,
                batch_resolve_confirm_perm_delete: false,
                batch_resolve_job_ids: Vec::new(),
                batch_resolve_dest_input,
                batch_resolve_candidates: Vec::new(),
                batch_resolve_loading: false,
                batch_resolve_error: None,
                batch_resolve_gen: 0,
            },
            preview: PreviewState {
                mpv_initializing: true,
                mpv_status,
                mpv_player,
                preview_job_id: None,
                preview_playing: false,
                preview_muted: initial_preview_muted,
                preview_time_secs: 0.0,
                preview_duration_secs: 0.0,
                preview_render_image: None,
                preview_frame_path: None,
                preview_frame_loading: false,
                preview_frame_error: None,
                preview_playback_gen: 0,
                preview_seek_gen: 0,
                preview_seek_slider,
                compare_seek_slider,
                inline_compare_seek_slider,
                preview_compare_open: false,
                preview_popup_open: false,
                storyboard_frames: None,
                storyboard_loading: false,
                storyboard_error: None,
                compare_state: PreviewCompareState::default(),
                inline_compare: InlinePreviewCompareState::default(),
                poster_cache_paths: HashMap::new(),
                poster_inflight_keys: HashSet::new(),
                poster_retry_after: HashMap::new(),
                poster_error_by_source: HashMap::new(),
                poster_last_visible_range: 0..0,
                poster_scroll_debounce_gen: 0,
                poster_tab_preload_gen: 0,
                poster_bg_loading_active: false,
                poster_prewarm_active_qid: None,
                poster_warmed_tabs: HashSet::new(),
                poster_warm_total: 0,
                poster_warm_done: 0,
                poster_retry_wake_at: None,
                poster_retry_wake_gen: 0,
                preview_frame_task: None,
                preview_seek_task: None,
                preview_playback_task: None,
                storyboard_task: None,
            },
            settings: SettingsState {
                settings_open: false,
                settings_tab_mounted: false,
                settings_view,
                ui_settings,
                optional_tools,
                tools_modal_open: false,
                tools_advanced_open: false,
                ffmpeg_banner_dismissed: false,
                prev_cpu_times: None,
                cpu_usage_pct: None,
                cpu_poll_running: false,
                update_checking: false,
                update_badge_text: String::new(),
                settings_banner: None,
                settings_banner_is_error: false,
                titlebar_alpha_slider,
                bg_alpha_slider,
                llm_endpoint_input,
                llm_model_input,
                llm_api_key_input,
                ocr_alias_from_input,
                ocr_alias_to_input,
                ocr_engine,
                ocr_review: Default::default(),
                vision_engine,
                face_engine,
                ocr_downloading: false,
                ocr_download_error: None,
                resource_downloading: None,
                resource_download_error: None,
                cache_overview,
                cache_busy: false,
                bg_task_policy: backend.tasks_get_policy().unwrap_or_default(),
                bg_tasks_popover_open: false,
                bg_last_run_at: HashMap::new(),
            },
            palette: PaletteState {
                palette_open: false,
                palette_view,
                rename_tab_id: None,
                rename_tab_input,
                rename_video_job_id: None,
                rename_video_orig_name: String::new(),
                rename_video_input,
                rename_video_busy: false,
                delete_source_modal: None,
                delete_output_modal: None,
                dequeue_jobs_modal: None,
                save_name_kind: None,
                save_name_input,
            },
            repair_ui: RepairUiState::default(),
            organize_ui,
            library_ui,
            tasks_ui: TasksUiState::default(),
            queue_ui: QueuePageState::default(),
            edit_ui: EditUiState::new(window, cx),
            playground_ui: PlaygroundUiState::new(
                playground_seek_slider,
                playground_picker_search_input,
                playground_preset_name_input,
                playground_preset_flags_input,
                playground_quality_inputs,
            ),
        };
        app.load_persisted_queue_page_prefs();
        app.playground_hydrate_from_backend(window, cx);
        app.load_table_preferences(initial_ui_filters.as_ref());
        let init_search = app.filter.search_query.clone();
        if !init_search.is_empty() {
            app.filter
                .search_input
                .update(cx, |s, cx| s.set_value(init_search, window, cx));
        }
        app.sync_live_speed_history_from_meta();
        let init_qid = app.active_queue_id();
        if !init_qid.is_empty() {
            if app
                .active_tab()
                .is_some_and(|t| t.tab_type == TabType::Organize)
            {
                app.refresh_organize_overview(&init_qid);
            }
            app.ensure_tab_rows_loaded(&init_qid, true, cx);
            app.refresh_tab_drive_status(&init_qid, cx);
        } else {
            app.rebuild_filtered_cache();
        }
        app.spawn_deferred_startup_tasks(cx);
        app.refresh_background_tasks(cx);
        if app.settings.ui_settings.show_cpu_usage && app.settings.ui_settings.show_status_bar {
            app.ensure_cpu_usage_poll_timer(cx);
        }
        if app.settings.ui_settings.auto_update_check {
            let backend_upd = app.backend.clone();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { backend_upd.check_for_updates() })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if let Ok(info) = res {
                        if info.update_available {
                            app.settings.update_badge_text =
                                format!("{} available", info.tag_name);
                        } else {
                            app.settings.update_badge_text = "Up to date".to_string();
                        }
                        app.tasks_ui.update_result = Some(info);
                        app.notify_settings_view(cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        app
    }


    pub(in crate::ui) fn ensure_cpu_usage_poll_timer(&mut self, cx: &mut Context<Self>) {
        if !(self.settings.ui_settings.show_cpu_usage && self.settings.ui_settings.show_status_bar) {
            self.settings.prev_cpu_times = None;
            self.settings.cpu_usage_pct = None;
            return;
        }
        if self.settings.cpu_poll_running {
            return;
        }
        self.settings.cpu_poll_running = true;
        if self.settings.prev_cpu_times.is_none() {
            self.settings.prev_cpu_times = self.backend.sample_system_cpu_times();
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(2))
                .await;
            let sample = cx
                .background_executor()
                .spawn(async move { media_shack_core::platform::sample_system_cpu_times() })
                .await;
            let mut keep_going = false;
            let _ = this.update(cx, |app, cx| {
                let want =
                    app.settings.ui_settings.show_cpu_usage && app.settings.ui_settings.show_status_bar;
                if !want {
                    app.settings.cpu_poll_running = false;
                    app.settings.prev_cpu_times = None;
                    app.settings.cpu_usage_pct = None;
                    cx.notify();
                    return;
                }
                if let Some(cur) = sample {
                    if let Some(prev) = app.settings.prev_cpu_times {
                        if let Some(pct) =
                            media_shack_core::platform::compute_cpu_usage_percent(prev, cur)
                        {
                            app.settings.cpu_usage_pct = Some(pct);
                        }
                    }
                    app.settings.prev_cpu_times = Some(cur);
                }
                keep_going = true;
                cx.notify();
            });
            if !keep_going {
                break;
            }
        })
        .detach();
    }

    pub(in crate::ui) fn spawn_deferred_startup_tasks(&mut self, cx: &mut Context<Self>) {
        // 1. Initialize libmpv asynchronously (avoids blocking window open on 123 MB DLL load).
        cx.spawn(async move |this, cx| {
            let (status, player) = cx
                .background_executor()
                .spawn(async move { MpvPlayer::init_with_status() })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.settings.ui_settings.preview_muted {
                    if let Some(ref mpv) = player {
                        mpv.set_muted(true);
                    }
                }
                app.preview.mpv_initializing = false;
                app.preview.mpv_status = status;
                app.preview.mpv_player = player;
                cx.notify();
            });
        })
        .detach();

        // A synthetic QA window has no AI, repair or integrity history.
        // Don't probe the operator's Python environment or optional tool paths.
        if media_shack_core::ui_test_window::is_active() {
            return;
        }

        // 2. Probe OCR/Vision/Face engines (notably avoids blocking startup on Python ml_worker.py).
        let backend_ai = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (ocr_engine, vision_engine, face_engine) = cx
                .background_executor()
                .spawn(async move {
                    let ocr = backend_ai.get_ocr_engine_status().ok();
                    let vision = backend_ai.vision_get_engine_status().ok();
                    let face = backend_ai.faces_get_engine_status().ok();
                    (ocr, vision, face)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.settings.ocr_engine = ocr_engine;
                app.settings.vision_engine = vision_engine;
                app.settings.face_engine = face_engine;
                app.notify_settings_view(cx);
                cx.notify();
            });
        })
        .detach();

        // 3. Probe optional helper tools and repair history off the UI thread.
        let backend_tools = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (optional_tools, repair_items, integrity_history) = cx
                .background_executor()
                .spawn(async move {
                    let tools = backend_tools.detect_optional_tools();
                    let items = backend_tools.get_tab_repair_items();
                    let hist = backend_tools.list_integrity_history(50).ok();
                    (tools, items, hist)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.settings.optional_tools = optional_tools;
                app.repair_ui.items = repair_items;
                if let Some(hist) = integrity_history {
                    app.repair_ui.integrity_history = hist;
                }
                app.notify_settings_view(cx);
                cx.notify();
            });
        })
        .detach();

        // 4. Warm cache overview directory stats in the background.
        let backend_cache = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let ov = cx
                .background_executor()
                .spawn(async move { backend_cache.get_cache_overview() })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.settings.cache_overview.is_none() {
                    match ov {
                        Ok(overview) => app.settings.cache_overview = Some(overview),
                        Err(err) => app.tasks_ui.encryption_error = Some(err),
                    }
                    app.notify_settings_view(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn handle_window_should_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirm_quit_open {
            return true;
        }
        let busy = self.backend.check_close_status().unwrap_or(false);
        if busy {
            self.confirm_quit_open = true;
            cx.notify();
            false
        } else {
            if self.settings.ui_settings.quit_on_close_when_idle {
                self.backend.release_instance_lock();
                cx.quit();
            }
            true
        }
    }

    pub(in crate::ui) fn trigger_update_check(&mut self, cx: &mut Context<Self>) {
        if self.settings.update_checking || self.tasks_ui.updating {
            self.notify_settings_view(cx);
            cx.notify();
            return;
        }
        self.settings.update_checking = true;
        self.tasks_ui.update_error = None;
        self.notify_settings_view(cx);
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.check_for_updates() })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.settings.update_checking = false;
                match res {
                    Ok(info) => {
                        if info.update_available {
                            app.settings.update_badge_text =
                                format!("{} available", info.tag_name);
                        } else {
                            app.settings.update_badge_text = "Up to date".to_string();
                        }
                        app.tasks_ui.update_result = Some(info);
                    }
                    Err(err) => {
                        app.settings.update_badge_text.clear();
                        app.tasks_ui.update_error = Some(format!("Update check failed: {err}"));
                    }
                }
                app.notify_settings_view(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn start_app_update_download(
        &mut self,
        dl_url: String,
        asset_name: String,
        expected_size: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if self.tasks_ui.updating {
            return;
        }
        self.tasks_ui.updating = true;
        self.tasks_ui.update_error = None;
        self.tasks_ui.update_progress = Some(crate::updater::UpdateDownloadProgress {
            downloaded_bytes: 0,
            total_bytes: expected_size,
            percent: expected_size.map(|_| 0.0),
            status: "downloading".to_string(),
        });
        self.notify_settings_view(cx);
        cx.notify();

        let progress_slot: Arc<Mutex<Option<crate::updater::UpdateDownloadProgress>>> =
            Arc::new(Mutex::new(None));
        let done_flag = Arc::new(AtomicBool::new(false));

        let poll_slot = progress_slot.clone();
        let poll_done = done_flag.clone();
        cx.spawn(async move |this, cx| {
            let mut last_bytes: Option<u64> = None;
            let mut last_total: Option<u64> = None;
            let mut last_status = String::new();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if poll_done.load(Ordering::Acquire) {
                    break;
                }
                let latest = poll_slot.lock().ok().and_then(|g| g.clone());
                if let Some(prog) = latest {
                    let changed = last_bytes != Some(prog.downloaded_bytes)
                        || last_total != prog.total_bytes
                        || last_status != prog.status;
                    if changed {
                        last_bytes = Some(prog.downloaded_bytes);
                        last_total = prog.total_bytes;
                        last_status = prog.status.clone();
                        if this
                            .update(cx, |app, cx| {
                                if app.tasks_ui.updating {
                                    app.tasks_ui.update_progress = Some(prog);
                                    app.notify_settings_view(cx);
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
        })
        .detach();

        let backend = self.backend.clone();
        let worker_slot = progress_slot.clone();
        let worker_done = done_flag;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let out = backend.download_and_install_update(
                        &dl_url,
                        &asset_name,
                        true, // Finish active encodes; never interrupt them for an update.
                        worker_slot,
                    );
                    worker_done.store(true, Ordering::Release);
                    out
                })
                .await;
            let final_prog = progress_slot.lock().ok().and_then(|g| g.clone());
            let _ = this.update(cx, |app, cx| match res {
                Ok(outcome) => {
                    app.tasks_ui.update_downloaded_path =
                        (!outcome.downloaded_path.trim().is_empty())
                            .then_some(outcome.downloaded_path.clone());
                    app.tasks_ui.update_error = None;
                    if !outcome.requires_restart && !outcome.message.is_empty() {
                        // A downloaded package can still require a manual step.
                        app.settings.set_banner(outcome.message.clone());
                    }
                    if let Some(fp) = final_prog {
                        app.tasks_ui.update_progress = Some(fp);
                    }
                    if outcome.requires_restart {
                        app.tasks_ui.update_progress =
                            Some(crate::updater::UpdateDownloadProgress {
                                downloaded_bytes: app
                                    .tasks_ui
                                    .update_progress
                                    .as_ref()
                                    .map(|p| p.downloaded_bytes)
                                    .unwrap_or(0),
                                total_bytes: app
                                    .tasks_ui
                                    .update_progress
                                    .as_ref()
                                    .and_then(|p| p.total_bytes),
                                percent: Some(100.0),
                                status: "installing".to_string(),
                            });
                        app.backend.release_instance_lock();
                        app.notify_settings_view(cx);
                        cx.notify();
                        std::thread::spawn(|| {
                            std::thread::sleep(Duration::from_secs(3));
                            std::process::exit(0);
                        });
                        cx.spawn(async move |_, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(180))
                                .await;
                            cx.update(|cx| cx.quit());
                        })
                        .detach();
                    } else {
                        app.tasks_ui.updating = false;
                        app.tasks_ui.update_progress = None;
                        app.notify_settings_view(cx);
                        cx.notify();
                    }
                }
                Err(err) => {
                    app.tasks_ui.updating = false;
                    app.tasks_ui.update_progress = None;
                    if err.starts_with("Update canceled.") {
                        app.settings.set_banner(err);
                    } else {
                        if !app.settings.settings_open {
                            app.set_error(err.clone());
                        }
                        app.tasks_ui.update_error = Some(err);
                    }
                    app.notify_settings_view(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn push_message(&mut self, msg: impl Into<String>, is_error: bool) {
        let text = msg.into();
        let id = self.next_message_id;
        self.next_message_id = self.next_message_id.saturating_add(1);
        let timestamp_label = chrono::Local::now().format("%H:%M:%S").to_string();
        self.message_history.insert(
            0,
            AppMessageEntry {
                id,
                message: text,
                is_error,
                timestamp_label,
                read: self.message_center_open,
            },
        );
        if self.message_history.len() > 200 {
            self.message_history.truncate(200);
        }
    }

    fn show_transient_notice(&mut self, text: String, is_error: bool) {
        // The history owns this ID during and after the overlay; expiration
        // never appends another entry or clears a newer notice.
        self.status_notice_id = self.next_message_id;
        self.push_message(text.clone(), is_error);
        if self.message_center_open { return; }
        self.status_message = Some(text);
        self.status_is_error = is_error;
        self.status_notice_fading = false;
        self.status_notice_arm = true;
    }

    pub(in crate::ui) fn set_status(&mut self, msg: impl Into<String>) {
        self.show_transient_notice(msg.into(), false);
    }

    fn clear_transient_notice(&mut self) {
        self.status_message = None;
        self.status_is_error = false;
        self.status_notice_fading = false;
    }

    fn arm_transient_notice(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.status_notice_arm) || self.status_message.is_none() {
            return;
        }
        let id = self.status_notice_id;
        let duration = Duration::from_secs(if self.status_is_error { 8 } else { 4 });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let fade = this.update(cx, |app, cx| {
                if app.status_notice_id != id || app.status_message.is_none() { return false; }
                let fade = !cx.reduce_motion();
                if fade { app.status_notice_fading = true; }
                else { app.clear_transient_notice(); }
                cx.notify();
                fade
            }).unwrap_or(false);
            if fade {
                cx.background_executor().timer(Duration::from_millis(crate::ui::components::motion::Motion::Notice as u64)).await;
                let _ = this.update(cx, |app, cx| {
                    if app.status_notice_id == id && app.status_notice_fading {
                        app.clear_transient_notice();
                        cx.notify();
                    }
                });
            }
        }).detach();
    }

    fn report_workspace_refresh_issue(&mut self, error: String) {
        if self.workspace_refresh_issue.as_deref() == Some(error.as_str()) {
            return;
        }
        self.push_message(format!("Could not refresh the workspace. {error}"), true);
        self.workspace_refresh_issue = Some(error);
    }

    /// Test windows must never enter a system file dialog: even its default
    /// folder or Recents view can expose unrelated filenames in screenshots.
    pub(in crate::ui) fn block_test_file_access(&mut self, cx: &mut Context<Self>) -> bool {
        if !media_shack_core::ui_test_window::is_active() {
            return false;
        }
        self.set_error(media_shack_core::ui_test_window::TEST_ONLY);
        cx.notify();
        true
    }

    pub(in crate::ui) fn set_error(&mut self, msg: impl Into<String>) {
        self.show_transient_notice(msg.into(), true);
    }

    pub(in crate::ui) fn notify_settings_view(&self, cx: &mut Context<Self>) {
        if self.settings.settings_open {
            self.settings.settings_view.update(cx, |_, cx| cx.notify());
        }
    }

    /// Reloads ONLY lightweight metadata (<1 ms) without touching SQLite `jobs` rows.
    pub(in crate::ui) fn reload_meta_only(&mut self, cx: &mut Context<Self>) {
        let prev_setup_key = self.active_tab().map(|t| {
            (
                t.id.clone(),
                serde_json::to_string(&(&t.recipe, &t.output_config, &t.destination_root))
                    .unwrap_or_default(),
            )
        });
        match self.backend.ui_meta_snapshot() {
            Ok(mut m) => {
                self.workspace_refresh_issue = None;
                self.transcode.tab_setup_sync.reconcile_meta(&mut m);
                self.navigation.reconcile(&mut m);
                let filter_meta_changed = self.meta.as_ref().is_none_or(|prev| {
                    let prev_mode = prev
                        .queues
                        .iter()
                        .find(|q| q.id == prev.active_queue_id)
                        .map(|q| q.tab_type);
                    let next_mode = m
                        .queues
                        .iter()
                        .find(|q| q.id == m.active_queue_id)
                        .map(|q| q.tab_type);
                    prev.active_queue_id != m.active_queue_id
                        || prev_mode != next_mode
                        || prev.job_decisions != m.job_decisions
                        || prev.protected_sources != m.protected_sources
                });
                self.last_jobs_revision = m.jobs_revision;
                self.transcode.active_progress = m.active_progress.clone();
                self.transcode.active_progresses = m
                    .active_progresses
                    .iter()
                    .map(|p| (p.job_id.clone(), p.clone()))
                    .collect();
                self.sync_encode_run_order();
                let active_qid = m.active_queue_id.clone();
                self.meta = Some(m);
                if !self.transcode.tab_setup_sync.has_unsynced(&active_qid) {
                    self.sync_crf_slider_from_active_tab(cx);
                }
                let next_setup_key = self.active_tab().map(|t| {
                    (
                        t.id.clone(),
                        serde_json::to_string(&(&t.recipe, &t.output_config, &t.destination_root))
                            .unwrap_or_default(),
                    )
                });
                if next_setup_key != prev_setup_key {
                    self.transcode.preflight_report = None;
                }
                self.sync_live_speed_history_from_meta();
                if filter_meta_changed {
                    self.rebuild_filtered_cache();
                }
            }
            Err(err) => {
                self.report_workspace_refresh_issue(err);
            }
        }
        self.notify_settings_view(cx);
        cx.notify();
    }

    /// Applies a named recipe preset to `queue_id` under `TabSetupSync`'s write lock so no
    /// in-flight background write can overwrite the preset or snap the UI back.
    pub(in crate::ui) fn apply_named_preset_serialized(
        &mut self,
        queue_id: &str,
        preset_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        let res = self.transcode.tab_setup_sync.run_sync_write(queue_id, || {
            backend.apply_named_preset_to_queue(queue_id, preset_id)
        });
        match res {
            Ok(saved) => {
                self.apply_saved_tab_to_meta(saved);
                self.transcode.preflight_report = None;
                self.sync_active_tab_setup_controls(window, cx);
                self.notify_settings_view(cx);
                cx.notify();
            }
            Err(err) => {
                self.set_error(err);
                cx.notify();
            }
        }
    }

    /// Applies (or clears) a workflow profile on `queue_id` under `TabSetupSync`'s write lock.
    pub(in crate::ui) fn apply_profile_serialized(
        &mut self,
        queue_id: &str,
        profile_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        let res = self.transcode.tab_setup_sync.run_sync_write(queue_id, || {
            backend.apply_profile_to_queue(queue_id, profile_id)
        });
        match res {
            Ok(saved) => {
                self.apply_saved_tab_to_meta(saved);
                self.transcode.preflight_report = None;
                self.sync_active_tab_setup_controls(window, cx);
                self.notify_settings_view(cx);
                cx.notify();
            }
            Err(err) => {
                self.set_error(err);
                cx.notify();
            }
        }
    }

    /// Synchronously persists a QueueTab under `TabSetupSync`'s write lock (used by Playground
    /// apply-to-queue and other synchronous callers).
    pub(in crate::ui) fn save_tab_sync_serialized(
        &mut self,
        tab: &QueueTab,
    ) -> Result<QueueTab, String> {
        let backend = self.backend.clone();
        let saved = self
            .transcode
            .tab_setup_sync
            .run_sync_write(&tab.id, || backend.update_queue_tab(tab))?;
        self.apply_saved_tab_to_meta(saved.clone());
        Ok(saved)
    }

    fn apply_saved_tab_to_meta(&mut self, saved: QueueTab) {
        if let Some(meta) = self.meta.as_mut() {
            if let Some(tab) = meta.queues.iter_mut().find(|q| q.id == saved.id) {
                let keep_type = self.navigation.mode(&saved.id).unwrap_or(tab.tab_type);
                *tab = saved;
                tab.tab_type = keep_type;
            }
        }
    }

    /// Reads the latest active tab, applies `mutate`, updates optimistic state immediately,
    /// and serializes the SQLite write off the UI thread.
    pub(in crate::ui) fn mutate_active_tab_async(
        &mut self,
        sync_crf_slider: bool,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut QueueTab),
    ) {
        let Some(mut next) = self.active_tab().cloned() else {
            return;
        };
        mutate(&mut next);
        self.enqueue_tab_save(next, sync_crf_slider, false, cx);
    }

    fn enqueue_tab_save(
        &mut self,
        mut next: QueueTab,
        sync_crf_slider: bool,
        debounce: bool,
        cx: &mut Context<Self>,
    ) {
        next.recipe.is_custom = !next.recipe.matches_builtin_defaults();
        let mut setup_changed = false;
        if let Some(meta) = self.meta.as_mut() {
            if let Some(tab) = meta.queues.iter_mut().find(|q| q.id == next.id) {
                setup_changed = tab.recipe != next.recipe
                    || tab.output_config != next.output_config
                    || tab.destination_root != next.destination_root;
                if setup_changed
                    || tab.priority != next.priority
                    || tab.recursive_import != next.recursive_import
                    || tab.keep_awake != next.keep_awake
                    || tab.error_policy != next.error_policy
                    || tab.min_savings_enabled != next.min_savings_enabled
                    || (tab.min_savings_pct - next.min_savings_pct).abs() > f64::EPSILON
                    || (tab.min_savings_mb - next.min_savings_mb).abs() > f64::EPSILON
                    || tab.cleanup_policy != next.cleanup_policy
                    || tab.full_decode_verify != next.full_decode_verify
                {
                    next.profile_id = None;
                    next.profile_name = None;
                }
                if setup_changed {
                    self.transcode.preflight_report = None;
                }
                next.tab_type = tab.tab_type;
                *tab = next.clone();
            }
        }
        if sync_crf_slider {
            self.sync_crf_slider_from_active_tab(cx);
        }
        let debounce_until = if debounce {
            Some(Instant::now() + Duration::from_millis(140))
        } else {
            None
        };
        self.transcode.tab_setup_sync.enqueue(next, debounce_until);
        if setup_changed {
            self.transcode.preflight_report = None;
        }
        cx.notify();
        self.ensure_tab_writer_running(cx);
    }

    /// Updates the active tab's CRF immediately in-memory for lag-free slider dragging
    /// and stepper clicks, then persists to SQLite through the single serialized tab writer.
    pub(in crate::ui) fn set_active_tab_crf(
        &mut self,
        raw_crf: u32,
        sync_slider: bool,
        debounce: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(mut next) = self.active_tab().cloned() else {
            return;
        };
        let (min_c, max_c) = next.recipe.codec.crf_range();
        let new_crf = raw_crf.clamp(min_c, max_c);
        if next.recipe.crf == new_crf {
            return;
        }
        next.recipe.crf = new_crf;
        next.recipe.preset_name = None;
        self.enqueue_tab_save(next, sync_slider, debounce, cx);
    }

    pub(in crate::ui) fn set_active_tab_fgs(
        &mut self,
        raw_fgs: u8,
        sync_slider: bool,
        debounce: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(mut next) = self.active_tab().cloned() else {
            return;
        };
        let clamped = raw_fgs.min(50);
        let next_fg = if clamped > 0 { Some(clamped) } else { None };
        if next.recipe.film_grain == next_fg {
            return;
        }
        next.recipe.film_grain = next_fg;
        next.recipe.preset_name = None;
        self.enqueue_tab_save(next, sync_slider, debounce, cx);
    }

    fn ensure_tab_writer_running(&mut self, cx: &mut Context<Self>) {
        if self.transcode.tab_setup_sync.is_writer_active() {
            return;
        }
        self.transcode.tab_setup_sync.set_writer_active(true);
        let backend = self.backend.clone();
        let write_lock = self.transcode.tab_setup_sync.write_lock();
        let latest_seq_map = self.transcode.tab_setup_sync.latest_seq_map();
        cx.spawn(async move |this, cx| {
            loop {
                loop {
                    let wait_for = this
                        .read_with(cx, |app, cx| {
                            let hold_qid = if app.transcode.crf_slider.read(cx).is_dragging()
                                || app.transcode.fgs_slider.read(cx).is_dragging()
                            {
                                Some(app.active_queue_id())
                            } else {
                                None
                            };
                            app.transcode
                                .tab_setup_sync
                                .next_wait_duration(Instant::now(), hold_qid.as_deref())
                        })
                        .ok()
                        .flatten();
                    let Some(delay) = wait_for else {
                        break;
                    };
                    cx.background_executor()
                        .timer(delay.min(Duration::from_millis(60)).max(Duration::from_millis(15)))
                        .await;
                }

                let next_job = this
                    .update(cx, |app, cx| {
                        let hold_qid = if app.transcode.crf_slider.read(cx).is_dragging()
                            || app.transcode.fgs_slider.read(cx).is_dragging()
                        {
                            Some(app.active_queue_id())
                        } else {
                            None
                        };
                        let ready = app
                            .transcode
                            .tab_setup_sync
                            .take_next_ready(Instant::now(), hold_qid.as_deref());
                        if ready.is_none() && !app.transcode.tab_setup_sync.has_pending() {
                            app.transcode.tab_setup_sync.set_writer_active(false);
                        }
                        ready
                    })
                    .ok()
                    .flatten();
                let Some((queue_id, seq, tab_to_save)) = next_job else {
                    let has_more = this
                        .read_with(cx, |app, _| app.transcode.tab_setup_sync.has_pending())
                        .unwrap_or(false);
                    if !has_more {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                    continue;
                };

                let backend_bg = backend.clone();
                let lock_bg = write_lock.clone();
                let seq_map_bg = latest_seq_map.clone();
                let qid_bg = queue_id.clone();
                let outcome = cx
                    .background_executor()
                    .spawn(async move {
                        tab_setup_sync::TabSetupSync::execute_guarded_bg_write(
                            &lock_bg,
                            &seq_map_bg,
                            &qid_bg,
                            seq,
                            || backend_bg.update_queue_tab(&tab_to_save),
                        )
                    })
                    .await;

                let should_continue = this
                    .update(cx, |app, cx| {
                        match app
                            .transcode
                            .tab_setup_sync
                            .finish_in_flight(&queue_id, seq, outcome)
                        {
                            Ok(Some(saved)) => {
                                app.apply_saved_tab_to_meta(saved);
                            }
                            Ok(None) => {}
                            Err(err) => {
                                app.set_error(err);
                                app.reload_meta_only(cx);
                            }
                        }
                        if app.transcode.tab_setup_sync.has_pending() {
                            true
                        } else {
                            app.transcode.tab_setup_sync.set_writer_active(false);
                            false
                        }
                    })
                    .unwrap_or(false);

                if !should_continue {
                    break;
                }
            }
        })
        .detach();
    }

    /// Flushes any pending Queue Setup edits (including unblurred text inputs and debounced
    /// slider/preset saves) synchronously to SQLite before enqueueing or starting jobs.
    pub(in crate::ui) fn flush_active_tab_setup_sync(
        &mut self,
        queue_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let active_qid = self.active_queue_id();
        let target_is_active = queue_id.is_none_or(|qid| qid == active_qid);
        if target_is_active
            && !active_qid.is_empty()
            && self.transcode.setup_inputs_queue_id == active_qid
        {
            let flags_raw = self.transcode.custom_flags_input.read(cx).value().trim().to_string();
            let flags_val = if flags_raw.is_empty() { None } else { Some(flags_raw) };
            let tmpl_raw = self.transcode.output_tmpl_input.read(cx).value().trim().to_string();
            let tmpl_val = if tmpl_raw.is_empty() { None } else { Some(tmpl_raw) };
            let rxf_raw = self.transcode.regex_find_input.read(cx).value().trim().to_string();
            let rxf_val = if rxf_raw.is_empty() { None } else { Some(rxf_raw) };
            let rxr_raw = self.transcode.regex_replace_input.read(cx).value().to_string();
            let rxr_val = if rxr_raw.is_empty() { None } else { Some(rxr_raw) };
            if let Some(mut next) = self.active_tab().cloned() {
                let flags_changed = next.recipe.custom_flags != flags_val;
                let inputs_differ = flags_changed
                    || next.output_config.path_template != tmpl_val
                    || next.output_config.regex_find != rxf_val
                    || next.output_config.regex_replace != rxr_val;
                if inputs_differ {
                    next.recipe.custom_flags = flags_val;
                    if flags_changed {
                        next.recipe.preset_name = None;
                    }
                    next.output_config.path_template = tmpl_val;
                    next.output_config.regex_find = rxf_val;
                    next.output_config.regex_replace = rxr_val;
                    next.recipe.is_custom = !next.recipe.matches_builtin_defaults();
                    next.profile_id = None;
                    next.profile_name = None;
                    if let Some(meta) = self.meta.as_mut() {
                        if let Some(tab) = meta.queues.iter_mut().find(|q| q.id == next.id) {
                            *tab = next.clone();
                        }
                    }
                    self.transcode.tab_setup_sync.enqueue(next, None);
                }
            }
        }

        let tabs_to_flush = self.transcode.tab_setup_sync.tabs_needing_flush(queue_id);
        for tab_to_flush in tabs_to_flush {
            let backend = self.backend.clone();
            let res = self
                .transcode
                .tab_setup_sync
                .run_sync_write(&tab_to_flush.id, || backend.update_queue_tab(&tab_to_flush));
            match res {
                Ok(saved) => {
                    self.apply_saved_tab_to_meta(saved);
                }
                Err(err) => {
                    self.transcode.tab_setup_sync.enqueue(tab_to_flush, None);
                    self.set_error(err);
                    cx.notify();
                    return false;
                }
            }
        }
        true
    }

    pub(in crate::ui) fn sync_crf_slider_from_active_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab().cloned() {
            let is_av1 = tab.recipe.codec == VideoCodec::Av1;
            let max_c = tab.recipe.codec.crf_range().1 as f32;
            let cur_crf = tab.recipe.crf as f32;
            let cur_fgs = tab.recipe.film_grain.unwrap_or(0) as f32;
            self.transcode.syncing_setup_controls = true;
            self.transcode.crf_slider.update(cx, |st, cx| {
                st.set_scale_and_markers(SliderScale::Piecewise, crf_markers_for_codec(is_av1), cx);
                st.sync_range_and_value(0.0, max_c, cur_crf, cx);
            });
            self.transcode.fgs_slider.update(cx, |st, cx| {
                st.sync_range_and_value(0.0, 50.0, cur_fgs, cx);
            });
            self.transcode.syncing_setup_controls = false;
        }
    }

    /// Syncs all imperative GPUI setup controls (CRF/FGS sliders + text inputs) to the active tab.
    pub(in crate::ui) fn sync_active_tab_setup_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.active_tab().cloned() {
            self.transcode.syncing_setup_controls = true;
            self.transcode.setup_inputs_queue_id = tab.id.clone();
            let is_av1 = tab.recipe.codec == VideoCodec::Av1;
            let max_c = tab.recipe.codec.crf_range().1 as f32;
            let cur_crf = tab.recipe.crf as f32;
            let cur_fgs = tab.recipe.film_grain.unwrap_or(0) as f32;
            self.transcode.crf_slider.update(cx, |st, cx| {
                st.set_scale_and_markers(SliderScale::Piecewise, crf_markers_for_codec(is_av1), cx);
                st.set_range_and_value(0.0, max_c, cur_crf, cx);
            });
            self.transcode.fgs_slider.update(cx, |st, cx| {
                st.set_range_and_value(0.0, 50.0, cur_fgs, cx);
            });
            let cflg = tab.recipe.custom_flags.unwrap_or_default();
            let tmpl = tab.output_config.path_template.unwrap_or_default();
            let rxf = tab.output_config.regex_find.unwrap_or_default();
            let rxr = tab.output_config.regex_replace.unwrap_or_default();
            self.transcode
                .custom_flags_input
                .update(cx, |s, cx| s.set_value(cflg, window, cx));
            self.transcode
                .output_tmpl_input
                .update(cx, |s, cx| s.set_value(tmpl, window, cx));
            self.transcode
                .regex_find_input
                .update(cx, |s, cx| s.set_value(rxf, window, cx));
            self.transcode
                .regex_replace_input
                .update(cx, |s, cx| s.set_value(rxr, window, cx));
            self.transcode.syncing_setup_controls = false;
            self.transcode.preflight_report = None;
        }
    }

    /// Resets transient per-tab UI state and syncs all setup controls to the newly active tab.
    pub(in crate::ui) fn sync_active_tab_ui_state(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_inline_preview();
        self.switch_table(window, cx);
        self.playground_bind_queue(cx);
        if self.active_tab().is_some_and(|t| t.tab_type == TabType::Playground) {
            self.playground_ensure_default_source(cx);
        }
        self.transcode.detail_job_id = None;
        self.transcode.detail_job_record = None;
        self.transcode.preflight_report = None;
        self.transcode.tab_setup_sync.clear_all_debounces();
        self.tab_drive_status = None;
        self.forward_targets = None;
        self.transcode.enc_actions_menu_open = false;
        self.lineage_popover_open = false;
        self.transcode.running_encodes_popover_open = false;
        self.transcode.custom_flags_menu_open = false;
        self.queue_ui.open_menu_job_id = None;
        self.queue_ui.priority_menu_open = false;
        self.edit_ui.synced_queue_id.clear();
        self.edit_ui.preflight = None;
        self.edit_ui.op_result = None;
        self.edit_ui.op_error = None;
        self.edit_ui.rotate_path = None;
        self.edit_ui.chapters_path = None;
        self.edit_ui.chapters_inspection = None;
        self.edit_ui.chapters_draft.clear();
        self.sync_active_tab_setup_controls(window, cx);
    }

    /// Ensures the given tab's compact scalar rows are in `tab_rows_cache`.
    /// - Cache hit (`!force`): instant (<2 ms), zero SQLite queries!
    /// - Cache miss (`force` or first open): loads scalar columns asynchronously on background thread.
    pub(in crate::ui) fn ensure_tab_rows_loaded(
        &mut self,
        queue_id: &str,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let qid = queue_id.to_string();
        if !force && self.tab_rows_cache.contains_key(queue_id) {
            if self.active_queue_id() == queue_id && self.loading_tab_id.as_deref() != Some(queue_id) {
                self.loading_tab_id = None;
            }
            self.last_from_cache = true;
            self.last_load_ms = 0.0;
            self.rebuild_filtered_cache();
            if self.active_queue_id() == queue_id {
                self.ensure_posters_warmed_for_active_tab(cx);
            }
            cx.notify();
            return;
        }
        let generation = {
            let generation = self.tab_rows_load_gen.entry(qid.clone()).or_default();
            *generation = generation.wrapping_add(1);
            *generation
        };
        if self.active_queue_id() == queue_id {
            self.loading_tab_id = Some(qid.clone());
            if !self.tab_rows_cache.contains_key(queue_id) {
                // No previous tab's indices, counts or waiting IDs may remain
                // eligible for shortcuts or actions while this tab is loading.
                self.rebuild_filtered_cache();
            }
        }
        self.last_from_cache = false;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let qid_bg = qid.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend.load_tab_rows(&qid_bg) })
                .await;
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let _ = this.update(cx, |app, cx| {
                if app.tab_rows_load_gen.get(&qid).copied() != Some(generation) {
                    return;
                }
                if app.loading_tab_id.as_deref() == Some(qid.as_str()) {
                    app.loading_tab_id = None;
                }
                match res {
                    Ok(rows) => {
                        app.invalidate_replaced_posters(&qid, &rows);
                        app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                        app.last_load_ms = load_ms;
                        app.last_from_cache = false;
                        if app.active_queue_id() == qid {
                            app.rebuild_filtered_cache();
                            app.refresh_tab_drive_status(&qid, cx);
                            app.ensure_posters_warmed_for_active_tab(cx);
                            if app.active_tab().is_some_and(|t| t.tab_type == TabType::Playground) {
                                app.playground_ensure_default_source(cx);
                            }
                        }
                    }
                    Err(err) => {
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn record_bg_task_run(&mut self, group: &'static str) {
        let now = chrono::Utc::now().timestamp();
        self.settings.bg_last_run_at.insert(group, now);
    }

    pub(in crate::ui) fn cancel_background_poster_warming(&mut self) {
        self.preview.poster_tab_preload_gen = self.preview.poster_tab_preload_gen.wrapping_add(1);
        self.preview.poster_scroll_debounce_gen = self.preview.poster_scroll_debounce_gen.wrapping_add(1);
        self.preview.poster_retry_wake_gen = self.preview.poster_retry_wake_gen.wrapping_add(1);
        self.preview.poster_retry_wake_at = None;
        self.preview.poster_bg_loading_active = false;
        self.preview.poster_prewarm_active_qid = None;
        self.preview.poster_last_visible_range = 0..0;
        if self.preview.poster_inflight_keys.is_empty() {
            self.preview.poster_warm_total = 0;
            self.preview.poster_warm_done = 0;
        }
    }

    pub(in crate::ui) fn apply_bg_task_policy(
        &mut self,
        next: media_shack_core::tasks::BackgroundTaskPolicy,
        cx: &mut Context<Self>,
    ) {
        if let Ok(saved) = self.backend.tasks_save_policy(next) {
            self.settings.bg_task_policy = saved.clone();
            if !saved.previews_enabled || saved.previews_paused {
                self.cancel_background_poster_warming();
            } else {
                self.ensure_posters_warmed_for_active_tab(cx);
            }
            self.refresh_tasks_and_cache(cx);
            cx.notify();
        }
    }

    /// Unified face-grouping consent handler used by both Settings and Organize toggles.
    /// Displays only the saved authoritative value on success; on failure, syncs to the
    /// authoritative stored state and surfaces an explicit error.
    pub(in crate::ui) fn set_faces_enabled(&mut self, desired: bool, cx: &mut Context<Self>) {
        match apply_face_consent_toggle(
            self.settings.ui_settings.faces_enabled,
            desired,
            |v| self.backend.faces_set_enabled(v),
            || self.backend.faces_get_enabled(),
        ) {
            Ok(saved) => {
                self.settings.ui_settings.faces_enabled = saved;
                self.persist_settings();
            }
            Err((authoritative, err)) => {
                self.settings.ui_settings.faces_enabled = authoritative;
                self.persist_settings();
                self.set_error(format!("Failed to update face grouping preference: {err}"));
            }
        }
        self.notify_settings_view(cx);
        cx.notify();
    }

    /// Open the Review / Publish Outputs modal and load cleanup candidates off the UI thread.
    pub(in crate::ui) fn open_batch_resolve_modal(
        &mut self,
        job_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        // A gap requires an individual decision. Do not show batch replace
        // actions or queue a cleanup for the recovered copy.
        let review = self.queue_ui.queued_jobs_cache.get(&self.active_queue_id())
            .and_then(|rows| rows.iter().find(|j| {
                j.error_stage.as_deref() == Some("video_gap_review") && job_ids.contains(&j.id)
            })).map(|j| j.id.clone());
        if let Some(id) = review {
            self.selected_job_id = Some(id.clone());
            self.selected_job_index = self.active_rows().and_then(|rows| rows.iter().position(|row| row.id == id));
            self.sidebar_tab = SidebarTab::JobDetails;
            self.sidebar_open = true;
            self.ensure_detail_job_loaded(&id, cx);
            self.sync_inline_preview_for_selected(cx);
            if job_ids.len() > 1 {
                self.set_status("Review recovered video individually. No batch changes were made.");
            }
            cx.notify();
            return;
        }
        self.transcode.batch_resolve_job_ids = job_ids;
        self.transcode.batch_resolve_confirm_perm_delete = false;
        self.transcode.batch_resolve_scroll_handle = ScrollHandle::new();
        self.transcode.modal_scroll_focus_pending = true;
        self.transcode.batch_resolve_open = true;
        self.refresh_batch_resolve_candidates(cx);
    }

    /// Load cleanup candidates asynchronously off the GPUI render thread, bounded to the
    /// selected job IDs when non-empty.
    pub(in crate::ui) fn refresh_batch_resolve_candidates(&mut self, cx: &mut Context<Self>) {
        let qid = self.active_queue_id();
        let selected_ids: Vec<String> = self.transcode.batch_resolve_job_ids.clone();
        let gen = self.transcode.batch_resolve_gen.wrapping_add(1);
        self.transcode.batch_resolve_gen = gen;
        self.transcode.batch_resolve_loading = true;
        self.transcode.batch_resolve_error = None;
        self.transcode.batch_resolve_candidates.clear();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let filter = if selected_ids.is_empty() {
                        None
                    } else {
                        Some(selected_ids.as_slice())
                    };
                    backend.get_cleanup_candidates_for_jobs(&qid, filter)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if !app.transcode.batch_resolve_open || app.transcode.batch_resolve_gen != gen {
                    return;
                }
                app.transcode.batch_resolve_loading = false;
                match res {
                    Ok(candidates) => {
                        app.transcode.batch_resolve_candidates = candidates;
                        app.transcode.batch_resolve_error = None;
                    }
                    Err(err) => {
                        app.transcode.batch_resolve_candidates.clear();
                        app.transcode.batch_resolve_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn active_tab(&self) -> Option<&QueueTab> {
        let meta = self.meta.as_ref()?;
        meta.queues
            .iter()
            .find(|q| q.id == meta.active_queue_id)
            .or_else(|| meta.queues.first())
    }

    pub(in crate::ui) fn active_queue_id(&self) -> String {
        self.active_tab()
            .map(|t| t.id.clone())
            .or_else(|| self.meta.as_ref().map(|m| m.active_queue_id.clone()))
            .unwrap_or_default()
    }

    pub(in crate::ui) fn active_rows(&self) -> Option<&Arc<Vec<JobRowSummary>>> {
        let qid = self.active_tab().map(|t| t.id.as_str())?;
        self.tab_rows_cache.get(qid)
    }

    pub(in crate::ui) fn persist_settings(&mut self) {
        if let Err(err) = self.backend.save_ui_settings(&self.settings.ui_settings) {
            self.set_error(format!("Failed to save settings: {err}"));
        }
    }

    pub(in crate::ui) fn sync_taskbar_progress(&mut self, window: &Window) {
        use crate::ui::taskbar_progress::{set_window_taskbar_progress, TaskbarProgressState};
        let next = if let Some(ref meta) = self.meta {
            let mut active_pcts = Vec::new();
            let mut paused_pcts = Vec::new();
            for tab in &meta.queues {
                if tab.tab_type != TabType::Encode {
                    continue;
                }
                let Some(s) = meta.tab_job_summaries.get(&tab.id) else {
                    continue;
                };
                let has_active = s.active_count > 0;
                let has_remaining = s.queued_count > s.done_count;
                let compute_pct = || -> u64 {
                    if s.queued_count == 0 {
                        return 0;
                    }
                    let tot_ok = if s.queued_bytes > 0 {
                        ((s.done_bytes as f64 / s.queued_bytes as f64) * 100.0).clamp(0.0, 100.0)
                    } else {
                        ((s.done_count as f64 / s.queued_count as f64) * 100.0).clamp(0.0, 100.0)
                    };
                    let mut sum = 0.0f64;
                    let mut n = 0usize;
                    for p in self.transcode.active_progresses.values().filter(|p| p.queue_id == tab.id) {
                        if let Some(d) = p.duration_secs.filter(|d| *d > 0.0) {
                            sum += encoding_progress_pct(p.out_time_secs, d);
                            n += 1;
                        }
                    }
                    if n == 0 {
                        if let Some(p) = self.transcode.active_progress.as_ref().filter(|p| p.queue_id == tab.id) {
                            if let Some(d) = p.duration_secs.filter(|d| *d > 0.0) {
                                sum += encoding_progress_pct(p.out_time_secs, d);
                                n = 1;
                            }
                        }
                    }
                    let avg = if n > 0 { sum / n as f64 } else { 0.0 };
                    let active_frac = (s.active_bytes as f64) * (avg / 100.0);
                    let tot_act = if s.queued_bytes > 0 {
                        ((active_frac / s.queued_bytes as f64) * 100.0)
                            .clamp(0.0, (100.0 - tot_ok).max(0.0))
                    } else {
                        0.0
                    };
                    (tot_ok + tot_act).round().clamp(0.0, 100.0) as u64
                };
                if tab.is_running && !tab.is_paused && has_active {
                    active_pcts.push(compute_pct());
                } else if tab.is_paused && (has_active || has_remaining) {
                    paused_pcts.push(compute_pct());
                }
            }
            if !active_pcts.is_empty() {
                let avg = active_pcts.iter().sum::<u64>() / active_pcts.len() as u64;
                TaskbarProgressState::Normal(avg)
            } else if !paused_pcts.is_empty() {
                let avg = paused_pcts.iter().sum::<u64>() / paused_pcts.len() as u64;
                TaskbarProgressState::Paused(avg)
            } else {
                TaskbarProgressState::None
            }
        } else {
            TaskbarProgressState::None
        };
        if next != self.last_taskbar_progress {
            self.last_taskbar_progress = next;
            set_window_taskbar_progress(window, next);
        }
    }
}

impl Render for MediaShackApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(all(test, feature = "queue-benchmark"))]
        if self.force_queue_render_for_benchmark {
            return self.render_queue_view(cx).into_any_element();
        }
        // Give the dialog keyboard paging on open, not on subsequent edits.
        if std::mem::take(&mut self.transcode.modal_scroll_focus_pending) {
            window.focus(&self.filter.filter_focus_handle, cx);
        }
        // A failed async navigation may revert the active ID outside a click.
        if self.meta.as_ref().is_some_and(|m| m.active_queue_id != self.table_views.owner) {
            self.sync_active_tab_ui_state(window, cx);
            let id = self.active_queue_id();
            if self.transcode.queue_view_active && !id.is_empty() {
                self.ensure_queue_jobs_loaded(&id, false, cx);
            }
        }
        self.sync_edit_workset(cx);
        self.sync_taskbar_progress(window);
        self.arm_transient_notice(cx);
        div()
            .font(crate::ui::typography::interface(cx))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .key_context("MediaShack")
            .track_focus(&self.filter.filter_focus_handle)
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
                if this.forwarding.is_some()
                    || this.forward_targets.is_some()
                    || this.playground_ui.picker_open
                {
                    return;
                }
                if this.palette.palette_open {
                    this.palette.palette_open = false;
                    cx.notify();
                } else {
                    this.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _window, cx| {
                if this.forwarding.is_some()
                    || this.forward_targets.is_some()
                    || this.playground_ui.picker_open
                {
                    return;
                }
                if this.settings.settings_open {
                    this.settings.settings_open = false;
                    cx.notify();
                } else {
                    this.palette.palette_open = false;
                    this.open_settings_and_refresh_review(cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _window, cx| {
                if this.settings.settings_open || this.library_view_active {
                    return;
                }
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.dismiss_context_menu(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.dismiss_context_menu(window, cx);
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_filter_key_down(ev, window, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                if this.block_test_file_access(cx) {
                    return;
                }
                let dropped: Vec<std::path::PathBuf> = paths.paths().to_vec();
                if dropped.is_empty() {
                    return;
                }
                if cfg!(debug_assertions) && !this.settings.ui_settings.allow_external_files {
                    this.set_error(
                        "Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings to drop real files.",
                    );
                    cx.notify();
                    return;
                }
                if this.import_progress.is_some() {
                    this.set_status("An import is already in progress.");
                    cx.notify();
                    return;
                }
                let qid = this.active_queue_id();
                if this.active_tab().is_some_and(|q| q.tab_type == TabType::Edit) {
                    if this.edit_ui.sub_tool == edit_view::EditSubTool::Hls
                        || (dropped.len() == 1
                            && (dropped[0].is_dir()
                                || media_shack_core::video_ops::is_m3u8_path(&dropped[0])))
                    {
                        this.edit_ui.sub_tool = edit_view::EditSubTool::Hls;
                        let target = dropped[0].to_string_lossy().into_owned();
                        this.inspect_edit_hls(target, None, cx);
                        return;
                    }
                    this.add_paths_to_edit(qid, dropped, cx);
                    return;
                }
                if qid.is_empty() {
                    return;
                }
                let is_folder = dropped.len() == 1 && dropped[0].is_dir();
                let label = if dropped.len() == 1 {
                    dropped[0].to_string_lossy().to_string()
                } else {
                    format!("{} dropped item(s)", dropped.len())
                };
                this.start_real_import(qid, dropped, label, is_folder, cx);
            }))
            .text_color(Palette::text())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .when(self.palette.palette_open, |el| el.opacity(0.32))
                    .child(self.render_tab_bar(window, cx))
                    .when(!self.settings.settings_open && !self.library_view_active, |el| {
                        el.child(self.render_action_bar(window, cx))
                    })
                    .when(!self.transcode.file_verifications.is_empty(), |el| {
                        el.child(self.render_file_verification())
                    })
                    // Pending checks belong to the operation, not history.
                    // Derive from the in-flight flags so stale/canceled replies
                    // can't leave a "Checking…" banner over a finished dialog.
                    .when_some(if self.transcode.preparing_removal {
                        Some("Checking selected files…")
                    } else if self.transcode.queue_launch_in_flight {
                        Some("Checking videos and output paths…")
                    } else if !self.transcode.probe_reload_in_flight_job_ids.is_empty() {
                        Some("Reloading video metadata…")
                    } else if self.is_rescanning {
                        Some(self.rescan_progress_text.as_deref().unwrap_or("Rescanning folder…"))
                    } else {
                        None
                    }, |el, caption| el.child(
                        div().debug_selector(|| "local-file-check".to_owned())
                            .flex_shrink_0().px(px(12.)).py(px(5.))
                            .text_xs().text_color(Palette::muted()).child(caption.to_string()),
                    ))
                    .when(self.workspace_refresh_issue.is_some(), |el| {
                        el.child(self.render_workspace_refresh_notice(cx))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .bg(Palette::canvas())
                            .when(self.settings.settings_open, |el| el.child(self.settings.settings_view.clone()))
                            .when(!self.settings.settings_open && self.library_view_active, |el| {
                                el.child(self.render_library_view(cx))
                            })
                            .when(!self.settings.settings_open && !self.library_view_active, |el| {
                                el.child(self.render_workspace_main(cx))
                                    .when(self.sidebar_open, |el| el.child(self.render_sidebar(cx)))
                            }),
                    )
                    .when(self.settings.ui_settings.show_status_bar, |el| {
                        el.child(self.render_status_bar(window, cx))
                    }),
            )
            .children(self.render_phase1_modals(cx))
            .when(self.settings.tools_modal_open, |el| {
                el.child(self.render_tools_modal(cx))
            })
            .when(self.preview.preview_popup_open, |el| {
                el.child(self.render_preview_popup_modal(cx))
            })
            .when(self.preview.preview_compare_open, |el| {
                el.child(self.render_preview_compare_modal(cx))
            })
            .when(self.tasks_modal_open, |el| {
                el.child(self.render_tasks_modal(cx))
            })
            .when_some(self.forward_targets.as_ref(), |el, ids| {
                el.child(self.render_forward_modal(ids, cx))
            })
            .when_some(self.forwarding.as_ref(), |el, pending| {
                el.child(self.render_forward_pending(pending, cx))
            })
            .when(self.playground_ui.picker_open, |el| {
                el.child(self.render_playground_picker_modal(cx))
            })
            .when(self.playground_ui.preset_modal_open, |el| {
                el.child(self.render_playground_preset_modal(cx))
            })
            .when(
                self.lineage_popover_open
                    && self.settings.ui_settings.show_status_bar
                    && !self.settings.settings_open
                    && !self.library_view_active,
                |el| el.child(self.render_lineage_popover(cx)),
            )
            .when(self.transcode.running_encodes_popover_open && self.settings.ui_settings.show_status_bar, |el| {
                el.child(self.render_running_encodes_popover(cx))
            })
            .when(self.settings.bg_tasks_popover_open && self.settings.ui_settings.show_status_bar, |el| {
                el.child(self.render_bg_tasks_popover(cx))
            })
            .when(self.message_center_open, |el| {
                el.child(self.render_message_center_popover(cx))
            })
            .children(self.render_context_menu(window, cx))
            .when(self.status_message.is_some(), |el| el.child(self.render_transient_notice(window)))
            .into_any_element()
    }
}

#[cfg(test)]
mod app_shell_tests {
    use super::helpers::{apply_face_consent_toggle, earliest_visible_poster_retry_deadline};
    use super::tab_summary_changed;
    use crate::models::TabJobSummary;

    #[test]
    fn tab_summary_changed_detects_idle_status_and_byte_transitions() {
        let base = TabJobSummary {
            total_count: 5,
            total_bytes: 1_000,
            encoding_count: 0,
            active_count: 1,
            queued_count: 2,
            queued_bytes: 500,
            done_count: 0,
            done_bytes: 0,
            active_bytes: 250,
            sources: Vec::new(),
        };
        assert!(!tab_summary_changed(None, None));
        assert!(tab_summary_changed(None, Some(&base)));
        assert!(tab_summary_changed(Some(&base), None));
        assert!(!tab_summary_changed(Some(&base), Some(&base)));

        // Last active job finishes (total_count unchanged, active_count 1 -> 0).
        let mut finished = base.clone();
        finished.active_count = 0;
        finished.active_bytes = 0;
        finished.done_count = 1;
        finished.done_bytes = 250;
        assert!(tab_summary_changed(Some(&base), Some(&finished)));

        // Idle replace-original updates total_bytes while counts stay flat.
        let mut replaced = finished.clone();
        replaced.total_bytes = 720;
        assert!(tab_summary_changed(Some(&finished), Some(&replaced)));
    }
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    #[::core::prelude::v1::test]
    fn face_consent_toggle_keeps_authoritative_value_on_failed_write() {
        // Simulate failed On -> Off write while authoritative store still has `true`
        let res = apply_face_consent_toggle(
            true,
            false,
            |_| Err("SQLITE_BUSY: database is locked".to_string()),
            || Ok(true),
        );
        assert_eq!(
            res,
            Err((true, "SQLITE_BUSY: database is locked".to_string()))
        );

        // Simulate successful On -> Off write
        let ok_res = apply_face_consent_toggle(true, false, |_| Ok(()), || Ok(false));
        assert_eq!(ok_res, Ok(false));
    }

    #[test]
    fn poster_failure_stops_after_one_delayed_retry_until_explicit_retry() {
        use super::helpers::poster_attempt_allowed;
        let mut errors = HashMap::new();
        let mut deadlines = HashMap::new();
        let now = Instant::now();
        let src = "bad.mp4";
        assert!(poster_attempt_allowed(src, &errors, &deadlines, now));
        errors.insert(src.to_string(), "Failed to decode".into());
        deadlines.insert(src.to_string(), now + Duration::from_secs(5));
        assert!(!poster_attempt_allowed(src, &errors, &deadlines, now));
        assert!(poster_attempt_allowed(src, &errors, &deadlines, now + Duration::from_secs(6)));
        deadlines.remove(src);
        assert!(!poster_attempt_allowed(src, &errors, &deadlines, now + Duration::from_secs(600)));
        errors.remove(src);
        assert!(poster_attempt_allowed(src, &errors, &deadlines, now));
    }

    #[::core::prelude::v1::test]
    fn poster_retry_wakeup_selects_earliest_visible_deadline_and_recovers_when_idle() {
        let t0 = Instant::now();
        let mut cached: HashMap<String, PathBuf> = HashMap::new();
        let inflight: HashSet<String> = HashSet::new();
        let mut retry_after: HashMap<String, Instant> = HashMap::new();

        // Visible item A failed with a 30ms backoff; visible item B failed with a 5s backoff;
        // off-screen item C has an earlier 5ms backoff that must NOT trigger a wake-up.
        let d_a = t0 + Duration::from_millis(30);
        let d_b = t0 + Duration::from_secs(5);
        let d_c = t0 + Duration::from_millis(5);
        retry_after.insert("/tmp/a.mp4".to_string(), d_a);
        retry_after.insert("/tmp/b.mp4".to_string(), d_b);
        retry_after.insert("/tmp/c.mp4".to_string(), d_c);

        let visible = ["/tmp/a.mp4", "/tmp/b.mp4"];
        let wake = earliest_visible_poster_retry_deadline(
            visible.iter().copied(),
            &cached,
            &inflight,
            &retry_after,
        );
        assert_eq!(wake, Some(d_a), "must pick earliest visible retry deadline");

        // Wait until the wake deadline passes without scrolling; simulate extractor recovery.
        std::thread::sleep(Duration::from_millis(40));
        let now = Instant::now();
        assert!(now >= d_a && now < d_b);
        // Retry eligible visible item A and cache it.
        let mut attempts = 0usize;
        for src in visible {
            if let Some(&until) = retry_after.get(src) {
                if now >= until {
                    attempts += 1;
                    retry_after.remove(src);
                    cached.insert(src.to_string(), PathBuf::from("/tmp/a.poster.jpg"));
                }
            }
        }
        assert_eq!(attempts, 1, "only expired visible poster should be retried");
        assert!(
            cached.contains_key("/tmp/a.mp4"),
            "recovered visible poster must be cached"
        );

        // Next wake-up now targets remaining visible item B.
        let next_wake = earliest_visible_poster_retry_deadline(
            visible.iter().copied(),
            &cached,
            &inflight,
            &retry_after,
        );
        assert_eq!(next_wake, Some(d_b));
    }

    #[test]
    fn shift_range_selection_forward_reverse_and_deselect() {
        let ordered: Vec<String> = (1..=6).map(|n| format!("j{n}")).collect();
        let mut sel = HashSet::new();
        let mut anchor: Option<String> = None;

        // Plain click selects j2 and sets anchor.
        super::MediaShackApp::apply_shift_range_selection(
            &mut sel,
            &mut anchor,
            "j2",
            false,
            &ordered,
        );
        assert_eq!(sel, HashSet::from(["j2".to_string()]));
        assert_eq!(anchor.as_deref(), Some("j2"));

        // Shift+Click forward to j5 selects j2..=j5.
        super::MediaShackApp::apply_shift_range_selection(
            &mut sel,
            &mut anchor,
            "j5",
            true,
            &ordered,
        );
        assert_eq!(
            sel,
            HashSet::from(["j2", "j3", "j4", "j5"].map(String::from))
        );
        assert_eq!(anchor.as_deref(), Some("j5"));

        // Shift+Click backward to j1 extends selection to j1..=j5.
        super::MediaShackApp::apply_shift_range_selection(
            &mut sel,
            &mut anchor,
            "j1",
            true,
            &ordered,
        );
        assert_eq!(
            sel,
            HashSet::from(["j1", "j2", "j3", "j4", "j5"].map(String::from))
        );

        // Uncheck j2, then Shift+Click checked j4 to deselect j2..=j4.
        super::MediaShackApp::apply_shift_range_selection(
            &mut sel,
            &mut anchor,
            "j2",
            false,
            &ordered,
        );
        assert!(!sel.contains("j2"));
        super::MediaShackApp::apply_shift_range_selection(
            &mut sel,
            &mut anchor,
            "j4",
            true,
            &ordered,
        );
        assert_eq!(sel, HashSet::from(["j1".to_string(), "j5".to_string()]));
    }
}
