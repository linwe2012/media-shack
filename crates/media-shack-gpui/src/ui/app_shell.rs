use crate::backend::{
    AppUiSettings, Backend, BackendEvent, ImportPhase, ImportProgressSnapshot, OptionalToolsInfo,
    UiMetaSnapshot,
};
use crate::db::JobRowSummary;
use crate::models::{
    CleanupPolicy, ContainerFormat, EncodeRecipe, ErrorPolicy, JobProgressEvent, JobRecord,
    JobStatus, OutputMode, PresetFamily, PresetVariant, ProcessPriority, QueuePreflightReport,
    QueueTab, ReplaceBehavior, TabType, VideoCodec,
};
use crate::mpv_player::{probe_libmpv_status, MpvPlayer, MpvStatus};
use crate::ui::library_view::LibraryUiState;
use crate::ui::organize_view::OrganizeUiState;
use crate::ui::palette::{PendingCleanupConsent, SaveNameKind};
use crate::ui::preview_modal::PreviewCompareState;
use crate::ui::repair_view::RepairUiState;
use crate::ui::slider::{MediaSlider, MediaSliderEvent};
use crate::ui::tasks_view::TasksUiState;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::{ScrollableElement, Scrollbar, ScrollbarAxis};
use gpui_kit::component::{Icon, Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarTab {
    Setup,
    JobDetails,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchMode {
    Name,
    Path,
    Regex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextRuleAction {
    Include,
    Exclude,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextRuleTarget {
    Any,
    Path,
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextRuleMode {
    Text,
    Regex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextIncludeMatch {
    All,
    Any,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TextFilterRule {
    id: u64,
    action: TextRuleAction,
    target: TextRuleTarget,
    mode: TextRuleMode,
    value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodecFilter {
    All,
    H264,
    Hevc,
    Av1,
    ProRes,
    NonModern,
    ModernOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExploreFilter {
    All,
    Unreviewed,
    Compress,
    Protected,
    Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Order,
    SizeDesc,
    SizeAsc,
    BitrateDesc,
    BitrateAsc,
    DurationDesc,
    DurationAsc,
    NameAsc,
    NameDesc,
    CodecAsc,
    CodecDesc,
    ResDesc,
    ResAsc,
}

impl SortBy {
    fn toggle(self, primary: Self, alternate: Self) -> Self {
        if self == primary {
            alternate
        } else if self == alternate {
            Self::Order
        } else {
            primary
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CustomFilterField {
    Size,
    Bitrate,
    Resolution,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewDisplayMode {
    List,
    Gallery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MetricBarKind {
    Size,
    Bitrate,
    Duration,
    Off,
}



pub struct MediaShackApp {
    pub(super) backend: Arc<Backend>,
    /// Lightweight metadata snapshot (<1 ms, zero `jobs` rows).
    pub(super) meta: Option<UiMetaSnapshot>,
    /// Per-tab in-memory scalar row cache (~15–20 MB per 100k rows; zero JSON blobs).
    /// Switching back to an already-opened tab hits RAM directly with zero SQLite queries.
    pub(super) tab_rows_cache: HashMap<String, Arc<Vec<JobRowSummary>>>,
    loading_tab_id: Option<String>,
    last_load_ms: f64,
    last_from_cache: bool,
    pub(super) active_progress: Option<JobProgressEvent>,
    pub(super) selected_job_id: Option<String>,
    pub(super) selected_job_index: Option<usize>,
    pub(super) selected_ids: HashSet<String>,
    scroll_handle: UniformListScrollHandle,
    cached_filtered_indices: Vec<usize>,
    cached_active_count: usize,
    cached_ready_count: usize,
    cached_modern_count: usize,
    cached_explore_counts: (usize, usize, usize, usize, usize),
    cached_total_bytes: u64,
    cached_max_bytes: u64,
    cached_max_bitrate: f64,
    cached_max_duration: f64,
    view_display_mode: ViewDisplayMode,
    show_preview_col: bool,
    metric_bar_kind: MetricBarKind,
    metric_bar_menu_open: bool,
    gallery_scroll_handle: UniformListScrollHandle,
    poster_cache_paths: HashMap<String, std::path::PathBuf>,
    poster_inflight_keys: HashSet<String>,
    poster_retry_after: HashMap<String, std::time::Instant>,
    poster_last_visible_range: std::ops::Range<usize>,
    poster_scroll_debounce_gen: u64,
    poster_tab_preload_gen: u64,
    poster_bg_loading_active: bool,
    poster_warm_total: usize,
    poster_warm_done: usize,
    poster_retry_wake_at: Option<std::time::Instant>,
    poster_retry_wake_gen: u64,
    last_filter_ms: f64,
    is_generating_stress: bool,
    is_rescanning: bool,
    dismissed_paused_banner_tabs: HashSet<String>,
    lineage_expanded_tabs: HashSet<String>,
    pub(super) sidebar_open: bool,
    pub(super) sidebar_tab: SidebarTab,
    search_mode: SearchMode,
    pub(super) search_query: String,
    pub(super) search_input: Entity<InputState>,
    text_rules: Vec<TextFilterRule>,
    text_include_match: TextIncludeMatch,
    text_rule_seq: u64,
    text_rule_draft_action: TextRuleAction,
    text_rule_draft_target: TextRuleTarget,
    text_rule_draft_mode: TextRuleMode,
    text_rule_input: Entity<InputState>,
    text_rule_errors: HashMap<u64, String>,
    filters_drawer_open: bool,
    pub(super) stats_view_active: bool,
    pub(super) queue_view_active: bool,
    pub(super) library_view_active: bool,
    pub(super) tasks_modal_open: bool,
    pub(super) preview_compare_open: bool,
    queue_page_filter: &'static str,
    queue_scroll_handle: UniformListScrollHandle,
    filter_focus_handle: FocusHandle,
    active_filter_input: Option<CustomFilterField>,
    size_input_text: String,
    size_unit_gb: bool,
    bitrate_input_text: String,
    res_input_text: String,
    dur_input_text: String,
    dur_unit: &'static str,
    stats_top_by_bitrate: bool,
    pub(super) settings_open: bool,
    pub(super) ui_settings: AppUiSettings,
    optional_tools: OptionalToolsInfo,
    update_checking: bool,
    update_badge_text: String,
    settings_banner: Option<String>,
    crf_slider: Entity<MediaSlider>,
    titlebar_alpha_slider: Entity<MediaSlider>,
    bg_alpha_slider: Entity<MediaSlider>,
    preview_seek_slider: Entity<MediaSlider>,
    _slider_subs: Vec<Subscription>,
    codec_filter: CodecFilter,
    selected_codecs: HashSet<&'static str>,
    status_filter: &'static str,
    size_min_mb: f64,
    size_lt: bool,
    bitrate_mbps: f64,
    bitrate_lt: bool,
    res_height: u32,
    res_lt: bool,
    dur_secs: u32,
    dur_lt: bool,
    cached_codec_counts: (usize, usize, usize, usize),
    cached_status_counts: (usize, usize, usize, usize, usize, usize),
    explore_filter: ExploreFilter,
    sort_by: SortBy,
    forward_menu_open: bool,
    enc_actions_menu_open: bool,
    ocr_engine: Option<crate::intelligence::OcrEngineStatus>,
    ocr_pending_count: usize,
    vision_engine: Option<crate::intelligence::VisionEngineStatus>,
    face_engine: Option<crate::intelligence::FaceEngineStatus>,
    ocr_downloading: bool,
    ocr_download_error: Option<String>,
    cache_overview: Option<crate::cache::CacheOverview>,
    cache_busy: bool,
    reloading_ffprobe_tab: bool,
    mpv_status: MpvStatus,
    pub(super) mpv_player: Option<MpvPlayer>,
    preview_job_id: Option<String>,
    preview_playing: bool,
    preview_muted: bool,
    pub(super) preview_time_secs: f64,
    preview_duration_secs: f64,
    preview_render_image: Option<Arc<RenderImage>>,
    preview_frame_path: Option<std::path::PathBuf>,
    preview_frame_loading: bool,
    preview_frame_error: Option<String>,
    preview_playback_gen: u64,
    preview_seek_gen: u64,
    setup_advanced_open: bool,
    setup_help_open: HashSet<&'static str>,
    import_progress: Option<ImportProgressSnapshot>,
    import_cancel: Option<Arc<AtomicBool>>,
    import_poll_tick: usize,
    pub(super) status_message: Option<String>,
    pub(super) status_is_error: bool,
    pub(super) confirm_quit_open: bool,
    // Phase 1–4 feature parity state
    pub(super) palette_open: bool,
    pub(super) palette_input: Entity<InputState>,
    pub(super) palette_query: String,
    pub(super) palette_selected_idx: usize,
    pub(super) rename_tab_id: Option<String>,
    pub(super) rename_tab_input: Entity<InputState>,
    pub(super) save_name_kind: Option<SaveNameKind>,
    pub(super) save_name_input: Entity<InputState>,
    pub(super) output_tmpl_input: Entity<InputState>,
    pub(super) regex_find_input: Entity<InputState>,
    pub(super) regex_replace_input: Entity<InputState>,
    pub(super) llm_endpoint_input: Entity<InputState>,
    pub(super) llm_model_input: Entity<InputState>,
    pub(super) llm_api_key_input: Entity<InputState>,
    pub(super) ocr_alias_from_input: Entity<InputState>,
    pub(super) ocr_alias_to_input: Entity<InputState>,
    pub(super) job_edit_id: Option<String>,
    pub(super) job_edit_dest_input: Entity<InputState>,
    pub(super) job_edit_recipe: EncodeRecipe,
    pub(super) batch_resolve_open: bool,
    pub(super) batch_resolve_confirm_perm_delete: bool,
    pub(super) batch_resolve_job_ids: Vec<String>,
    pub(super) batch_resolve_dest_input: Entity<InputState>,
    pub(super) batch_resolve_candidates: Vec<crate::models::CleanupCandidate>,
    pub(super) batch_resolve_loading: bool,
    pub(super) batch_resolve_error: Option<String>,
    pub(super) batch_resolve_gen: u64,
    pub(super) detail_job_id: Option<String>,
    pub(super) detail_job_record: Option<JobRecord>,
    pub(super) preflight_report: Option<QueuePreflightReport>,
    pub(super) pending_cleanup_consent: Option<PendingCleanupConsent>,
    pub(super) storyboard_frames: Option<(String, Vec<(f64, std::path::PathBuf)>)>,
    pub(super) storyboard_loading: bool,
    pub(super) compare_state: PreviewCompareState,
    pub(super) repair_ui: RepairUiState,
    pub(super) organize_ui: OrganizeUiState,
    pub(super) library_ui: LibraryUiState,
    pub(super) tasks_ui: TasksUiState,
}

impl MediaShackApp {
    pub fn new(backend: Arc<Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        Palette::set_theme_mode(&ui_settings.theme, Some(cx));
        Palette::set_accent_key(&ui_settings.accent, Some(cx));
        Palette::set_window_material(
            &ui_settings.window_material,
            ui_settings.titlebar_alpha,
            ui_settings.bg_alpha,
        );
        Palette::set_glass_style(&ui_settings.glass_style);
        Palette::apply_window_appearance(window, cx);
        let optional_tools = backend.detect_optional_tools();
        let ocr_engine = backend.get_ocr_engine_status().ok();
        let ocr_pending_count = backend
            .ocr_list_detections(Some("pending"))
            .map(|v| v.len())
            .unwrap_or(0);
        let vision_engine = backend.vision_get_engine_status().ok();
        let face_engine = backend.faces_get_engine_status().ok();
        let cache_overview = backend.get_cache_overview().ok();
        let initial_meta = backend.ui_meta_snapshot().ok();
        let initial_crf = initial_meta
            .as_ref()
            .and_then(|m| {
                m.queues
                    .iter()
                    .find(|q| q.id == m.active_queue_id)
                    .or_else(|| m.queues.first())
            })
            .map(|q| (q.recipe.crf, q.recipe.codec.crf_range().1))
            .unwrap_or((20, 51));
        let (initial_crf, initial_crf_max) = initial_crf;

        let mpv_status = probe_libmpv_status();
        let mpv_player = if mpv_status.available {
            MpvPlayer::new().ok()
        } else {
            None
        };

        let crf_slider =
            cx.new(|_| MediaSlider::new(0.0, initial_crf_max as f32, 1.0, initial_crf as f32));
        let titlebar_alpha_slider =
            cx.new(|_| MediaSlider::new(0.0, 100.0, 1.0, ui_settings.titlebar_alpha as f32));
        let bg_alpha_slider =
            cx.new(|_| MediaSlider::new(0.0, 100.0, 1.0, ui_settings.bg_alpha as f32));
        let preview_seek_slider =
            cx.new(|_| MediaSlider::new_compact(0.0, 60.0, 0.1, 0.0));

        let sub_crf = cx.subscribe(&crf_slider, |this, _, event: &MediaSliderEvent, cx| {
            let MediaSliderEvent::Change(val) = *event;
            if let Some(mut tab) = this.active_tab().cloned() {
                let (min_c, max_c) = tab.recipe.codec.crf_range();
                let new_crf = (val.round() as u32).clamp(min_c, max_c);
                if tab.recipe.crf != new_crf {
                    tab.recipe.crf = new_crf;
                    let _ = this.backend.update_queue_tab(&tab);
                    this.reload_meta_only(cx);
                }
            }
        });
        let sub_tb = cx.subscribe_in(
            &titlebar_alpha_slider,
            window,
            |this, _, event: &MediaSliderEvent, window, cx| {
                let MediaSliderEvent::Change(val) = *event;
                let pct = val.round().clamp(0.0, 100.0) as u8;
                if this.ui_settings.titlebar_alpha != pct {
                    this.ui_settings.titlebar_alpha = pct;
                    Palette::set_window_material(
                        &this.ui_settings.window_material,
                        this.ui_settings.titlebar_alpha,
                        this.ui_settings.bg_alpha,
                    );
                    Palette::apply_window_appearance(window, cx);
                    this.persist_settings();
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
                if this.ui_settings.bg_alpha != pct {
                    this.ui_settings.bg_alpha = pct;
                    Palette::set_window_material(
                        &this.ui_settings.window_material,
                        this.ui_settings.titlebar_alpha,
                        this.ui_settings.bg_alpha,
                    );
                    Palette::apply_window_appearance(window, cx);
                    this.persist_settings();
                    cx.notify();
                }
            },
        );
        let sub_seek = cx.subscribe(&preview_seek_slider, |this, _, event: &MediaSliderEvent, cx| {
            let MediaSliderEvent::Change(val) = *event;
            let target_secs = f64::from(val);
            let job = this
                .selected_job_index
                .and_then(|ix| this.active_rows()?.get(ix))
                .or_else(|| {
                    let first_ix = *this.cached_filtered_indices.first()?;
                    this.active_rows()?.get(first_ix)
                })
                .cloned();
            if let Some(job) = job {
                if !job.source_path.starts_with("mock://") {
                    let dur = if this.preview_job_id.as_deref() == Some(job.id.as_str())
                        && this.preview_duration_secs > 0.0
                    {
                        this.preview_duration_secs
                    } else {
                        job.duration_secs.unwrap_or(60.0).max(1.0)
                    };
                    this.seek_inline_preview(job.id, job.source_path, target_secs, dur, cx);
                }
            }
        });
        let initial_progress = initial_meta
            .as_ref()
            .and_then(|s| s.active_progress.clone());
        let initial_qid = initial_meta
            .as_ref()
            .map(|m| m.active_queue_id.clone())
            .unwrap_or_default();

        let mut tab_rows_cache = HashMap::new();
        let mut last_load_ms = 0.0;
        if !initial_qid.is_empty() {
            let t0 = Instant::now();
            if let Ok(rows) = backend.load_tab_rows(&initial_qid) {
                last_load_ms = t0.elapsed().as_secs_f64() * 1000.0;
                tab_rows_cache.insert(initial_qid, Arc::new(rows));
            }
        }

        let backend_poll = backend.clone();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let events = backend_poll.drain_events();
            if events.is_empty() {
                continue;
            }
            let mut needs_meta = false;
            let mut needs_tasks = false;
            let mut latest_progress: Option<JobProgressEvent> = None;
            for ev in events {
                match ev {
                    BackendEvent::SnapshotChanged => needs_meta = true,
                    BackendEvent::JobProgress(p) => latest_progress = Some(p),
                    BackendEvent::Other(name, _) => {
                        if name == "task_updated" || name == "tasks_updated" || name == "catalog_updated" {
                            needs_tasks = true;
                        }
                    }
                }
            }
            let refreshed_meta = if needs_meta {
                backend_poll.ui_meta_snapshot().ok()
            } else {
                None
            };
            let update_res = this.update(cx, |app, cx| {
                if let Some(m) = refreshed_meta {
                    let active_qid = m.active_queue_id.clone();
                    let active_is_encoding = m
                        .tab_job_summaries
                        .get(&active_qid)
                        .map(|s| s.active_count > 0)
                        .unwrap_or(false);
                    // Only invalidate the active tab cache if its count changed or it's actively encoding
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
                        .unwrap_or(true);
                    app.active_progress = m.active_progress.clone();
                    app.meta = Some(m);
                    if count_changed || active_is_encoding {
                        app.ensure_tab_rows_loaded(&active_qid, true, cx);
                    } else {
                        app.rebuild_filtered_cache();
                    }
                }
                if let Some(prog) = latest_progress {
                    app.active_progress = Some(prog);
                }
                if needs_tasks && app.tasks_modal_open {
                    app.refresh_tasks_and_cache(cx);
                }
                cx.notify();
            });
            if update_res.is_err() {
                break;
            }
        })
        .detach();

        let initial_preview_muted = ui_settings.preview_muted;
        if initial_preview_muted {
            if let Some(ref mpv) = mpv_player {
                mpv.set_muted(true);
            }
        }

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search files, paths, regex…"));
        let palette_input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a command or action…"));
        let rename_tab_input = cx.new(|cx| InputState::new(window, cx).placeholder("Tab name"));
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
        let output_tmpl_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("$sourceFolder/encoded/$sourceFileName")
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
        let ocr_alias_to_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Canonical creator (e.g. UserName)"));
        let job_edit_dest_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Destination output path"));
        let batch_resolve_dest_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Optional target folder override"));
        let text_rule_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Include path or text in video (Enter to add)…")
        });

        let organize_ui = OrganizeUiState::new(window, cx);
        let library_ui = LibraryUiState::new(window, cx);

        let sub_text_rule = cx.subscribe_in(&text_rule_input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.add_text_filter_rule(window, cx);
            }
        });

        let sub_search = cx.subscribe(&search_input, |this, inp, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let next_q = inp.read(cx).value().to_string();
                if this.search_query != next_q {
                    this.search_query = next_q;
                    this.rebuild_filtered_cache();
                    cx.notify();
                }
            }
        });
        let sub_pal = cx.subscribe_in(&palette_input, window, |this, inp, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::Change => {
                    this.palette_query = inp.read(cx).value().to_string();
                    this.palette_selected_idx = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let actions = this.palette_actions();
                    if let Some(act) = actions.get(this.palette_selected_idx).or_else(|| actions.first()) {
                        let run = act.run;
                        this.palette_open = false;
                        (run)(this, window, cx);
                    }
                }
                _ => {}
            }
        });
        let sub_ren = cx.subscribe(&rename_tab_input, |this, inp, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                if let Some(qid) = this.rename_tab_id.clone() {
                    let name = inp.read(cx).value().to_string();
                    if let Err(e) = this.backend.rename_queue_tab(&qid, &name) {
                        this.set_error(e);
                    } else {
                        this.rename_tab_id = None;
                        this.reload_meta_only(cx);
                    }
                    cx.notify();
                }
            }
        });
        let sub_lib_search = cx.subscribe(&library_ui.search_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.run_library_query(cx);
            }
        });

        let mut app = Self {
            backend,
            meta: initial_meta,
            tab_rows_cache,
            loading_tab_id: None,
            last_load_ms,
            last_from_cache: false,
            active_progress: initial_progress,
            selected_job_id: None,
            selected_job_index: None,
            selected_ids: HashSet::new(),
            scroll_handle: UniformListScrollHandle::new(),
            cached_filtered_indices: Vec::new(),
            cached_active_count: 0,
            cached_ready_count: 0,
            cached_modern_count: 0,
            cached_explore_counts: (0, 0, 0, 0, 0),
            cached_total_bytes: 0,
            cached_max_bytes: 1,
            cached_max_bitrate: 1.0,
            cached_max_duration: 1.0,
            view_display_mode: ViewDisplayMode::List,
            show_preview_col: true,
            metric_bar_kind: MetricBarKind::Size,
            metric_bar_menu_open: false,
            gallery_scroll_handle: UniformListScrollHandle::new(),
            poster_cache_paths: HashMap::new(),
            poster_inflight_keys: HashSet::new(),
            poster_retry_after: HashMap::new(),
            poster_last_visible_range: 0..0,
            poster_scroll_debounce_gen: 0,
            poster_tab_preload_gen: 0,
            poster_bg_loading_active: false,
            poster_warm_total: 0,
            poster_warm_done: 0,
            poster_retry_wake_at: None,
            poster_retry_wake_gen: 0,
            last_filter_ms: 0.0,
            is_generating_stress: false,
            is_rescanning: false,
            dismissed_paused_banner_tabs: HashSet::new(),
            lineage_expanded_tabs: HashSet::new(),
            sidebar_open: true,
            sidebar_tab: SidebarTab::Setup,
            search_mode: SearchMode::Name,
            search_query: String::new(),
            search_input,
            text_rules: Vec::new(),
            text_include_match: TextIncludeMatch::All,
            text_rule_seq: 1,
            text_rule_draft_action: TextRuleAction::Include,
            text_rule_draft_target: TextRuleTarget::Any,
            text_rule_draft_mode: TextRuleMode::Text,
            text_rule_input,
            text_rule_errors: HashMap::new(),
            filters_drawer_open: false,
            stats_view_active: false,
            queue_view_active: false,
            library_view_active: false,
            tasks_modal_open: false,
            preview_compare_open: false,
            queue_page_filter: "all",
            queue_scroll_handle: UniformListScrollHandle::new(),
            filter_focus_handle: cx.focus_handle(),
            active_filter_input: None,
            size_input_text: String::new(),
            size_unit_gb: true,
            bitrate_input_text: String::new(),
            res_input_text: String::new(),
            dur_input_text: String::new(),
            dur_unit: "m",
            stats_top_by_bitrate: false,
            settings_open: false,
            ui_settings,
            optional_tools,
            update_checking: false,
            update_badge_text: "Up to date".to_string(),
            settings_banner: None,
            crf_slider,
            titlebar_alpha_slider,
            bg_alpha_slider,
            preview_seek_slider,
            _slider_subs: vec![sub_crf, sub_tb, sub_bg, sub_seek, sub_search, sub_text_rule, sub_pal, sub_ren, sub_lib_search],
            codec_filter: CodecFilter::All,
            selected_codecs: HashSet::new(),
            status_filter: "all",
            size_min_mb: 0.0,
            size_lt: false,
            bitrate_mbps: 0.0,
            bitrate_lt: false,
            res_height: 0,
            res_lt: false,
            dur_secs: 0,
            dur_lt: false,
            cached_codec_counts: (0, 0, 0, 0),
            cached_status_counts: (0, 0, 0, 0, 0, 0),
            explore_filter: ExploreFilter::All,
            sort_by: SortBy::Order,
            forward_menu_open: false,
            enc_actions_menu_open: false,
            ocr_engine,
            ocr_pending_count,
            vision_engine,
            face_engine,
            ocr_downloading: false,
            ocr_download_error: None,
            cache_overview,
            cache_busy: false,
            reloading_ffprobe_tab: false,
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
            setup_advanced_open: false,
            setup_help_open: HashSet::new(),
            import_progress: None,
            import_cancel: None,
            import_poll_tick: 0,
            status_message: None,
            status_is_error: false,
            confirm_quit_open: false,
            palette_open: false,
            palette_input,
            palette_query: String::new(),
            palette_selected_idx: 0,
            rename_tab_id: None,
            rename_tab_input,
            save_name_kind: None,
            save_name_input,
            output_tmpl_input,
            regex_find_input,
            regex_replace_input,
            llm_endpoint_input,
            llm_model_input,
            llm_api_key_input,
            ocr_alias_from_input,
            ocr_alias_to_input,
            job_edit_id: None,
            job_edit_dest_input,
            job_edit_recipe: EncodeRecipe::archive_balanced_default(),
            batch_resolve_open: false,
            batch_resolve_confirm_perm_delete: false,
            batch_resolve_job_ids: Vec::new(),
            batch_resolve_dest_input,
            batch_resolve_candidates: Vec::new(),
            batch_resolve_loading: false,
            batch_resolve_error: None,
            batch_resolve_gen: 0,
            detail_job_id: None,
            detail_job_record: None,
            preflight_report: None,
            pending_cleanup_consent: None,
            storyboard_frames: None,
            storyboard_loading: false,
            compare_state: PreviewCompareState::default(),
            repair_ui: RepairUiState::default(),
            organize_ui,
            library_ui,
            tasks_ui: TasksUiState::default(),
        };
        app.refresh_repair_ui_state();
        app.load_persisted_ui_filters();
        let init_qid = app.active_queue_id();
        if !init_qid.is_empty() {
            app.selected_ids = app.backend.load_checked_jobs(&init_qid);
            app.refresh_organize_overview(&init_qid);
        }
        app.rebuild_filtered_cache();
        if app.ui_settings.auto_update_check {
            let backend_upd = app.backend.clone();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { backend_upd.check_for_updates() })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if let Ok(info) = res {
                        if info.update_available {
                            app.update_badge_text = format!("Update {} available", info.latest_version);
                        } else {
                            app.update_badge_text = "Up to date".to_string();
                        }
                        app.tasks_ui.update_result = Some(info);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        app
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
            true
        }
    }

    pub(super) fn load_persisted_ui_filters(&mut self) {
        if let Ok(val) = self.backend.get_ui_filters() {
            if let Some(obj) = val.get("gpui").and_then(|v| v.as_object()) {
                if let Some(m) = obj.get("search_mode").and_then(|v| v.as_str()) {
                    self.search_mode = match m {
                        "path" => SearchMode::Path,
                        "regex" => SearchMode::Regex,
                        _ => SearchMode::Name,
                    };
                }
                if let Some(mb) = obj.get("size_min_mb").and_then(|v| v.as_f64()) {
                    self.size_min_mb = mb;
                    if mb >= 1024.0 {
                        self.size_unit_gb = true;
                        self.size_input_text = format!("{:.1}", mb / 1024.0).trim_end_matches(".0").to_string();
                    } else if mb > 0.0 {
                        self.size_unit_gb = false;
                        self.size_input_text = format!("{:.0}", mb);
                    }
                }
                if let Some(lt) = obj.get("size_lt").and_then(|v| v.as_bool()) {
                    self.size_lt = lt;
                }
                if let Some(br) = obj.get("bitrate_mbps").and_then(|v| v.as_f64()) {
                    self.bitrate_mbps = br;
                    if br > 0.0 {
                        self.bitrate_input_text = format!("{:.1}", br).trim_end_matches(".0").to_string();
                    }
                }
                if let Some(lt) = obj.get("bitrate_lt").and_then(|v| v.as_bool()) {
                    self.bitrate_lt = lt;
                }
                if let Some(rh) = obj.get("res_height").and_then(|v| v.as_u64()) {
                    self.res_height = rh as u32;
                    if rh > 0 {
                        self.res_input_text = rh.to_string();
                    }
                }
                if let Some(lt) = obj.get("res_lt").and_then(|v| v.as_bool()) {
                    self.res_lt = lt;
                }
                if let Some(ds) = obj.get("dur_secs").and_then(|v| v.as_u64()) {
                    self.dur_secs = ds as u32;
                    if ds >= 3600 {
                        self.dur_unit = "h";
                        self.dur_input_text = format!("{}", ds / 3600);
                    } else if ds >= 60 {
                        self.dur_unit = "m";
                        self.dur_input_text = format!("{}", ds / 60);
                    } else if ds > 0 {
                        self.dur_unit = "s";
                        self.dur_input_text = ds.to_string();
                    }
                }
                if let Some(lt) = obj.get("dur_lt").and_then(|v| v.as_bool()) {
                    self.dur_lt = lt;
                }
                if let Some(m) = obj.get("text_include_match").and_then(|v| v.as_str()) {
                    self.text_include_match = if m == "any" {
                        TextIncludeMatch::Any
                    } else {
                        TextIncludeMatch::All
                    };
                }
                if let Some(arr) = obj.get("text_rules").and_then(|v| v.as_array()) {
                    self.text_rules.clear();
                    for item in arr {
                        let Some(val) = item.get("value").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        let trimmed = val.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let action = match item.get("action").and_then(|v| v.as_str()) {
                            Some("exclude") => TextRuleAction::Exclude,
                            _ => TextRuleAction::Include,
                        };
                        let target = match item.get("target").and_then(|v| v.as_str()) {
                            Some("path") => TextRuleTarget::Path,
                            Some("name") => TextRuleTarget::Name,
                            _ => TextRuleTarget::Any,
                        };
                        let mode = match item.get("mode").and_then(|v| v.as_str()) {
                            Some("regex") => TextRuleMode::Regex,
                            _ => TextRuleMode::Text,
                        };
                        let id = self.text_rule_seq;
                        self.text_rule_seq = self.text_rule_seq.wrapping_add(1);
                        self.text_rules.push(TextFilterRule {
                            id,
                            action,
                            target,
                            mode,
                            value: trimmed.to_string(),
                        });
                    }
                }
            }
        }
    }

    pub(super) fn persist_ui_filters(&self) {
        let mode_str = match self.search_mode {
            SearchMode::Name => "name",
            SearchMode::Path => "path",
            SearchMode::Regex => "regex",
        };
        let rules_json: Vec<serde_json::Value> = self
            .text_rules
            .iter()
            .map(|r| {
                serde_json::json!({
                    "action": match r.action {
                        TextRuleAction::Include => "include",
                        TextRuleAction::Exclude => "exclude",
                    },
                    "target": match r.target {
                        TextRuleTarget::Any => "any",
                        TextRuleTarget::Path => "path",
                        TextRuleTarget::Name => "name",
                    },
                    "mode": match r.mode {
                        TextRuleMode::Text => "text",
                        TextRuleMode::Regex => "regex",
                    },
                    "value": r.value,
                })
            })
            .collect();
        let inc_match_str = match self.text_include_match {
            TextIncludeMatch::All => "all",
            TextIncludeMatch::Any => "any",
        };
        let _ = self.backend.save_ui_filters(
            "gpui",
            serde_json::json!({
                "search_mode": mode_str,
                "size_min_mb": self.size_min_mb,
                "size_lt": self.size_lt,
                "bitrate_mbps": self.bitrate_mbps,
                "bitrate_lt": self.bitrate_lt,
                "res_height": self.res_height,
                "res_lt": self.res_lt,
                "dur_secs": self.dur_secs,
                "dur_lt": self.dur_lt,
                "text_rules": rules_json,
                "text_include_match": inc_match_str,
            }),
        );
    }

    fn text_rule_placeholder(&self) -> &'static str {
        let exc = self.text_rule_draft_action == TextRuleAction::Exclude;
        if self.text_rule_draft_mode == TextRuleMode::Regex {
            if exc {
                "Exclude regex pattern (e.g. sample|trailer)…"
            } else {
                "Include regex pattern (e.g. sample|trailer)…"
            }
        } else {
            match (exc, self.text_rule_draft_target) {
                (true, TextRuleTarget::Path) => "Exclude folder or path text (e.g. /Archive/)…",
                (false, TextRuleTarget::Path) => "Include folder or path text (e.g. /Archive/)…",
                (true, TextRuleTarget::Name) => "Exclude text in file name (e.g. 1080p, sample)…",
                (false, TextRuleTarget::Name) => "Include text in file name (e.g. 1080p, sample)…",
                (true, TextRuleTarget::Any) => "Exclude path or text in video (Enter to add)…",
                (false, TextRuleTarget::Any) => "Include path or text in video (Enter to add)…",
            }
        }
    }

    fn sync_text_rule_placeholder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let ph = self.text_rule_placeholder();
        self.text_rule_input.update(cx, |s, cx| {
            s.set_placeholder(ph, window, cx);
        });
    }

    fn add_text_filter_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.text_rule_input.read(cx).value().to_string();
        let val = raw.trim().to_string();
        if val.is_empty() {
            return;
        }
        let val_lower = val.to_ascii_lowercase();
        let dup = self.text_rules.iter().any(|r| {
            r.action == self.text_rule_draft_action
                && r.target == self.text_rule_draft_target
                && r.mode == self.text_rule_draft_mode
                && r.value.to_ascii_lowercase() == val_lower
        });
        if !dup {
            let id = self.text_rule_seq;
            self.text_rule_seq = self.text_rule_seq.wrapping_add(1);
            self.text_rules.push(TextFilterRule {
                id,
                action: self.text_rule_draft_action,
                target: self.text_rule_draft_target,
                mode: self.text_rule_draft_mode,
                value: val,
            });
        }
        self.text_rule_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
        });
        self.persist_ui_filters();
        self.rebuild_filtered_cache();
        cx.notify();
    }

    pub(super) fn persist_selected_ids(&self) {
        let qid = self.active_queue_id();
        if !qid.is_empty() {
            self.backend.save_checked_jobs(&qid, &self.selected_ids);
        }
    }

    fn trigger_add_files(&mut self, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) && !self.ui_settings.allow_external_files {
            self.status_message = Some(
                "Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        if self.import_progress.is_some() {
            self.status_message = Some("An import is already in progress.".to_string());
            cx.notify();
            return;
        }
        let qid = self.active_queue_id();
        if qid.is_empty() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Select Videos to Load".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let label = if paths.len() == 1 {
                paths[0].to_string_lossy().to_string()
            } else {
                format!("{} selected file(s)", paths.len())
            };
            let _ = this.update(cx, |app, cx| {
                app.start_real_import(qid, paths, label, false, cx);
            });
        })
        .detach();
    }

    fn trigger_add_folder(&mut self, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) && !self.ui_settings.allow_external_files {
            self.status_message = Some(
                "Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        if self.import_progress.is_some() {
            self.status_message = Some("An import is already in progress.".to_string());
            cx.notify();
            return;
        }
        let qid = self.active_queue_id();
        if qid.is_empty() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Video Folder to Scan".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let label = paths[0].to_string_lossy().to_string();
            let _ = this.update(cx, |app, cx| {
                app.start_real_import(qid, paths, label, true, cx);
            });
        })
        .detach();
    }

    fn start_real_import(
        &mut self,
        qid: String,
        paths: Vec<std::path::PathBuf>,
        source_label: String,
        is_folder: bool,
        cx: &mut Context<Self>,
    ) {
        let initial = ImportProgressSnapshot {
            queue_id: qid.clone(),
            source_label: source_label.clone(),
            phase: ImportPhase::ScanningFiles,
            dirs_scanned: 0,
            files_found: 0,
            skipped_existing: 0,
            probed_done: 0,
            probed_total: 0,
            current_item: source_label,
            canceled: false,
        };
        let progress_shared = Arc::new(Mutex::new(initial.clone()));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let in_flight = Arc::new(AtomicBool::new(true));

        self.import_progress = Some(initial);
        self.import_cancel = Some(cancel_flag.clone());
        self.import_poll_tick = 0;
        self.status_message = None;
        cx.notify();

        // Poll live import progress every 80ms so phase, counters, and progress bar stay smooth
        let prog_poll = progress_shared.clone();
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
                        app.import_progress = Some(s);
                    }
                    app.import_poll_tick = app.import_poll_tick.wrapping_add(1);
                    cx.notify();
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Run filesystem scan + parallel ffprobe + SQLite batch upsert off the UI thread
        let backend = self.backend.clone();
        let prog_bg = progress_shared;
        let cancel_bg = cancel_flag;
        let flight_bg = in_flight;
        cx.spawn(async move |this, cx| {
            let qid_bg = qid.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let report = backend.import_real_paths_to_tab_with_progress(
                        &qid_bg,
                        &paths,
                        Some(prog_bg),
                        Some(cancel_bg),
                    )?;
                    let meta = backend.ui_meta_snapshot()?;
                    let rows = backend.load_tab_rows(&qid_bg)?;
                    Ok::<_, String>((report, meta, rows))
                })
                .await;
            flight_bg.store(false, Ordering::Relaxed);
            let _ = this.update(cx, |app, cx| {
                app.import_progress = None;
                app.import_cancel = None;
                match res {
                    Ok((report, meta, rows)) => {
                        app.active_progress = meta.active_progress.clone();
                        app.meta = Some(meta);
                        app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                        app.last_from_cache = false;
                        app.rebuild_filtered_cache();
                        if report.canceled {
                            app.status_message = Some(format!(
                                "Import canceled ({} dir(s) scanned).",
                                report.scanned_dirs
                            ));
                        } else if is_folder {
                            app.status_message = Some(format!(
                                "Scanned {} ({} dir(s)) in {:.0} ms · +{} video(s) ({} probed, {} skipped).",
                                report.source_label,
                                report.scanned_dirs,
                                report.elapsed_ms,
                                format_thousands(report.added),
                                format_thousands(report.probed),
                                report.skipped_existing
                            ));
                        } else {
                            app.status_message = Some(format!(
                                "Loaded +{} video(s) ({} probed, {} already in tab) in {:.0} ms.",
                                format_thousands(report.added),
                                format_thousands(report.probed),
                                report.skipped_existing,
                                report.elapsed_ms
                            ));
                        }
                    }
                    Err(err) => app.status_message = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_import_progress_card(
        &self,
        prog: &ImportProgressSnapshot,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_canceling = self
            .import_cancel
            .as_ref()
            .map(|c| c.load(Ordering::Relaxed))
            .unwrap_or(false);

        let (step_idx, headline, right_metric) = match prog.phase {
            ImportPhase::ScanningFiles => (
                0usize,
                "Step 1 of 3 · Scanning folders for video files…".to_string(),
                format!(
                    "{} dir(s) · {} video(s) found",
                    format_thousands(prog.dirs_scanned),
                    format_thousands(prog.files_found),
                ),
            ),
            ImportPhase::ProbingMetadata => {
                let pct = if prog.probed_total > 0 {
                    ((prog.probed_done as f64 / prog.probed_total as f64) * 100.0).clamp(0.0, 100.0)
                } else {
                    100.0
                };
                (
                    1usize,
                    "Step 2 of 3 · Reading video metadata (ffprobe)…".to_string(),
                    format!(
                        "{} / {} ({:.0}%)",
                        format_thousands(prog.probed_done),
                        format_thousands(prog.probed_total),
                        pct,
                    ),
                )
            }
            ImportPhase::SavingCatalog => (
                2usize,
                "Step 3 of 3 · Saving videos to catalog…".to_string(),
                format!("{} video(s)", format_thousands(prog.files_found)),
            ),
        };

        let progress_ratio: Option<f32> = match prog.phase {
            ImportPhase::ScanningFiles => None,
            ImportPhase::ProbingMetadata => {
                if prog.probed_total > 0 {
                    Some((prog.probed_done as f32 / prog.probed_total as f32).clamp(0.02, 1.0))
                } else {
                    Some(1.0)
                }
            }
            ImportPhase::SavingCatalog => Some(1.0),
        };

        // Smoothly sliding indeterminate bar during directory walk
        let indet_left = ((self.import_poll_tick % 36) as f32 / 36.0) * 0.72;

        let current_prefix = match prog.phase {
            ImportPhase::ScanningFiles => "Scanning:",
            ImportPhase::ProbingMetadata => "Probing:",
            ImportPhase::SavingCatalog => "Status:",
        };

        let steps = [
            (0usize, "1. Scan Files"),
            (1usize, "2. Read Metadata (ffprobe)"),
            (2usize, "3. Save Catalog"),
        ];

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::accent_border())
            // Header row: phase title + metric + Cancel button
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .min_w_0()
                            .child(lucide_icon(
                                match prog.phase {
                                    ImportPhase::ScanningFiles => IconName::FolderOpen,
                                    ImportPhase::ProbingMetadata => IconName::Activity,
                                    ImportPhase::SavingCatalog => IconName::Database,
                                },
                                14.0,
                                Palette::accent_text(),
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(headline),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child(right_metric),
                            )
                            .child(
                                div()
                                    .id("btn-cancel-import")
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .hover(|s| s.border_color(Palette::danger()))
                                    .text_xs()
                                    .text_color(if is_canceling {
                                        Palette::muted()
                                    } else {
                                        Palette::danger()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ref flag) = this.import_cancel {
                                            flag.store(true, Ordering::Relaxed);
                                            cx.notify();
                                        }
                                    }))
                                    .child(if is_canceling { "Canceling…" } else { "Cancel" }),
                            ),
                    ),
            )
            // 3-step pipeline pills
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(steps.into_iter().map(|(idx, label)| {
                        let is_done = idx < step_idx;
                        let is_active = idx == step_idx;
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded_full()
                            .text_xs()
                            .bg(if is_done {
                                Palette::ok_soft()
                            } else if is_active {
                                Palette::accent_soft()
                            } else {
                                Palette::surface_elevated()
                            })
                            .text_color(if is_done {
                                Palette::ok()
                            } else if is_active {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .when(is_done, |el| {
                                el.child(lucide_icon(IconName::Check, 10.5, Palette::ok()))
                            })
                            .child(label)
                    })),
            )
            // Progress bar track
            .child(
                div()
                    .relative()
                    .h(px(6.0))
                    .w_full()
                    .rounded_full()
                    .bg(Palette::canvas())
                    .overflow_hidden()
                    .map(|track| match progress_ratio {
                        Some(r) => track.child(
                            div()
                                .h_full()
                                .w(relative(r))
                                .rounded_full()
                                .bg(Palette::accent()),
                        ),
                        None => track.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(indet_left))
                                .w(relative(0.28))
                                .rounded_full()
                                .bg(Palette::accent()),
                        ),
                    }),
            )
            // Detail row: current item + skipped/source info
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .text_xs()
                    .text_color(Palette::muted())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .flex_1()
                            .min_w_0()
                            .child(div().flex_shrink_0().child(current_prefix))
                            .child(
                                div()
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(prog.current_item.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(if prog.skipped_existing > 0 {
                                format!(
                                    "{} already in tab · {}",
                                    format_thousands(prog.skipped_existing),
                                    prog.source_label
                                )
                            } else {
                                prog.source_label.clone()
                            }),
                    ),
            )
    }

    fn has_paused_waiting_jobs(&self) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        if !tab.is_paused {
            return false;
        }
        self.active_rows()
            .map(|rows| {
                rows.iter().any(|j| {
                    matches!(
                        j.status,
                        JobStatus::Ready | JobStatus::Queued | JobStatus::Interrupted
                    )
                })
            })
            .unwrap_or(false)
    }

    pub(super) fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
        self.status_is_error = false;
    }

    pub(super) fn set_error(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
        self.status_is_error = true;
    }

    /// Reloads ONLY lightweight metadata (<1 ms) without touching SQLite `jobs` rows.
    pub(super) fn reload_meta_only(&mut self, cx: &mut Context<Self>) {
        match self.backend.ui_meta_snapshot() {
            Ok(m) => {
                self.active_progress = m.active_progress.clone();
                self.meta = Some(m);
                self.rebuild_filtered_cache();
            }
            Err(err) => {
                self.set_error(err);
            }
        }
        cx.notify();
    }

    /// Ensures the given tab's compact scalar rows are in `tab_rows_cache`.
    /// - Cache hit (`!force`): instant (<2 ms), zero SQLite queries!
    /// - Cache miss (`force` or first open): loads scalar columns asynchronously on background thread.
    pub(super) fn ensure_tab_rows_loaded(&mut self, queue_id: &str, force: bool, cx: &mut Context<Self>) {
        if !force && self.tab_rows_cache.contains_key(queue_id) {
            self.loading_tab_id = None;
            self.last_from_cache = true;
            self.last_load_ms = 0.0;
            self.rebuild_filtered_cache();
            cx.notify();
            return;
        }
        let qid = queue_id.to_string();
        self.loading_tab_id = Some(qid.clone());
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
                if app.loading_tab_id.as_deref() == Some(qid.as_str()) {
                    app.loading_tab_id = None;
                }
                match res {
                    Ok(rows) => {
                        app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                        app.last_load_ms = load_ms;
                        app.last_from_cache = false;
                        if app.active_queue_id() == qid {
                            app.rebuild_filtered_cache();
                            app.ensure_posters_warmed_for_active_tab(cx);
                        }
                    }
                    Err(err) => {
                        app.status_message = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_metric_bar_dropdown(&self, prefix: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let current_icon = match self.metric_bar_kind {
            MetricBarKind::Size => IconName::Database,
            MetricBarKind::Bitrate => IconName::Activity,
            MetricBarKind::Duration => IconName::Clock,
            MetricBarKind::Off => IconName::X,
        };
        let opts = [
            (MetricBarKind::Size, "Size", IconName::Database),
            (MetricBarKind::Bitrate, "Bitrate", IconName::Activity),
            (MetricBarKind::Duration, "Duration", IconName::Clock),
            (MetricBarKind::Off, "Off", IconName::X),
        ];
        div()
            .relative()
            .child(
                toolbar_control_btn(
                    SharedString::from(format!("{prefix}-metric-bar-btn")),
                    self.metric_bar_menu_open,
                )
                .gap(px(3.0))
                .px(px(8.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.metric_bar_menu_open = !this.metric_bar_menu_open;
                    cx.notify();
                }))
                .child(lucide_icon(
                    current_icon,
                    13.0,
                    if self.metric_bar_menu_open {
                        Palette::accent_text()
                    } else {
                        Palette::text()
                    },
                ))
                .child(lucide_icon(
                    if self.metric_bar_menu_open {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    },
                    10.5,
                    Palette::muted(),
                )),
            )
            .when(self.metric_bar_menu_open, |el| {
                el.child(
                    deferred(
                        div()
                            .absolute()
                            .top(px(CTRL_BAR_HEIGHT + 4.0))
                            .right_0()
                            .w(px(138.0))
                            .p(px(4.0))
                            .rounded(px(8.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border_strong())
                            .shadow_md()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .children(opts.into_iter().map(|(kind, label, icon)| {
                                let active = self.metric_bar_kind == kind;
                                div()
                                    .id(SharedString::from(format!("{prefix}-bar-opt-{label}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if active {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if active {
                                        Palette::accent_text()
                                    } else {
                                        Palette::text()
                                    })
                                    .when(!active, |b| b.hover(|s| s.bg(Palette::hover_bg())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.metric_bar_kind = kind;
                                        this.metric_bar_menu_open = false;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(7.0))
                                            .child(lucide_icon(
                                                icon,
                                                12.5,
                                                if active {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            ))
                                            .child(label),
                                    )
                                    .when(active, |b| {
                                        b.child(lucide_icon(
                                            IconName::Check,
                                            11.5,
                                            Palette::accent_text(),
                                        ))
                                    })
                            })),
                    )
                    .with_priority(1),
                )
            })
    }

    fn metric_bar_ratio_and_color(&self, job: &JobRowSummary) -> Option<(f32, Rgba)> {
        match self.metric_bar_kind {
            MetricBarKind::Off => None,
            MetricBarKind::Size => {
                let max_b = self.cached_max_bytes.max(1) as f64;
                let ratio = ((job.input_bytes as f64) / max_b).clamp(0.04, 1.0) as f32;
                Some((ratio, Palette::accent()))
            }
            MetricBarKind::Bitrate => {
                let br = job.bitrate_mbps().unwrap_or(0.0);
                if br <= 0.0 {
                    return Some((0.0, Palette::warn()));
                }
                let ratio = (br / self.cached_max_bitrate.max(0.1)).clamp(0.04, 1.0) as f32;
                Some((ratio, Palette::warn()))
            }
            MetricBarKind::Duration => {
                let d = job.duration_secs.unwrap_or(0.0);
                if d <= 0.0 {
                    return Some((0.0, Palette::ok()));
                }
                let ratio = (d / self.cached_max_duration.max(0.1)).clamp(0.04, 1.0) as f32;
                Some((ratio, Palette::ok()))
            }
        }
    }

    /// Background full-tab poster preloader:
    /// Phase 1 hydrates all already-cached disk posters into `poster_cache_paths` off the UI thread
    /// so scrolling hits RAM immediately without placeholder flashes.
    /// Phase 2 warms any remaining uncached posters in small background chunks while reporting
    /// progress in the bottom-left status indicator, while letting visible-range scrolls jump ahead.
    fn ensure_posters_warmed_for_active_tab(&mut self, cx: &mut Context<Self>) {
        if !self.show_preview_col && self.view_display_mode != ViewDisplayMode::Gallery {
            return;
        }
        let qid = self.active_queue_id();
        let total = self.cached_filtered_indices.len();
        if qid.is_empty() || total == 0 {
            return;
        }
        let Some(rows) = self.active_rows().cloned() else {
            return;
        };
        let mut candidates: Vec<(String, Option<f64>)> = Vec::with_capacity(total);
        let mut seen: HashSet<String> = HashSet::with_capacity(total);
        for &ix in &self.cached_filtered_indices {
            let Some(job) = rows.get(ix) else { continue };
            if job.source_path.is_empty()
                || job.source_path.starts_with("mock://")
                || self.poster_cache_paths.contains_key(&job.source_path)
            {
                continue;
            }
            if seen.insert(job.source_path.clone()) {
                candidates.push((job.source_path.clone(), job.duration_secs));
            }
        }
        if candidates.is_empty() {
            return;
        }
        let preload_gen = self.poster_tab_preload_gen.wrapping_add(1);
        self.poster_tab_preload_gen = preload_gen;
        self.poster_bg_loading_active = true;
        self.poster_warm_total = candidates.len();
        self.poster_warm_done = 0;
        cx.notify();

        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            // Phase 1: Fast disk-cache hydration across the whole tab in chunks of 128.
            let mut missing: Vec<(String, Option<f64>)> = Vec::new();
            for chunk in candidates.chunks(128) {
                let batch: Vec<(String, Option<f64>)> = chunk.to_vec();
                let b = backend.clone();
                let checked: Vec<(String, Option<f64>, Option<std::path::PathBuf>)> = cx
                    .background_executor()
                    .spawn(async move {
                        batch
                            .into_iter()
                            .map(|(src, dur)| {
                                let p = b.cached_poster_path(&src);
                                (src, dur, p)
                            })
                            .collect()
                    })
                    .await;
                let mut chunk_missing = Vec::new();
                let mut chunk_hits: Vec<(String, std::path::PathBuf)> = Vec::new();
                for (src, dur, p) in checked {
                    if let Some(path) = p {
                        chunk_hits.push((src, path));
                    } else {
                        chunk_missing.push((src, dur));
                    }
                }
                missing.extend(chunk_missing);
                let hits_count = chunk_hits.len();
                let keep_going = this
                    .update(cx, |app, cx| {
                        if app.poster_tab_preload_gen != preload_gen || app.active_queue_id() != qid {
                            return false;
                        }
                        for (src, path) in chunk_hits {
                            app.poster_retry_after.remove(&src);
                            app.poster_cache_paths.insert(src, path);
                        }
                        app.poster_warm_done = app.poster_warm_done.saturating_add(hits_count);
                        if hits_count > 0 {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    return;
                }
            }

            // Phase 2: Background FFmpeg extraction for uncached posters in small chunks of 4.
            for chunk in missing.chunks(4) {
                let candidates_chunk: Vec<(String, Option<f64>)> = chunk.to_vec();
                let to_run: Option<Vec<(String, Option<f64>)>> = this
                    .update(cx, |app, _| {
                        if app.poster_tab_preload_gen != preload_gen || app.active_queue_id() != qid {
                            return None;
                        }
                        let now = std::time::Instant::now();
                        let mut run_batch = Vec::new();
                        let mut skipped = 0usize;
                        for (src, dur) in candidates_chunk {
                            if app.poster_cache_paths.contains_key(&src)
                                || app.poster_inflight_keys.contains(&src)
                            {
                                skipped += 1;
                                continue;
                            }
                            if let Some(until) = app.poster_retry_after.get(&src) {
                                if now < *until {
                                    skipped += 1;
                                    continue;
                                }
                            }
                            app.poster_inflight_keys.insert(src.clone());
                            run_batch.push((src, dur));
                        }
                        if skipped > 0 {
                            app.poster_warm_done = app.poster_warm_done.saturating_add(skipped);
                        }
                        Some(run_batch)
                    })
                    .ok()
                    .flatten();

                let Some(batch) = to_run else {
                    return;
                };
                if batch.is_empty() {
                    continue;
                }
                let b = backend.clone();
                let results: Vec<(String, Option<std::path::PathBuf>)> = cx
                    .background_executor()
                    .spawn(async move {
                        batch
                            .into_iter()
                            .map(|(src, dur)| {
                                let p = b.warm_poster_for_source(&src, dur);
                                (src, p)
                            })
                            .collect()
                    })
                    .await;
                let keep_going = this
                    .update(cx, |app, cx| {
                        let retry_until = std::time::Instant::now() + std::time::Duration::from_secs(5);
                        let mut any_failed = false;
                        let count = results.len();
                        for (src, path) in results {
                            app.poster_inflight_keys.remove(&src);
                            if let Some(p) = path {
                                app.poster_retry_after.remove(&src);
                                app.poster_cache_paths.insert(src, p);
                            } else {
                                app.poster_retry_after.insert(src, retry_until);
                                any_failed = true;
                            }
                        }
                        app.poster_warm_done = app.poster_warm_done.saturating_add(count);
                        let still_current = app.poster_tab_preload_gen == preload_gen
                            && app.active_queue_id() == qid;
                        if still_current && any_failed {
                            app.schedule_poster_retry_wakeup(cx);
                        }
                        cx.notify();
                        still_current
                    })
                    .unwrap_or(false);
                if !keep_going {
                    return;
                }
            }

            let _ = this.update(cx, |app, cx| {
                if app.poster_tab_preload_gen == preload_gen {
                    app.poster_bg_loading_active = false;
                    if app.poster_inflight_keys.is_empty() {
                        app.poster_warm_total = 0;
                        app.poster_warm_done = 0;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Prioritize visible-range poster warming after a brief 250ms scroll settle
    /// so scrolling stays smooth while jumping ahead of the background full-tab pass.
    fn schedule_posters_debounced(
        &mut self,
        visible_range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !self.show_preview_col && self.view_display_mode != ViewDisplayMode::Gallery {
            return;
        }
        if visible_range == self.poster_last_visible_range {
            return;
        }
        self.poster_last_visible_range = visible_range.clone();
        let gen = self.poster_scroll_debounce_gen.wrapping_add(1);
        self.poster_scroll_debounce_gen = gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.poster_scroll_debounce_gen == gen {
                    app.schedule_posters_for_filtered_range(visible_range.clone(), cx);
                }
            });
        })
        .detach();
    }

    /// Schedule background poster warming for the visible filtered range plus a bounded look-ahead.
    /// Performs all disk cache checks and FFmpeg extraction off the UI thread, deduplicates
    /// in-flight requests by poster source key, tracks progress for the status bar, and retries
    /// transient failures after a short backoff instead of permanently caching `None`.
    fn schedule_posters_for_filtered_range(
        &mut self,
        visible_range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !self.show_preview_col && self.view_display_mode != ViewDisplayMode::Gallery {
            return;
        }
        let qid = self.active_queue_id();
        let total = self.cached_filtered_indices.len();
        if qid.is_empty() || total == 0 {
            return;
        }
        self.poster_last_visible_range = visible_range.clone();
        let start = visible_range.start.saturating_sub(8);
        let end = (visible_range.end.saturating_add(24)).min(total);
        if start >= end {
            return;
        }
        let Some(rows) = self.active_rows().cloned() else {
            return;
        };
        let now = std::time::Instant::now();
        let mut to_warm: Vec<(String, Option<f64>)> = Vec::new();
        for &ix in &self.cached_filtered_indices[start..end] {
            let Some(job) = rows.get(ix) else { continue };
            if job.source_path.is_empty() || job.source_path.starts_with("mock://") {
                continue;
            }
            if self.poster_cache_paths.contains_key(&job.source_path)
                || self.poster_inflight_keys.contains(&job.source_path)
            {
                continue;
            }
            if let Some(until) = self.poster_retry_after.get(&job.source_path) {
                if now < *until {
                    continue;
                }
            }
            self.poster_inflight_keys.insert(job.source_path.clone());
            to_warm.push((job.source_path.clone(), job.duration_secs));
            if to_warm.len() >= 48 {
                break;
            }
        }
        self.schedule_poster_retry_wakeup(cx);
        if to_warm.is_empty() {
            return;
        }
        if self.poster_inflight_keys.len() == to_warm.len() {
            self.poster_warm_total = to_warm.len();
            self.poster_warm_done = 0;
        } else {
            self.poster_warm_total = self.poster_warm_total.saturating_add(to_warm.len());
        }
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            for chunk in to_warm.chunks(6) {
                let batch: Vec<(String, Option<f64>)> = chunk.to_vec();
                let b = backend.clone();
                let results: Vec<(String, Option<std::path::PathBuf>)> = cx
                    .background_executor()
                    .spawn(async move {
                        batch
                            .into_iter()
                            .map(|(src, dur)| {
                                let p = b.warm_poster_for_source(&src, dur);
                                (src, p)
                            })
                            .collect()
                    })
                    .await;
                let keep_going = this
                    .update(cx, |app, cx| {
                        let retry_until = std::time::Instant::now() + std::time::Duration::from_secs(5);
                        let mut any_failed = false;
                        let count = results.len();
                        for (src, path) in results {
                            app.poster_inflight_keys.remove(&src);
                            if let Some(p) = path {
                                app.poster_retry_after.remove(&src);
                                app.poster_cache_paths.insert(src, p);
                            } else {
                                app.poster_retry_after.insert(src, retry_until);
                                any_failed = true;
                            }
                        }
                        app.poster_warm_done = app.poster_warm_done.saturating_add(count);
                        if app.poster_inflight_keys.is_empty() {
                            app.poster_warm_total = 0;
                            app.poster_warm_done = 0;
                        }
                        let same_tab = app.active_queue_id() == qid;
                        if same_tab && any_failed {
                            app.schedule_poster_retry_wakeup(cx);
                        }
                        cx.notify();
                        same_tab
                    })
                    .unwrap_or(false);
                if !keep_going {
                    let _ = this.update(cx, |app, _| {
                        for (src, _) in &to_warm {
                            app.poster_inflight_keys.remove(src);
                        }
                        if app.poster_inflight_keys.is_empty() {
                            app.poster_warm_total = 0;
                            app.poster_warm_done = 0;
                        }
                        app.poster_retry_wake_at = None;
                        app.poster_retry_wake_gen = app.poster_retry_wake_gen.wrapping_add(1);
                    });
                    break;
                }
            }
        })
        .detach();
    }

    /// Schedules a single deduplicated wake-up timer for the earliest outstanding retry deadline
    /// among currently visible rows so an idle gallery automatically retries after a transient failure.
    pub(super) fn schedule_poster_retry_wakeup(&mut self, cx: &mut Context<Self>) {
        if !self.show_preview_col && self.view_display_mode != ViewDisplayMode::Gallery {
            return;
        }
        let qid = self.active_queue_id();
        let total = self.cached_filtered_indices.len();
        if qid.is_empty() || total == 0 || self.poster_retry_after.is_empty() {
            return;
        }
        let Some(rows) = self.active_rows() else {
            return;
        };
        let vis_start = self.poster_last_visible_range.start.min(total);
        let vis_end = self.poster_last_visible_range.end.min(total);
        if vis_start >= vis_end {
            return;
        }
        let visible_paths = self.cached_filtered_indices[vis_start..vis_end]
            .iter()
            .filter_map(|&ix| rows.get(ix).map(|j| j.source_path.as_str()));
        let Some(earliest) = earliest_visible_poster_retry_deadline(
            visible_paths,
            &self.poster_cache_paths,
            &self.poster_inflight_keys,
            &self.poster_retry_after,
        ) else {
            return;
        };
        if let Some(scheduled) = self.poster_retry_wake_at {
            if scheduled <= earliest {
                return;
            }
        }
        self.poster_retry_wake_at = Some(earliest);
        let wake_gen = self.poster_retry_wake_gen.wrapping_add(1);
        self.poster_retry_wake_gen = wake_gen;
        let delay = earliest
            .saturating_duration_since(std::time::Instant::now())
            .saturating_add(std::time::Duration::from_millis(25));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |app, cx| {
                if app.poster_retry_wake_gen != wake_gen || app.active_queue_id() != qid {
                    return;
                }
                app.poster_retry_wake_at = None;
                let range = app.poster_last_visible_range.clone();
                app.schedule_posters_for_filtered_range(range, cx);
            });
        })
        .detach();
    }

    /// Unified face-grouping consent handler used by both Settings and Organize toggles.
    /// Displays only the saved authoritative value on success; on failure, syncs to the
    /// authoritative stored state and surfaces an explicit error.
    pub(super) fn set_faces_enabled(&mut self, desired: bool, cx: &mut Context<Self>) {
        match apply_face_consent_toggle(
            self.ui_settings.faces_enabled,
            desired,
            |v| self.backend.faces_set_enabled(v),
            || self.backend.faces_get_enabled(),
        ) {
            Ok(saved) => {
                self.ui_settings.faces_enabled = saved;
                self.persist_settings();
                self.set_status(if saved {
                    "Anonymous face grouping enabled."
                } else {
                    "Anonymous face grouping disabled."
                });
            }
            Err((authoritative, err)) => {
                self.ui_settings.faces_enabled = authoritative;
                self.persist_settings();
                self.set_error(format!("Failed to update face grouping preference: {err}"));
            }
        }
        cx.notify();
    }

    /// Open the Review / Publish Outputs modal and load cleanup candidates off the UI thread.
    pub(super) fn open_batch_resolve_modal(
        &mut self,
        job_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.batch_resolve_job_ids = job_ids;
        self.batch_resolve_confirm_perm_delete = false;
        self.batch_resolve_open = true;
        self.refresh_batch_resolve_candidates(cx);
    }

    /// Load cleanup candidates asynchronously off the GPUI render thread, bounded to the
    /// selected job IDs when non-empty.
    pub(super) fn refresh_batch_resolve_candidates(&mut self, cx: &mut Context<Self>) {
        let qid = self.active_queue_id();
        let selected_ids: Vec<String> = self.batch_resolve_job_ids.clone();
        let gen = self.batch_resolve_gen.wrapping_add(1);
        self.batch_resolve_gen = gen;
        self.batch_resolve_loading = true;
        self.batch_resolve_error = None;
        self.batch_resolve_candidates.clear();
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
                if !app.batch_resolve_open || app.batch_resolve_gen != gen {
                    return;
                }
                app.batch_resolve_loading = false;
                match res {
                    Ok(candidates) => {
                        app.batch_resolve_candidates = candidates;
                        app.batch_resolve_error = None;
                    }
                    Err(err) => {
                        app.batch_resolve_candidates.clear();
                        app.batch_resolve_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn active_tab(&self) -> Option<&QueueTab> {
        let meta = self.meta.as_ref()?;
        meta.queues
            .iter()
            .find(|q| q.id == meta.active_queue_id)
            .or_else(|| meta.queues.first())
    }

    pub(super) fn active_queue_id(&self) -> String {
        self.active_tab()
            .map(|t| t.id.clone())
            .or_else(|| self.meta.as_ref().map(|m| m.active_queue_id.clone()))
            .unwrap_or_default()
    }

    pub(super) fn active_rows(&self) -> Option<&Arc<Vec<JobRowSummary>>> {
        let qid = self.active_tab().map(|t| t.id.as_str())?;
        self.tab_rows_cache.get(qid)
    }

    /// Recomputes filtered + sorted indices over the active tab's in-memory `Vec<JobRowSummary>`
    /// so `render()` and `uniform_list` are strictly O(visible_rows).
    pub(super) fn rebuild_filtered_cache(&mut self) {
        let started = Instant::now();
        self.cached_filtered_indices.clear();
        self.cached_active_count = 0;
        self.cached_ready_count = 0;
        self.cached_explore_counts = (0, 0, 0, 0, 0);
        self.cached_total_bytes = 0;
        self.cached_max_bytes = 1;
        self.cached_max_bitrate = 1.0;
        self.cached_max_duration = 1.0;
        self.selected_job_index = None;
        self.text_rule_errors.clear();

        let Some(meta) = self.meta.as_ref() else {
            self.last_filter_ms = 0.0;
            return;
        };
        let active_tab = meta
            .queues
            .iter()
            .find(|q| q.id == meta.active_queue_id)
            .or_else(|| meta.queues.first());
        let Some(tab) = active_tab else {
            self.last_filter_ms = 0.0;
            return;
        };
        let Some(rows) = self.tab_rows_cache.get(&tab.id) else {
            self.cached_active_count = meta
                .tab_job_summaries
                .get(&tab.id)
                .map(|s| s.total_count)
                .unwrap_or(0);
            self.last_filter_ms = 0.0;
            return;
        };

        let active_mode = tab.tab_type;
        let sel_id = self.selected_job_id.as_deref();

        let mut compiled_include_rules: Vec<(TextRuleTarget, crate::queue_ops::CompiledSearchPattern)> = Vec::new();
        let mut compiled_exclude_rules: Vec<(TextRuleTarget, crate::queue_ops::CompiledSearchPattern)> = Vec::new();
        for rule in &self.text_rules {
            match crate::queue_ops::CompiledSearchPattern::compile(
                &rule.value,
                rule.mode == TextRuleMode::Regex,
            ) {
                Ok(pat) => match rule.action {
                    TextRuleAction::Include => compiled_include_rules.push((rule.target, pat)),
                    TextRuleAction::Exclude => compiled_exclude_rules.push((rule.target, pat)),
                },
                Err(err) => {
                    self.text_rule_errors.insert(rule.id, err);
                }
            }
        }
        let has_text_rules = !compiled_include_rules.is_empty() || !compiled_exclude_rules.is_empty();
        let include_any = self.text_include_match == TextIncludeMatch::Any;
        let mut indices = Vec::with_capacity(rows.len());
        let mut ready_count = 0usize;
        let mut modern_count = 0usize;
        let (mut c_all, mut c_unrev, mut c_comp, mut c_prot, mut c_rep) = (0, 0, 0, 0, 0);
        let (mut cc_h264, mut cc_av1, mut cc_hevc, mut cc_prores) = (0, 0, 0, 0);
        let (mut st_listed, mut st_sel, mut st_ready, mut st_done, mut st_attn, mut st_fail) =
            (0, 0, 0, 0, 0, 0);
        let mut total_bytes = 0u64;
        let mut max_bytes = 1u64;
        let mut max_bitrate = 1.0f64;
        let mut max_duration = 1.0f64;

        for (ix, j) in rows.iter().enumerate() {
            if sel_id == Some(j.id.as_str()) {
                self.selected_job_index = Some(ix);
            }
            if matches!(j.status, JobStatus::Ready | JobStatus::Queued) {
                ready_count += 1;
                st_ready += 1;
            } else if j.status == JobStatus::Listed {
                st_listed += 1;
            } else if j.status == JobStatus::Completed {
                st_done += 1;
            } else if j.status == JobStatus::NeedsAttention {
                st_attn += 1;
            } else if matches!(
                j.status,
                JobStatus::Failed | JobStatus::Interrupted | JobStatus::Canceled
            ) {
                st_fail += 1;
            }
            if self.selected_ids.contains(&j.id) {
                st_sel += 1;
            }

            let c = j.video_codec.as_str();
            match c {
                "H264" | "AVC1" => cc_h264 += 1,
                "AV1" => {
                    cc_av1 += 1;
                    modern_count += 1;
                }
                "HEVC" | "H265" => {
                    cc_hevc += 1;
                    modern_count += 1;
                }
                "PRORES" => cc_prores += 1,
                _ => {}
            }

            if active_mode == TabType::Explore {
                c_all += 1;
                let dec = meta
                    .job_decisions
                    .get(&j.id)
                    .map(String::as_str)
                    .unwrap_or("unreviewed");
                match dec {
                    "protected" => c_prot += 1,
                    "compress_balanced" | "compress_compact" => c_comp += 1,
                    "repair" => c_rep += 1,
                    _ => c_unrev += 1,
                }
                let exp_ok = match self.explore_filter {
                    ExploreFilter::All => true,
                    ExploreFilter::Unreviewed => dec == "unreviewed",
                    ExploreFilter::Compress => {
                        dec == "compress_balanced" || dec == "compress_compact"
                    }
                    ExploreFilter::Protected => dec == "protected",
                    ExploreFilter::Repair => dec == "repair",
                };
                if !exp_ok {
                    continue;
                }
            } else {
                let codec_ok = if !self.selected_codecs.is_empty() {
                    let canon = match c {
                        "H264" | "AVC1" => "H.264",
                        "HEVC" | "H265" => "HEVC",
                        "AV1" => "AV1",
                        "PRORES" => "ProRes",
                        _ => "",
                    };
                    self.selected_codecs.contains(canon)
                } else {
                    match self.codec_filter {
                        CodecFilter::All => true,
                        CodecFilter::H264 => c == "H264" || c == "AVC1",
                        CodecFilter::Hevc => c == "HEVC" || c == "H265",
                        CodecFilter::Av1 => c == "AV1",
                        CodecFilter::ProRes => c == "PRORES",
                        CodecFilter::NonModern => c != "HEVC" && c != "H265" && c != "AV1",
                        CodecFilter::ModernOnly => c == "HEVC" || c == "H265" || c == "AV1",
                    }
                };
                if !codec_ok {
                    continue;
                }

                let status_ok = match self.status_filter {
                    "listed" => j.status == JobStatus::Listed,
                    "selected" => self.selected_ids.contains(&j.id),
                    "ready" => matches!(j.status, JobStatus::Ready | JobStatus::Queued),
                    "completed" => j.status == JobStatus::Completed,
                    "needs_attention" => j.status == JobStatus::NeedsAttention,
                    "failed" => matches!(
                        j.status,
                        JobStatus::Failed | JobStatus::Interrupted | JobStatus::Canceled
                    ),
                    _ => true,
                };
                if !status_ok {
                    continue;
                }

                if self.size_min_mb > 0.0 {
                    let thresh_bytes = (self.size_min_mb * 1_048_576.0).round() as u64;
                    let ok = if self.size_lt {
                        j.input_bytes < thresh_bytes
                    } else {
                        j.input_bytes >= thresh_bytes
                    };
                    if !ok {
                        continue;
                    }
                }

                if self.bitrate_mbps > 0.0 {
                    let mbps = j.bitrate_mbps().unwrap_or(0.0);
                    let t = self.bitrate_mbps;
                    let ok = if self.bitrate_lt {
                        mbps > 0.0 && mbps < t
                    } else {
                        mbps >= t
                    };
                    if !ok {
                        continue;
                    }
                }

                if self.res_height > 0 {
                    let h = j.video_height.unwrap_or(0);
                    let ok = if self.res_lt {
                        h > 0 && h < self.res_height
                    } else {
                        h >= self.res_height
                    };
                    if !ok {
                        continue;
                    }
                }

                if self.dur_secs > 0 {
                    let d = j.duration_secs.unwrap_or(0.0);
                    let t = self.dur_secs as f64;
                    let ok = if self.dur_lt {
                        d > 0.0 && d < t
                    } else {
                        d >= t
                    };
                    if !ok {
                        continue;
                    }
                }
            }

            if !self.search_query.trim().is_empty() {
                let target_str = match self.search_mode {
                    SearchMode::Name => j.filename_ref(),
                    SearchMode::Path | SearchMode::Regex => j.source_rel_path.as_str(),
                };
                if !crate::queue_ops::matches_search_pattern(
                    target_str,
                    &self.search_query,
                    self.search_mode == SearchMode::Regex,
                ) {
                    continue;
                }
            }
            if active_mode != TabType::Explore && has_text_rules {
                let matches_rule = |target: TextRuleTarget, pat: &crate::queue_ops::CompiledSearchPattern| -> bool {
                    match target {
                        TextRuleTarget::Name => pat.is_match(j.filename_ref()),
                        TextRuleTarget::Path => {
                            pat.is_match(&j.source_path) || pat.is_match(&j.source_rel_path)
                        }
                        TextRuleTarget::Any => {
                            pat.is_match(&j.source_path)
                                || pat.is_match(&j.source_rel_path)
                                || pat.is_match(j.filename_ref())
                        }
                    }
                };
                if compiled_exclude_rules
                    .iter()
                    .any(|(target, pat)| matches_rule(*target, pat))
                {
                    continue;
                }
                if !compiled_include_rules.is_empty() {
                    let inc_ok = if include_any {
                        compiled_include_rules
                            .iter()
                            .any(|(target, pat)| matches_rule(*target, pat))
                    } else {
                        compiled_include_rules
                            .iter()
                            .all(|(target, pat)| matches_rule(*target, pat))
                    };
                    if !inc_ok {
                        continue;
                    }
                }
            }
            total_bytes = total_bytes.saturating_add(j.input_bytes);
            if j.input_bytes > max_bytes {
                max_bytes = j.input_bytes;
            }
            if let Some(mbps) = j.bitrate_mbps() {
                if mbps > max_bitrate {
                    max_bitrate = mbps;
                }
            }
            if let Some(d) = j.duration_secs {
                if d > max_duration {
                    max_duration = d;
                }
            }
            indices.push(ix);
        }

        match self.sort_by {
            SortBy::Order => {}
            SortBy::SizeDesc => {
                indices.sort_unstable_by(|&a, &b| rows[b].input_bytes.cmp(&rows[a].input_bytes))
            }
            SortBy::SizeAsc => {
                indices.sort_unstable_by(|&a, &b| rows[a].input_bytes.cmp(&rows[b].input_bytes))
            }
            SortBy::BitrateDesc => indices.sort_unstable_by(|&a, &b| {
                rows[b]
                    .bitrate_mbps()
                    .unwrap_or(0.0)
                    .total_cmp(&rows[a].bitrate_mbps().unwrap_or(0.0))
            }),
            SortBy::BitrateAsc => indices.sort_unstable_by(|&a, &b| {
                rows[a]
                    .bitrate_mbps()
                    .unwrap_or(0.0)
                    .total_cmp(&rows[b].bitrate_mbps().unwrap_or(0.0))
            }),
            SortBy::DurationDesc => indices.sort_unstable_by(|&a, &b| {
                rows[b]
                    .duration_secs
                    .unwrap_or(0.0)
                    .total_cmp(&rows[a].duration_secs.unwrap_or(0.0))
            }),
            SortBy::DurationAsc => indices.sort_unstable_by(|&a, &b| {
                rows[a]
                    .duration_secs
                    .unwrap_or(0.0)
                    .total_cmp(&rows[b].duration_secs.unwrap_or(0.0))
            }),
            SortBy::NameAsc => {
                indices.sort_unstable_by(|&a, &b| rows[a].filename_ref().cmp(rows[b].filename_ref()))
            }
            SortBy::NameDesc => {
                indices.sort_unstable_by(|&a, &b| rows[b].filename_ref().cmp(rows[a].filename_ref()))
            }
            SortBy::CodecAsc => {
                indices.sort_unstable_by(|&a, &b| rows[a].video_codec.cmp(&rows[b].video_codec))
            }
            SortBy::CodecDesc => {
                indices.sort_unstable_by(|&a, &b| rows[b].video_codec.cmp(&rows[a].video_codec))
            }
            SortBy::ResDesc => indices.sort_unstable_by(|&a, &b| {
                let pa = u64::from(rows[a].video_width.unwrap_or(0)) * u64::from(rows[a].video_height.unwrap_or(0));
                let pb = u64::from(rows[b].video_width.unwrap_or(0)) * u64::from(rows[b].video_height.unwrap_or(0));
                pb.cmp(&pa)
            }),
            SortBy::ResAsc => indices.sort_unstable_by(|&a, &b| {
                let pa = u64::from(rows[a].video_width.unwrap_or(0)) * u64::from(rows[a].video_height.unwrap_or(0));
                let pb = u64::from(rows[b].video_width.unwrap_or(0)) * u64::from(rows[b].video_height.unwrap_or(0));
                pa.cmp(&pb)
            }),
        }

        self.cached_filtered_indices = indices;
        self.cached_active_count = rows.len();
        self.cached_ready_count = ready_count;
        self.cached_modern_count = modern_count;
        self.cached_explore_counts = (c_all, c_unrev, c_comp, c_prot, c_rep);
        self.cached_codec_counts = (cc_h264, cc_av1, cc_hevc, cc_prores);
        self.cached_status_counts = (st_listed, st_sel, st_ready, st_done, st_attn, st_fail);
        self.cached_total_bytes = total_bytes;
        self.cached_max_bytes = max_bytes;
        self.cached_max_bitrate = max_bitrate;
        self.cached_max_duration = max_duration;
        self.last_filter_ms = started.elapsed().as_secs_f64() * 1000.0;
    }

    fn apply_custom_filter_input(&mut self, field: CustomFilterField) {
        match field {
            CustomFilterField::Size => {
                let val = self.size_input_text.trim().parse::<f64>().unwrap_or(0.0);
                self.size_min_mb = if val > 0.0 {
                    if self.size_unit_gb { val * 1024.0 } else { val }
                } else {
                    0.0
                };
            }
            CustomFilterField::Bitrate => {
                let val = self.bitrate_input_text.trim().parse::<f64>().unwrap_or(0.0);
                self.bitrate_mbps = if val > 0.0 { val } else { 0.0 };
            }
            CustomFilterField::Resolution => {
                let val = self.res_input_text.trim().parse::<u32>().unwrap_or(0);
                self.res_height = val;
            }
            CustomFilterField::Duration => {
                let val = self.dur_input_text.trim().parse::<f64>().unwrap_or(0.0);
                let mult = match self.dur_unit {
                    "h" => 3600.0,
                    "s" => 1.0,
                    _ => 60.0,
                };
                self.dur_secs = if val > 0.0 {
                    (val * mult).round() as u32
                } else {
                    0
                };
            }
        }
        self.persist_ui_filters();
    }

    fn handle_filter_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if (ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control) && key == "p" {
            if self.palette_open {
                self.palette_open = false;
                cx.notify();
            } else {
                self.open_palette(window, cx);
            }
            return;
        }
        if self.palette_open {
            match key {
                "escape" => {
                    self.palette_open = false;
                    cx.notify();
                }
                "down" => {
                    let max_i = self.palette_actions().len().saturating_sub(1);
                    self.palette_selected_idx = (self.palette_selected_idx + 1).min(max_i);
                    cx.notify();
                }
                "up" => {
                    self.palette_selected_idx = self.palette_selected_idx.saturating_sub(1);
                    cx.notify();
                }
                "enter" => {
                    let actions = self.palette_actions();
                    if let Some(act) = actions.get(self.palette_selected_idx).or_else(|| actions.first()) {
                        let run = act.run;
                        self.palette_open = false;
                        (run)(self, window, cx);
                    }
                }
                _ => {}
            }
            return;
        }
        let Some(field) = self.active_filter_input else {
            match key {
                "escape" => {
                    let mut changed = false;
                    if self.preview_compare_open {
                        self.close_preview_compare_modal(cx);
                        changed = true;
                    }
                    if self.tasks_modal_open {
                        self.tasks_modal_open = false;
                        changed = true;
                    }
                    if self.rename_tab_id.take().is_some() {
                        changed = true;
                    }
                    if self.save_name_kind.take().is_some() {
                        changed = true;
                    }
                    if self.pending_cleanup_consent.take().is_some() {
                        changed = true;
                    }
                    if self.job_edit_id.take().is_some() {
                        changed = true;
                    }
                    if self.batch_resolve_open {
                        self.batch_resolve_open = false;
                        changed = true;
                    }
                    if self.forward_menu_open {
                        self.forward_menu_open = false;
                        changed = true;
                    }
                    if self.enc_actions_menu_open {
                        self.enc_actions_menu_open = false;
                        changed = true;
                    }
                    if self.metric_bar_menu_open {
                        self.metric_bar_menu_open = false;
                        changed = true;
                    }
                    if self.filters_drawer_open {
                        self.filters_drawer_open = false;
                        changed = true;
                    }
                    if self.settings_open {
                        self.settings_open = false;
                        changed = true;
                    }
                    if self.library_view_active {
                        self.library_view_active = false;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }
                "up" | "down" if !self.settings_open && !self.cached_filtered_indices.is_empty() => {
                    if let Some(rows) = self.active_rows().cloned() {
                        let cur_pos = self.selected_job_id.as_deref().and_then(|sid| {
                            self.cached_filtered_indices
                                .iter()
                                .position(|&ix| rows.get(ix).map(|r| r.id.as_str()) == Some(sid))
                        });
                        let len = self.cached_filtered_indices.len();
                        let next_pos = match (cur_pos, key) {
                            (Some(p), "down") => (p + 1).min(len - 1),
                            (Some(p), "up") => p.saturating_sub(1),
                            (None, "down") => 0,
                            (None, "up") => len - 1,
                            _ => 0,
                        };
                        if let Some(&job_ix) = self.cached_filtered_indices.get(next_pos) {
                            if let Some(job) = rows.get(job_ix) {
                                let id_nav = job.id.clone();
                                self.selected_job_id = Some(id_nav.clone());
                                self.selected_job_index = Some(job_ix);
                                self.sync_inline_preview_for_selected(cx);
                                self.ensure_detail_job_loaded(&id_nav, cx);
                                cx.notify();
                            }
                        }
                    }
                }
                "space" if !self.settings_open => {
                    if let Some(id) = self.selected_job_id.clone() {
                        if self.selected_ids.contains(&id) {
                            self.selected_ids.remove(&id);
                        } else {
                            self.selected_ids.insert(id);
                        }
                        self.persist_selected_ids();
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        };
        match key {
            "escape" | "enter" => {
                self.active_filter_input = None;
                cx.notify();
            }
            "tab" => {
                let next = if ev.keystroke.modifiers.shift {
                    match field {
                        CustomFilterField::Size => CustomFilterField::Duration,
                        CustomFilterField::Bitrate => CustomFilterField::Size,
                        CustomFilterField::Resolution => CustomFilterField::Bitrate,
                        CustomFilterField::Duration => CustomFilterField::Resolution,
                    }
                } else {
                    match field {
                        CustomFilterField::Size => CustomFilterField::Bitrate,
                        CustomFilterField::Bitrate => CustomFilterField::Resolution,
                        CustomFilterField::Resolution => CustomFilterField::Duration,
                        CustomFilterField::Duration => CustomFilterField::Size,
                    }
                };
                self.active_filter_input = Some(next);
                cx.notify();
            }
            "backspace" => {
                let buf = match field {
                    CustomFilterField::Size => &mut self.size_input_text,
                    CustomFilterField::Bitrate => &mut self.bitrate_input_text,
                    CustomFilterField::Resolution => &mut self.res_input_text,
                    CustomFilterField::Duration => &mut self.dur_input_text,
                };
                buf.pop();
                self.apply_custom_filter_input(field);
                self.rebuild_filtered_cache();
                cx.notify();
            }
            _ => {
                let ch = ev
                    .keystroke
                    .key_char
                    .as_deref()
                    .or(Some(key))
                    .and_then(|s| {
                        let mut chars = s.chars();
                        let c = chars.next()?;
                        if chars.next().is_none() { Some(c) } else { None }
                    });
                if let Some(c) = ch {
                    let allow_dot = field != CustomFilterField::Resolution;
                    let buf = match field {
                        CustomFilterField::Size => &mut self.size_input_text,
                        CustomFilterField::Bitrate => &mut self.bitrate_input_text,
                        CustomFilterField::Resolution => &mut self.res_input_text,
                        CustomFilterField::Duration => &mut self.dur_input_text,
                    };
                    if buf.len() < 8 && (c.is_ascii_digit() || (allow_dot && c == '.' && !buf.contains('.'))) {
                        buf.push(c);
                        self.apply_custom_filter_input(field);
                        self.rebuild_filtered_cache();
                        cx.notify();
                    }
                }
            }
        }
    }

    pub(super) fn reset_all_filters(&mut self) {
        self.codec_filter = CodecFilter::All;
        self.selected_codecs.clear();
        self.status_filter = "all";
        self.size_min_mb = 0.0;
        self.size_lt = false;
        self.size_input_text.clear();
        self.bitrate_mbps = 0.0;
        self.bitrate_lt = false;
        self.bitrate_input_text.clear();
        self.res_height = 0;
        self.res_lt = false;
        self.res_input_text.clear();
        self.dur_secs = 0;
        self.dur_lt = false;
        self.dur_input_text.clear();
        self.text_rules.clear();
        self.text_rule_errors.clear();
        self.text_include_match = TextIncludeMatch::All;
        self.active_filter_input = None;
        self.persist_ui_filters();
    }

    fn active_filter_count(&self) -> usize {
        let mut n = self.text_rules.len();
        if self.codec_filter != CodecFilter::All || !self.selected_codecs.is_empty() {
            n += 1;
        }
        if self.status_filter != "all" {
            n += 1;
        }
        if self.size_min_mb > 0.0 {
            n += 1;
        }
        if self.bitrate_mbps > 0.0 {
            n += 1;
        }
        if self.res_height > 0 {
            n += 1;
        }
        if self.dur_secs > 0 {
            n += 1;
        }
        n
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let queues = self
            .meta
            .as_ref()
            .map(|s| s.queues.clone())
            .unwrap_or_default();
        let active_qid = self.active_queue_id();
        let summaries = self
            .meta
            .as_ref()
            .map(|s| s.tab_job_summaries.clone())
            .unwrap_or_default();
        let tab_count = queues.len();

        div()
            .id("titlebar-tab-strip")
            .flex()
            .items_end()
            .justify_between()
            .h(px(40.0))
            .pl(px(78.0))
            .pr(px(12.0))
            .pt(px(4.0))
            .bg(Palette::tab_strip())
            .when(self.settings_open || self.library_view_active, |el| {
                el.border_b_1().border_color(Palette::border())
            })
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _cx| {
                if ev.click_count >= 2 {
                    window.zoom_window();
                }
            })
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(0.0))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .mb(px(6.0))
                            .pl(px(2.0))
                            .pr(px(6.0))
                            .py(px(2.0))
                            .child(
                                img(if Palette::is_light() {
                                    "icons/brand-light.png"
                                } else {
                                    "icons/brand-dark.png"
                                })
                                .w(px(25.0))
                                .h(px(25.0)),
                            ),
                    )
                    .child(
                        div()
                            .id("tabs-scroll-strip")
                            .flex()
                            .items_end()
                            .min_w_0()
                            .overflow_x_scroll()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .children((0..queues.len()).map(|idx| {
                        let tab = &queues[idx];
                        let is_active = tab.id == active_qid && !self.settings_open;
                        let next_is_active = queues
                            .get(idx + 1)
                            .map(|next| next.id == active_qid && !self.settings_open)
                            .unwrap_or(false);
                        let count = summaries
                            .get(&tab.id)
                            .map(|s| s.total_count)
                            .unwrap_or(0);
                        let qid_select = tab.id.clone();
                        let qid_close = tab.id.clone();
                        let tab_name = tab.name.clone();
                        let mode_icon = mode_icon_name(tab.tab_type);
                        let live_pct = self
                            .active_progress
                            .as_ref()
                            .filter(|p| p.queue_id == tab.id)
                            .and_then(|p| {
                                p.duration_secs
                                    .filter(|d| *d > 0.0)
                                    .map(|d| ((p.out_time_secs / d) * 100.0).clamp(0.0, 100.0))
                            });

                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .child(
                        div()
                            .id(SharedString::from(format!("tab-{}", tab.id)))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.0))
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded_t(px(10.0))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .bg(if is_active {
                                Palette::active_tab_bg()
                            } else {
                                rgba(0x00000000)
                            })
                            .when(is_active && Palette::is_translucent(), |el| {
                                el.border_t_1()
                                    .border_l_1()
                                    .border_r_1()
                                    .border_color(Palette::border())
                            })
                            .text_color(if is_active {
                                Palette::text()
                            } else {
                                Palette::muted()
                            })
                            .when(!is_active, |el| {
                                el.hover(|s| s.bg(Palette::tab_hover()).text_color(Palette::text()))
                            })
                            .text_size(px(12.5))
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .on_mouse_down(MouseButton::Left, {
                                let qid_dbl = tab.id.clone();
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    if ev.click_count >= 2 {
                                        if let Some(ref mut meta) = this.meta {
                                            meta.active_queue_id = qid_dbl.clone();
                                        }
                                        let _ = this.backend.select_queue_tab(&qid_dbl);
                                        this.open_rename_active_tab(window, cx);
                                    }
                                })
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // Save outgoing tab's selection before switching tabs.
                                this.persist_selected_ids();
                                // Instant in-memory switch: update active_queue_id locally, persist in DB,
                                // and hit `tab_rows_cache` directly (zero SQLite query on cache hit!).
                                if let Some(ref mut meta) = this.meta {
                                    meta.active_queue_id = qid_select.clone();
                                }
                                let _ = this.backend.select_queue_tab(&qid_select);
                                this.settings_open = false;
                                this.library_view_active = false;
                                this.selected_job_id = None;
                                this.selected_job_index = None;
                                this.detail_job_id = None;
                                this.detail_job_record = None;
                                this.preflight_report = None;
                                this.selected_ids = this.backend.load_checked_jobs(&qid_select);
                                this.forward_menu_open = false;
                                this.enc_actions_menu_open = false;
                                if let Some(next_tab) = this.active_tab().cloned() {
                                    let tmpl = next_tab.output_config.path_template.unwrap_or_default();
                                    let rxf = next_tab.output_config.regex_find.unwrap_or_default();
                                    let rxr = next_tab.output_config.regex_replace.unwrap_or_default();
                                    this.output_tmpl_input.update(cx, |s, cx| s.set_value(tmpl, window, cx));
                                    this.regex_find_input.update(cx, |s, cx| s.set_value(rxf, window, cx));
                                    this.regex_replace_input.update(cx, |s, cx| s.set_value(rxr, window, cx));
                                }
                                this.refresh_organize_overview(&qid_select);
                                this.ensure_tab_rows_loaded(&qid_select, false, cx);
                            }))
                            .child(lucide_icon(
                                mode_icon,
                                13.0,
                                if is_active {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .child(tab_name)
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(if live_pct.is_some() {
                                        Palette::accent_soft()
                                    } else if is_active {
                                        Palette::surface_elevated()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if live_pct.is_some() {
                                        Palette::accent_text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(match live_pct {
                                        Some(pct) => format!("{}%", pct.round() as u32),
                                        None => format_compact_count(count),
                                    }),
                            )
                            .when(tab_count > 1, |el| {
                                el.child(
                                    div()
                                        .id(SharedString::from(format!("close-{}", tab.id)))
                                        .p(px(2.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Palette::surface_elevated()))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.persist_selected_ids();
                                            if let Err(err) =
                                                this.backend.delete_queue_tab(&qid_close)
                                            {
                                                this.set_error(err);
                                            } else {
                                                // Evict closed tab from RAM cache immediately
                                                this.tab_rows_cache.remove(&qid_close);
                                                this.status_message = None;
                                                this.status_is_error = false;
                                            }
                                            this.reload_meta_only(cx);
                                            let next_qid = this.active_queue_id();
                                            if !next_qid.is_empty() {
                                                this.selected_job_id = None;
                                                this.selected_job_index = None;
                                                this.selected_ids =
                                                    this.backend.load_checked_jobs(&next_qid);
                                                this.ensure_tab_rows_loaded(&next_qid, false, cx);
                                            } else {
                                                this.selected_ids.clear();
                                            }
                                        }))
                                         .child(lucide_icon(IconName::X, 11.0, Palette::muted())),
                                 )
                             })
                            )
                            .when(!is_active && !next_is_active, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .w(px(1.0))
                                        .h(px(18.0))
                                        .bg(Palette::border()),
                                )
                            })
                    }))
                    )
                    .child(
                        div()
                            .id("btn-new-tab")
                            .flex_shrink_0()
                            .mb(px(4.0))
                            .ml(px(4.0))
                            .w(px(26.0))
                            .h(px(26.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.persist_selected_ids();
                                this.settings_open = false;
                                match this.backend.create_queue_tab(None, Some(TabType::Encode)) {
                                    Ok(new_tab) => {
                                        this.tab_rows_cache
                                            .insert(new_tab.id.clone(), Arc::new(Vec::new()));
                                    }
                                    Err(err) => {
                                        this.set_error(err);
                                    }
                                }
                                this.selected_ids.clear();
                                this.reload_meta_only(cx);
                            }))
                            .child(lucide_icon(IconName::Plus, 14.0, Palette::muted())),
                    ),
            )
            .when(!self.ui_settings.show_status_bar, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.0))
                        .pb(px(5.0))
                        .pl(px(8.0))
                        .child(
                            div()
                                .id("btn-open-settings-tab-top")
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(if self.settings_open {
                                    Palette::seg_active()
                                } else {
                                    Palette::surface_elevated()
                                })
                                .border_1()
                                .border_color(Palette::border())
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_open = !this.settings_open;
                                    cx.notify();
                                }))
                                .child(lucide_icon(
                                    IconName::Settings,
                                    13.5,
                                    if self.settings_open {
                                        Palette::accent_text()
                                    } else {
                                        Palette::muted()
                                    },
                                )),
                        ),
                )
            })
    }

    fn render_action_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let active_mode = active_tab
            .as_ref()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);
        let is_running = active_tab.as_ref().map(|t| t.is_running).unwrap_or(false);
        let ready_count = self.cached_ready_count;
        let sel_count = self.selected_ids.len();

        let modes = [
            (TabType::Explore, "Explore", IconName::Search),
            (TabType::Encode, "Transcode", IconName::Zap),
            (TabType::Organize, "Organize", IconName::FolderOpen),
            (TabType::Repair, "Repair", IconName::Wrench),
        ];

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(44.0))
            .px(px(14.0))
            .bg(Palette::surface())
            .border_b_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .p(px(3.0))
                            .rounded(px(8.0))
                            .bg(Palette::seg_track())
                            .border_1()
                            .border_color(Palette::border())
                            .children(modes.into_iter().map(|(mode, label, icon)| {
                                let is_current = mode == active_mode;
                                let qid = active_tab.as_ref().map(|t| t.id.clone());
                                div()
                                    .id(SharedString::from(format!("mode-{label}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if is_current {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .bg(if is_current {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if is_current {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(!is_current, |el| {
                                        el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(ref id) = qid {
                                            let _ = this.backend.set_queue_tab_type(id, mode);
                                            if mode == TabType::Explore
                                                && this.sort_by == SortBy::Order
                                            {
                                                this.sort_by = SortBy::SizeDesc;
                                            }
                                            this.reload_meta_only(cx);
                                        }
                                    }))
                                    .child(lucide_icon(
                                        icon,
                                        13.0,
                                        if is_current {
                                            mode_accent_color(mode)
                                        } else {
                                            Palette::muted()
                                        },
                                    ))
                                    .child(label)
                            })),
                    )
                    .child(div().w(px(1.0)).h(px(20.0)).bg(Palette::border()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(Palette::border())
                            .bg(Palette::surface_elevated())
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("btn-add-files")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .cursor_pointer()
                                    .border_r_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .hover(|s| s.bg(Palette::seg_active()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_add_files(cx);
                                    }))
                                    .child(lucide_icon(IconName::Plus, 13.0, Palette::text()))
                                    .child("Files"),
                            )
                            .child(
                                div()
                                    .id("btn-add-folder")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .hover(|s| s.bg(Palette::seg_active()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_add_folder(cx);
                                    }))
                                    .child(lucide_icon(
                                        IconName::FolderOpen,
                                        13.0,
                                        Palette::text(),
                                    ))
                                    .child("Folder"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("btn-forward-tab")
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .h(px(28.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(if sel_count > 0 {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .text_xs()
                            .text_color(if sel_count > 0 {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.selected_ids.is_empty() {
                                    this.forward_menu_open = !this.forward_menu_open;
                                    cx.notify();
                                }
                            }))
                            .child(lucide_icon(
                                IconName::Send,
                                14.5,
                                if sel_count > 0 {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .when(sel_count > 0, |el| el.child(format!("{sel_count}"))),
                    )
                    .child(
                        div()
                            .id("btn-open-library")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(if self.library_view_active {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.library_view_active = !this.library_view_active;
                                if this.library_view_active {
                                    this.stats_view_active = false;
                                    this.queue_view_active = false;
                                    this.refresh_library_data(cx);
                                }
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                IconName::Database,
                                14.0,
                                if self.library_view_active {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-open-tasks")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(if self.tasks_modal_open {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tasks_modal_open = !this.tasks_modal_open;
                                if this.tasks_modal_open {
                                    this.refresh_tasks_and_cache(cx);
                                }
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                IconName::ListTodo,
                                14.0,
                                if self.tasks_modal_open {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-view-encode-stats")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(if self.stats_view_active {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stats_view_active = !this.stats_view_active;
                                if this.stats_view_active {
                                    this.queue_view_active = false;
                                }
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                IconName::ChartColumn,
                                14.5,
                                if self.stats_view_active {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            )),
                    )
                    .when(is_running, |el| {
                        let qid_pause = active_tab.as_ref().map(|t| t.id.clone());
                        el.child(
                            div()
                                .id("btn-pause-after")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(Palette::warn_soft())
                                .border_1()
                                .border_color(Palette::warn())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::warn())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(ref id) = qid_pause {
                                        let _ = this.backend.pause_after_current(id);
                                        this.reload_meta_only(cx);
                                    }
                                }))
                                .child(lucide_icon(IconName::Pause, 12.5, Palette::warn()))
                                .child("Pause after current"),
                        )
                        .child(
                            div()
                                .id("btn-cancel-file")
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .border_1()
                                .border_color(Palette::danger())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::danger())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let _ = this.backend.cancel_current_file();
                                    this.reload_meta_only(cx);
                                }))
                                .child(lucide_icon(IconName::X, 12.5, Palette::danger()))
                                .child("Cancel file"),
                        )
                    })
                    .when(active_mode == TabType::Encode, |el| {
                        let qid_start = active_tab.as_ref().map(|t| t.id.clone());
                        let queued_total = self
                            .active_rows()
                            .map(|rows| rows.iter().filter(|j| !matches!(j.status, JobStatus::Listed)).count())
                            .unwrap_or(ready_count);
                        let queue_badge_count = if ready_count > 0 { ready_count } else { queued_total };
                        el.child(
                            div()
                                .id("btn-view-encode-queue")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(if self.queue_view_active {
                                    Palette::accent_soft()
                                } else {
                                    Palette::surface_elevated()
                                })
                                .border_1()
                                .border_color(if self.queue_view_active {
                                    Palette::accent_border()
                                } else {
                                    Palette::border()
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if self.queue_view_active {
                                    Palette::accent_text()
                                } else {
                                    Palette::text()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.queue_view_active = !this.queue_view_active;
                                    if this.queue_view_active {
                                        this.stats_view_active = false;
                                    }
                                    cx.notify();
                                }))
                                .child(if self.queue_view_active {
                                    "← Video List".to_string()
                                } else {
                                    format!("Queue ({queue_badge_count})")
                                }),
                        )
                        .when(
                            !is_running
                                && !self.queue_view_active
                                && !self.stats_view_active
                                && (sel_count > 0 || !self.has_paused_waiting_jobs()),
                            |el| {
                                el.child(
                                    div()
                                        .id("btn-start-queue")
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .px(px(12.0))
                                        .py(px(5.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_fg())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(ref id) = qid_start {
                                                let sel: Vec<String> = this.selected_ids.iter().cloned().collect();
                                                if sel.is_empty() {
                                                    this.run_start_queue_with_consent(id, None, cx);
                                                } else {
                                                    this.run_enqueue_with_consent(id, &sel, None, cx);
                                                }
                                            }
                                        }))
                                        .child(if sel_count > 0 {
                                            format!("Start ({sel_count})")
                                        } else {
                                            "Start".to_string()
                                        }),
                                )
                            },
                        )
                    })
                    .child(
                        div()
                            .id("btn-toggle-sidebar")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(rgba(0x00000000))
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_open = !this.sidebar_open;
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                IconName::PanelRight,
                                14.5,
                                if self.sidebar_open {
                                    Palette::text()
                                } else {
                                    Palette::muted()
                                },
                            )),
                    ),
            )
    }

    fn render_lineage_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab();
        let qid_for_rescan = active_tab.map(|t| t.id.clone()).unwrap_or_default();
        let qid_for_expand = qid_for_rescan.clone();
        let qid_for_pill = qid_for_rescan.clone();
        let meta_info = self
            .meta
            .as_ref()
            .and_then(|s| active_tab.and_then(|t| s.tab_meta.get(&t.id)));
        let sources: Vec<crate::models::TabSourceSummary> = self
            .meta
            .as_ref()
            .and_then(|s| active_tab.and_then(|t| s.tab_job_summaries.get(&t.id)))
            .map(|sum| sum.sources.clone())
            .unwrap_or_default();
        let is_expanded = !qid_for_rescan.is_empty()
            && self.lineage_expanded_tabs.contains(&qid_for_rescan);
        let source_count = sources.len();
        let source_label = meta_info
            .and_then(|m| m.resource_source.clone())
            .or_else(|| sources.first().map(|s| s.path.clone()))
            .unwrap_or_else(|| "No folder attached".to_string());
        let forwarded_from = meta_info.and_then(|m| m.forwarded_from.clone());
        let count_summary = if self.loading_tab_id.is_some() {
            "Loading…".to_string()
        } else if source_count > 1 {
            format!(
                "{source_count} sources · {}",
                format_bytes(self.cached_total_bytes),
            )
        } else {
            format_bytes(self.cached_total_bytes)
        };

        div()
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .text_xs()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(30.0))
                    .gap(px(8.0))
                    .px(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_1()
                            .min_w_0()
                            .when(source_count > 0, |el| {
                                let qid_btn = qid_for_expand.clone();
                                el.child(
                                    div()
                                        .id("btn-lineage-expand")
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Palette::surface_elevated()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.lineage_expanded_tabs.remove(&qid_btn) {
                                                this.lineage_expanded_tabs.insert(qid_btn.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            if is_expanded {
                                                IconName::ChevronDown
                                            } else {
                                                IconName::ChevronRight
                                            },
                                            12.0,
                                            Palette::muted(),
                                        )),
                                )
                            })
                            .when(!is_expanded, |el| {
                                el.child(lucide_icon(IconName::FolderOpen, 13.0, Palette::muted()))
                            })
                            .when_some(forwarded_from.clone(), |el2, from| {
                                el2.child(
                                    div()
                                        .px(px(5.0))
                                        .py(px(0.5))
                                        .rounded(px(4.0))
                                        .bg(Palette::accent_soft())
                                        .text_color(Palette::accent_text())
                                        .child(format!("← Forwarded from {from}")),
                                )
                            })
                            .when(!is_expanded, |el| {
                                el.child(
                                    div()
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(source_label),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("btn-lineage-summary")
                                    .cursor_pointer()
                                    .text_color(Palette::muted())
                                    .hover(|s| s.text_color(Palette::text()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if source_count > 0 {
                                            if !this.lineage_expanded_tabs.remove(&qid_for_pill) {
                                                this.lineage_expanded_tabs.insert(qid_for_pill.clone());
                                            }
                                            cx.notify();
                                        }
                                    }))
                                    .child(count_summary),
                            )
                            .child(
                                div()
                                    .id("btn-delta-rescan")
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(if self.is_rescanning {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .text_color(if self.is_rescanning {
                                Palette::accent_text()
                            } else {
                                Palette::text()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_delta_rescan(qid_for_rescan.clone(), None, cx);
                            }))
                            .child(lucide_icon(
                                IconName::RotateCcw,
                                12.0,
                                if self.is_rescanning {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .child(if self.is_rescanning {
                                "Rescanning…"
                            } else if source_count > 1 {
                                "Rescan All"
                            } else {
                                "Rescan"
                            }),
                    ),
                ),
            )
            .when(is_expanded && !sources.is_empty(), |el| {
                let qid_drawer = active_tab.map(|t| t.id.clone()).unwrap_or_default();
                let is_rescanning = self.is_rescanning;
                el.child(
                    div()
                        .id("lineage-sources-drawer")
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .border_t_1()
                        .border_color(Palette::border())
                        .children(sources.iter().enumerate().map(|(idx, src)| {
                            let is_folder = src.kind == "folder";
                            let src_path = src.path.clone();
                            let qid_row = qid_drawer.clone();
                            div()
                                .id(SharedString::from(format!("lineage-src-{idx}")))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(5.0))
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(lucide_icon(
                                            if is_folder {
                                                IconName::FolderOpen
                                            } else {
                                                IconName::Film
                                            },
                                            12.0,
                                            Palette::muted(),
                                        ))
                                        .child(
                                            div()
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(src.path.clone()),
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
                                                .child(format!(
                                                    "{} {} · {}",
                                                    format_thousands(src.count),
                                                    if src.count == 1 { "item" } else { "items" },
                                                    format_bytes(src.bytes)
                                                )),
                                        )
                                        .when(is_folder, |b| {
                                            b.child(
                                                div()
                                                    .id(SharedString::from(format!("lineage-src-rescan-{idx}")))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .w(px(20.0))
                                                    .h(px(20.0))
                                                    .rounded(px(4.0))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(Palette::surface_elevated()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.start_delta_rescan(
                                                            qid_row.clone(),
                                                            Some(src_path.clone()),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::RotateCcw,
                                                        11.5,
                                                        if is_rescanning {
                                                            Palette::accent_text()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    )),
                                            )
                                        }),
                                )
                        })),
                )
            })
    }

    fn start_delta_rescan(
        &mut self,
        qid: String,
        target_source: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.is_rescanning || qid.is_empty() {
            return;
        }
        self.is_rescanning = true;
        self.status_message = Some(match target_source.as_deref() {
            Some(p) => format!("Rescanning {p}…"),
            None => "Running incremental delta rescan…".to_string(),
        });
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let qid_bg = qid.clone();
            let src_bg = target_source.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let report = backend.delta_rescan_tab_source(&qid_bg, src_bg.as_deref())?;
                    let meta = backend.ui_meta_snapshot()?;
                    let rows = backend.load_tab_rows(&qid_bg)?;
                    Ok::<_, String>((report, meta, rows))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.is_rescanning = false;
                match res {
                    Ok((report, meta, rows)) => {
                        app.active_progress = meta.active_progress.clone();
                        app.meta = Some(meta);
                        app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                        app.last_from_cache = false;
                        app.rebuild_filtered_cache();
                        let mode_tag = if report.is_mock {
                            "Mock delta"
                        } else {
                            "Delta rescan"
                        };
                        app.status_message = Some(format!(
                            "{mode_tag} in {:.1} ms · +{} new, {} modified, {} removed · {} unchanged skipped ({} ffprobe calls, {}/{} dirs unchanged).",
                            report.elapsed_ms,
                            report.added,
                            report.modified,
                            report.removed,
                            format_thousands(report.unchanged_files),
                            report.probed_files,
                            report.unchanged_dirs,
                            report.scanned_dirs
                        ));
                    }
                    Err(err) => {
                        app.status_message = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_transcode_controls_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_filters = self.active_filter_count();
        let sel_count = self.selected_ids.len();
        let search_modes = [
            (SearchMode::Name, "Name"),
            (SearchMode::Path, "Path"),
            (SearchMode::Regex, ".*"),
        ];

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(2.0))
                    .py(px(0.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .h(px(CTRL_BAR_HEIGHT))
                                    .pl(px(9.0))
                                    .pr(px(3.0))
                                    .rounded(px(CTRL_BAR_RADIUS))
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(lucide_icon(IconName::Search, 12.5, Palette::muted()))
                                    .child(
                                        div()
                                            .w(px(176.0))
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .child(
                                                Input::new(&self.search_input)
                                                    .with_size(ComponentSize::XSmall)
                                                    .appearance(false)
                                                    .h_full()
                                                    .w_full()
                                                    .px_0()
                                                    .py_0()
                                                    .bg(rgba(0x00000000))
                                                    .border_0(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.0))
                                            .children(search_modes.into_iter().map(|(m, lbl)| {
                                                let on = self.search_mode == m;
                                                div()
                                                    .id(SharedString::from(format!("sm-{lbl}")))
                                                    .flex()
                                                    .items_center()
                                                    .h(px(CTRL_BAR_INNER_HEIGHT))
                                                    .px(px(6.0))
                                                    .rounded(px(CTRL_BAR_INNER_RADIUS))
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if on {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if on {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.search_mode = m;
                                                        this.persist_ui_filters();
                                                        this.rebuild_filtered_cache();
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            })),
                                    ),
                            )
                            .child(
                                toolbar_control_btn(
                                    "btn-more-filters",
                                    self.filters_drawer_open || active_filters > 0,
                                )
                                .gap(px(5.0))
                                .px(px(9.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filters_drawer_open = !this.filters_drawer_open;
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::SlidersHorizontal,
                                        12.5,
                                        if self.filters_drawer_open || active_filters > 0 {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        },
                                    ))
                                    .child(if active_filters > 0 {
                                        format!("Filters ({active_filters})")
                                    } else {
                                        "Filters".to_string()
                                    })
                                    .child(lucide_icon(
                                        if self.filters_drawer_open {
                                            IconName::ChevronUp
                                        } else {
                                            IconName::ChevronDown
                                        },
                                        12.0,
                                        Palette::muted(),
                                    )),
                            )
                            .when(self.codec_filter != CodecFilter::All, |el| {
                                el.child(
                                    div()
                                        .id("chip-clr-codec")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.codec_filter = CodecFilter::All;
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(format!("Codec: {:?}", self.codec_filter))
                                        .child(lucide_icon(
                                            IconName::X,
                                            10.5,
                                            Palette::accent_text(),
                                        )),
                                )
                            })
                            .when(self.size_min_mb > 0.0, |el| {
                                let op = if self.size_lt { "<" } else { "≥" };
                                let lbl = if self.size_min_mb >= 1024.0 {
                                    format!("Size: {op} {:.2} GB", self.size_min_mb / 1024.0)
                                } else {
                                    format!("Size: {op} {:.0} MB", self.size_min_mb)
                                };
                                el.child(
                                    div()
                                        .id("chip-clr-size")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.size_min_mb = 0.0;
                                            this.size_input_text.clear();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                        .child(lucide_icon(IconName::X, 10.5, Palette::accent_text())),
                                )
                            })
                            .when(self.bitrate_mbps > 0.0, |el| {
                                let op = if self.bitrate_lt { "<" } else { "≥" };
                                el.child(
                                    div()
                                        .id("chip-clr-br-num")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.bitrate_mbps = 0.0;
                                            this.bitrate_input_text.clear();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(format!("Bitrate: {op} {:.1} Mbps", self.bitrate_mbps))
                                        .child(lucide_icon(IconName::X, 10.5, Palette::accent_text())),
                                )
                            })
                            .when(self.res_height > 0, |el| {
                                let op = if self.res_lt { "<" } else { "≥" };
                                el.child(
                                    div()
                                        .id("chip-clr-res")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.res_height = 0;
                                            this.res_input_text.clear();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(format!("Res: {op} {}p", self.res_height))
                                        .child(lucide_icon(IconName::X, 10.5, Palette::accent_text())),
                                )
                            })
                            .when(self.dur_secs > 0, |el| {
                                let op = if self.dur_lt { "<" } else { "≥" };
                                let lbl = if self.dur_secs >= 3600 && self.dur_secs % 60 == 0 {
                                    format!("Dur: {op} {:.1}h", self.dur_secs as f64 / 3600.0)
                                } else if self.dur_secs >= 60 {
                                    format!("Dur: {op} {:.1}m", self.dur_secs as f64 / 60.0)
                                } else {
                                    format!("Dur: {op} {}s", self.dur_secs)
                                };
                                el.child(
                                    div()
                                        .id("chip-clr-dur")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.dur_secs = 0;
                                            this.dur_input_text.clear();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                        .child(lucide_icon(IconName::X, 10.5, Palette::accent_text())),
                                )
                            })
                            .children(self.text_rules.iter().map(|rule| {
                                let rid = rule.id;
                                let is_exc = rule.action == TextRuleAction::Exclude;
                                let has_err = self.text_rule_errors.contains_key(&rid);
                                let scope_lbl = match rule.target {
                                    TextRuleTarget::Path => "Path",
                                    TextRuleTarget::Name => "Name",
                                    TextRuleTarget::Any => "Text",
                                };
                                let prefix = if is_exc { "Exclude" } else { "Include" };
                                let val_txt = if rule.mode == TextRuleMode::Regex {
                                    format!("/{}/", rule.value)
                                } else {
                                    format!("\"{}\"", rule.value)
                                };
                                let chip_lbl = if has_err {
                                    format!("{prefix} {scope_lbl}: {val_txt} (invalid regex)")
                                } else {
                                    format!("{prefix} {scope_lbl}: {val_txt}")
                                };
                                let fg = if has_err || is_exc {
                                    Palette::danger()
                                } else {
                                    Palette::accent_text()
                                };
                                let bg = if has_err || is_exc {
                                    Palette::danger_soft()
                                } else {
                                    Palette::accent_soft()
                                };
                                div()
                                    .id(SharedString::from(format!("chip-clr-tr-{rid}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .bg(bg)
                                    .text_xs()
                                    .text_color(fg)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.text_rules.retain(|r| r.id != rid);
                                        this.persist_ui_filters();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(chip_lbl)
                                    .child(lucide_icon(IconName::X, 10.5, fg))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                toolbar_seg_group()
                                    .child(
                                        div()
                                            .id("enc-view-list")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(CTRL_BAR_INNER_HEIGHT))
                                            .px(px(7.0))
                                            .rounded(px(CTRL_BAR_INNER_RADIUS))
                                            .cursor_pointer()
                                            .bg(if self.view_display_mode == ViewDisplayMode::List {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .when(self.view_display_mode != ViewDisplayMode::List, |el| {
                                                el.hover(|s| s.bg(Palette::hover_bg()))
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.view_display_mode = ViewDisplayMode::List;
                                                this.ensure_posters_warmed_for_active_tab(cx);
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(
                                                IconName::List,
                                                13.0,
                                                if self.view_display_mode == ViewDisplayMode::List {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("enc-view-gallery")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(CTRL_BAR_INNER_HEIGHT))
                                            .px(px(7.0))
                                            .rounded(px(CTRL_BAR_INNER_RADIUS))
                                            .cursor_pointer()
                                            .bg(if self.view_display_mode == ViewDisplayMode::Gallery {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .when(self.view_display_mode != ViewDisplayMode::Gallery, |el| {
                                                el.hover(|s| s.bg(Palette::hover_bg()))
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.view_display_mode = ViewDisplayMode::Gallery;
                                                this.ensure_posters_warmed_for_active_tab(cx);
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(
                                                IconName::LayoutGrid,
                                                13.0,
                                                if self.view_display_mode == ViewDisplayMode::Gallery {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )),
                                    ),
                            )
                            .when(self.view_display_mode == ViewDisplayMode::List, |el| {
                                el.child(
                                    toolbar_control_btn("enc-toggle-preview", self.show_preview_col)
                                        .w(px(CTRL_BAR_HEIGHT))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.show_preview_col = !this.show_preview_col;
                                            if this.show_preview_col {
                                                this.ensure_posters_warmed_for_active_tab(cx);
                                            }
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::Image,
                                            13.0,
                                            if self.show_preview_col {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            },
                                        )),
                                )
                            })
                            .when(self.view_display_mode == ViewDisplayMode::Gallery, |el| {
                                el.child(self.render_metric_bar_dropdown("enc", cx))
                            })
                            .when(sel_count > 0, |el| {
                                el.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .bg(Palette::accent_soft())
                                        .text_xs()
                                        .text_color(Palette::accent_text())
                                        .child(format!("{sel_count} selected")),
                                )
                            })
                            .child(
                                toolbar_control_btn("btn-enc-actions-menu", self.enc_actions_menu_open)
                                    .gap(px(4.0))
                                    .px(px(9.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.enc_actions_menu_open = !this.enc_actions_menu_open;
                                        cx.notify();
                                    }))
                                    .child("Actions")
                                    .child(lucide_icon(
                                        if self.enc_actions_menu_open {
                                            IconName::ChevronUp
                                        } else {
                                            IconName::ChevronDown
                                        },
                                        12.0,
                                        Palette::muted(),
                                    )),
                            ),
                    ),
            )
            .when(self.enc_actions_menu_open, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(9.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border_strong())
                        .child(
                            div()
                                .id("btn-sel-non-modern")
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::text())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(rows) = this.active_rows().cloned() {
                                        for &ix in &this.cached_filtered_indices {
                                            if let Some(j) = rows.get(ix) {
                                                let c = j.video_codec.as_str();
                                                if c != "HEVC" && c != "H265" && c != "AV1" {
                                                    this.selected_ids.insert(j.id.clone());
                                                }
                                            }
                                        }
                                    }
                                    this.persist_selected_ids();
                                    this.enc_actions_menu_open = false;
                                    cx.notify();
                                }))
                                .child("Select Non-HEVC/AV1"),
                        )
                        .when(sel_count > 0, |el| {
                            el.child(
                                div()
                                    .id("btn-desel-all")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected_ids.clear();
                                        this.persist_selected_ids();
                                        this.forward_menu_open = false;
                                        this.enc_actions_menu_open = false;
                                        cx.notify();
                                    }))
                                    .child("Clear Selection"),
                            )
                        })
                        .when(self.cached_modern_count > 0, |el| {
                            el.child(
                                div()
                                    .id("btn-triage-skip-hevc")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::warn_soft())
                                    .border_1()
                                    .border_color(Palette::warn())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::warn())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.codec_filter = CodecFilter::NonModern;
                                        this.enc_actions_menu_open = false;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(format!(
                                        "Remove {} HEVC/AV1",
                                        format_thousands(self.cached_modern_count)
                                    )),
                            )
                        })
                        .when(self.sort_by != SortBy::Order, |el| {
                            el.child(
                                div()
                                    .id("btn-reset-col-sort")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sort_by = SortBy::Order;
                                        this.enc_actions_menu_open = false;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::RotateCcw,
                                        11.5,
                                        Palette::muted(),
                                    ))
                                    .child("Reset Sort"),
                            )
                        })
                        .child(
                            div()
                                .id("btn-reload-ffprobe-tab")
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::text())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.reloading_ffprobe_tab {
                                        return;
                                    }
                                    let qid = this.active_queue_id();
                                    if qid.is_empty() {
                                        return;
                                    }
                                    this.enc_actions_menu_open = false;
                                    this.reloading_ffprobe_tab = true;
                                    this.status_message =
                                        Some("Reloading ffprobe metadata for tab…".to_string());
                                    cx.notify();
                                    let backend = this.backend.clone();
                                    cx.spawn(async move |this, cx| {
                                        let qid_bg = qid.clone();
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                let counts = backend.reload_ffprobe_for_tab(&qid_bg)?;
                                                let meta = backend.ui_meta_snapshot()?;
                                                let rows = backend.load_tab_rows(&qid_bg)?;
                                                Ok::<_, String>((counts, meta, rows))
                                            })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            app.reloading_ffprobe_tab = false;
                                            match res {
                                                Ok(((ok, fail), meta, rows)) => {
                                                    app.active_progress = meta.active_progress.clone();
                                                    app.meta = Some(meta);
                                                    app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                                                    app.last_from_cache = false;
                                                    app.rebuild_filtered_cache();
                                                    app.status_message = Some(format!(
                                                        "Reloaded ffprobe metadata: {} updated{}.",
                                                        format_thousands(ok),
                                                        if fail > 0 { format!(", {fail} failed") } else { String::new() }
                                                    ));
                                                }
                                                Err(err) => app.status_message = Some(err),
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }))
                                    .child(lucide_icon(IconName::RotateCcw, 11.5, Palette::accent_text()))
                                    .child(if self.reloading_ffprobe_tab {
                                        "Reloading ffprobe…"
                                    } else {
                                        "Reload ffprobe data"
                                    }),
                        )
                        .child(
                            div()
                                .id("btn-retry-failed-tab")
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::text())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let ids: Vec<String> = this
                                        .active_rows()
                                        .map(|rows| {
                                            rows.iter()
                                                .filter(|j| matches!(j.status, JobStatus::Failed | JobStatus::Interrupted | JobStatus::NeedsAttention | JobStatus::Canceled))
                                                .map(|j| j.id.clone())
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    this.enc_actions_menu_open = false;
                                    if ids.is_empty() {
                                        this.set_status("No failed/attention jobs to retry in this tab.");
                                    } else {
                                        match this.backend.retry_jobs(&ids) {
                                            Ok(n) => {
                                                this.set_status(format!("Retried {n} job(s)."));
                                                this.reload_meta_only(cx);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(lucide_icon(IconName::RefreshCw, 11.5, Palette::accent_text()))
                                .child("Retry Failed"),
                        )
                        .when(sel_count > 0, |el| {
                            el.child(
                                div()
                                    .id("btn-dequeue-sel")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ids: Vec<String> = this.selected_ids.iter().cloned().collect();
                                        this.enc_actions_menu_open = false;
                                        match this.backend.dequeue_jobs(&ids) {
                                            Ok(n) => {
                                                this.set_status(format!("Moved {n} job(s) back to Listed."));
                                                let qid = this.active_queue_id();
                                                this.reload_meta_only(cx);
                                                this.ensure_tab_rows_loaded(&qid, true, cx);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Dequeue Checked"),
                            )
                            .child(
                                div()
                                    .id("btn-review-outputs")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::accent_soft())
                                    .border_1()
                                    .border_color(Palette::accent_border())
                                    .text_xs()
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.enc_actions_menu_open = false;
                                        let ids: Vec<String> = this.selected_ids.iter().cloned().collect();
                                        this.open_batch_resolve_modal(ids, cx);
                                        cx.notify();
                                    }))
                                    .child("Review / Publish Outputs…"),
                            )
                            .child(
                                div()
                                    .id("btn-remove-pending-sel")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::danger_soft())
                                    .border_1()
                                    .border_color(Palette::danger())
                                    .text_xs()
                                    .text_color(Palette::danger())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ids: Vec<String> = this.selected_ids.iter().cloned().collect();
                                        this.enc_actions_menu_open = false;
                                        match this.backend.remove_pending_jobs(&ids) {
                                            Ok(n) => {
                                                for id in &ids {
                                                    this.selected_ids.remove(id);
                                                }
                                                this.persist_selected_ids();
                                                this.set_status(format!("Removed {n} item(s) from tab."));
                                                let qid = this.active_queue_id();
                                                this.reload_meta_only(cx);
                                                this.ensure_tab_rows_loaded(&qid, true, cx);
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Remove Checked"),
                            )
                        }),
                )
            })
            .when(self.filters_drawer_open, |el| {
                el.child(self.render_filters_drawer(cx))
            })
    }

    fn render_filters_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (cc_h264, cc_av1, cc_hevc, cc_prores) = self.cached_codec_counts;
        let (st_listed, st_sel, st_ready, st_done, st_attn, st_fail) = self.cached_status_counts;
        let match_count = self.cached_filtered_indices.len();
        let match_bytes = self.cached_total_bytes;

        let best_savings_on = self.codec_filter == CodecFilter::NonModern
            && self.selected_codecs.is_empty()
            && !self.size_lt
            && (self.size_min_mb - 1024.0).abs() < 0.01;
        let excl_modern_on =
            self.codec_filter == CodecFilter::NonModern && self.selected_codecs.is_empty();
        let br20_on = !self.bitrate_lt && (self.bitrate_mbps - 20.0).abs() < 0.01;
        let modern_only_on =
            self.codec_filter == CodecFilter::ModernOnly && self.selected_codecs.is_empty();

        let codec_chips = [
            ("H.264", cc_h264),
            ("AV1", cc_av1),
            ("HEVC", cc_hevc),
            ("ProRes", cc_prores),
        ];
        let status_pills = [
            ("all", "All", self.cached_active_count),
            ("listed", "Ready", st_listed),
            ("selected", "Selected", st_sel),
            ("ready", "In Queue", st_ready),
            ("completed", "Completed", st_done),
            ("needs_attention", "Needs Attention", st_attn),
            ("failed", "Failed / Interrupted", st_fail),
        ];
        let size_presets: [(f64, &str, bool, &str); 5] = [
            (0.0, "Any", true, ""),
            (500.0, "500 MB", false, "500"),
            (1024.0, "1 GB", true, "1"),
            (2560.0, "2.5 GB", true, "2.5"),
            (5120.0, "5 GB", true, "5"),
        ];
        let br_presets: [(f64, &str, &str); 4] = [
            (0.0, "Any", ""),
            (10.0, "10M", "10"),
            (20.0, "20M", "20"),
            (40.0, "40M", "40"),
        ];
        let res_presets: [(u32, &str); 4] = [(0, "Any"), (720, "720p"), (1080, "1080p"), (2160, "4K")];
        let dur_presets: [(u32, &str); 5] = [
            (0, "Any"),
            (60, "1m"),
            (300, "5m"),
            (900, "15m"),
            (3600, "1h"),
        ];

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border_strong())
            // Header: Filter & Smart Selection Rules | Clear all ×
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child("Filter & Smart Selection Rules"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("fr-clear-all")
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reset_all_filters();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child("Clear all"),
                            )
                            .child(
                                div()
                                    .id("fr-close")
                                    .cursor_pointer()
                                    .p(px(2.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filters_drawer_open = false;
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(IconName::X, 12.0, Palette::muted())),
                            ),
                    ),
            )
            // Smart Selection Pills Row
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("fr-smart-best")
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded_full()
                            .cursor_pointer()
                            .text_xs()
                            .bg(if best_savings_on {
                                Palette::accent_soft()
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(if best_savings_on {
                                Palette::accent_border()
                            } else {
                                Palette::border()
                            })
                            .text_color(if best_savings_on {
                                Palette::accent_text()
                            } else {
                                Palette::text()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if best_savings_on {
                                    this.reset_all_filters();
                                } else {
                                    this.selected_codecs.clear();
                                    this.codec_filter = CodecFilter::NonModern;
                                    this.size_lt = false;
                                    this.size_min_mb = 1024.0;
                                    this.size_unit_gb = true;
                                    this.size_input_text = "1".to_string();
                                }
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child("Best Savings (≥1 GB)"),
                    )
                    .child(
                        div()
                            .id("fr-smart-nonmod")
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded_full()
                            .cursor_pointer()
                            .text_xs()
                            .bg(if excl_modern_on {
                                Palette::accent_soft()
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(if excl_modern_on {
                                Palette::accent_border()
                            } else {
                                Palette::border()
                            })
                            .text_color(if excl_modern_on {
                                Palette::accent_text()
                            } else {
                                Palette::text()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_codecs.clear();
                                this.codec_filter = if excl_modern_on {
                                    CodecFilter::All
                                } else {
                                    CodecFilter::NonModern
                                };
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child("Exclude HEVC & AV1"),
                    )
                    .child(
                        div()
                            .id("fr-smart-br20")
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded_full()
                            .cursor_pointer()
                            .text_xs()
                            .bg(if br20_on {
                                Palette::accent_soft()
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(if br20_on {
                                Palette::accent_border()
                            } else {
                                Palette::border()
                            })
                            .text_color(if br20_on {
                                Palette::accent_text()
                            } else {
                                Palette::text()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.bitrate_lt = false;
                                this.bitrate_mbps = if br20_on { 0.0 } else { 20.0 };
                                this.bitrate_input_text = if br20_on {
                                    String::new()
                                } else {
                                    "20".to_string()
                                };
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child("Bitrate ≥20 Mbps"),
                    )
                    .child(
                        div()
                            .id("fr-smart-modonly")
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded_full()
                            .cursor_pointer()
                            .text_xs()
                            .bg(if modern_only_on {
                                Palette::warn_soft()
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(if modern_only_on {
                                Palette::warn()
                            } else {
                                Palette::border()
                            })
                            .text_color(Palette::warn())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_codecs.clear();
                                this.codec_filter = if modern_only_on {
                                    CodecFilter::All
                                } else {
                                    CodecFilter::ModernOnly
                                };
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child("HEVC / AV1 Only"),
                    ),
            )
            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
            // Path & Text Rules (ported from Tauri)
            .child({
                let include_count = self
                    .text_rules
                    .iter()
                    .filter(|r| r.action == TextRuleAction::Include)
                    .count();
                let draft_is_exc = self.text_rule_draft_action == TextRuleAction::Exclude;
                let draft_is_regex = self.text_rule_draft_mode == TextRuleMode::Regex;
                let target_lbl = match self.text_rule_draft_target {
                    TextRuleTarget::Any => "Path & Name",
                    TextRuleTarget::Path => "Path",
                    TextRuleTarget::Name => "File Name",
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(IconName::FolderOpen, 12.5, Palette::muted()))
                                    .child("Path & Text Rules"),
                            )
                            .child(if include_count > 1 {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child("Include match:")
                                    .child(
                                        div()
                                            .id("fr-inc-match-all")
                                            .cursor_pointer()
                                            .text_color(if self.text_include_match == TextIncludeMatch::All {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .font_weight(if self.text_include_match == TextIncludeMatch::All {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.text_include_match = TextIncludeMatch::All;
                                                this.persist_ui_filters();
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child("All"),
                                    )
                                    .child("·")
                                    .child(
                                        div()
                                            .id("fr-inc-match-any")
                                            .cursor_pointer()
                                            .text_color(if self.text_include_match == TextIncludeMatch::Any {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .font_weight(if self.text_include_match == TextIncludeMatch::Any {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.text_include_match = TextIncludeMatch::Any;
                                                this.persist_ui_filters();
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child("Any"),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child("Stack multiple include & exclude rules")
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(32.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(Palette::border_strong())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("fr-rule-action")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .min_w(px(82.0))
                                            .h_full()
                                            .px(px(10.0))
                                            .cursor_pointer()
                                            .border_r_1()
                                            .border_color(Palette::border())
                                            .bg(if draft_is_exc {
                                                Palette::danger_soft()
                                            } else {
                                                Palette::ok_soft()
                                            })
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if draft_is_exc {
                                                Palette::danger()
                                            } else {
                                                Palette::ok()
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.text_rule_draft_action = match this.text_rule_draft_action {
                                                    TextRuleAction::Include => TextRuleAction::Exclude,
                                                    TextRuleAction::Exclude => TextRuleAction::Include,
                                                };
                                                this.sync_text_rule_placeholder(window, cx);
                                                cx.notify();
                                            }))
                                            .child(if draft_is_exc { "− Exclude" } else { "+ Include" }),
                                    )
                                    .child(
                                        div()
                                            .id("fr-rule-target")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h_full()
                                            .px(px(10.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_r_1()
                                            .border_color(Palette::border())
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.text_rule_draft_target = match this.text_rule_draft_target {
                                                    TextRuleTarget::Any => TextRuleTarget::Path,
                                                    TextRuleTarget::Path => TextRuleTarget::Name,
                                                    TextRuleTarget::Name => TextRuleTarget::Any,
                                                };
                                                this.sync_text_rule_placeholder(window, cx);
                                                cx.notify();
                                            }))
                                            .child(target_lbl),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .child(
                                                Input::new(&self.text_rule_input)
                                                    .with_size(ComponentSize::XSmall)
                                                    .appearance(false)
                                                    .h_full()
                                                    .w_full()
                                                    .px(px(8.0))
                                                    .py_0()
                                                    .bg(rgba(0x00000000))
                                                    .border_0(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("fr-rule-regex")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .min_w(px(34.0))
                                            .h_full()
                                            .px(px(8.0))
                                            .cursor_pointer()
                                            .border_l_1()
                                            .border_color(Palette::border())
                                            .bg(if draft_is_regex {
                                                Palette::accent_soft()
                                            } else {
                                                Palette::surface_elevated()
                                            })
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if draft_is_regex {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.text_rule_draft_mode = match this.text_rule_draft_mode {
                                                    TextRuleMode::Text => TextRuleMode::Regex,
                                                    TextRuleMode::Regex => TextRuleMode::Text,
                                                };
                                                this.sync_text_rule_placeholder(window, cx);
                                                cx.notify();
                                            }))
                                            .child(".*"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("fr-rule-add")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .h(px(32.0))
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border_strong())
                                    .hover(|s| s.bg(Palette::seg_active()))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_text_filter_rule(window, cx);
                                    }))
                                    .child("Add Rule"),
                            ),
                    )
                    .when(!self.text_rules.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(self.text_rules.iter().map(|rule| {
                                    let rid = rule.id;
                                    let is_exc = rule.action == TextRuleAction::Exclude;
                                    let has_err = self.text_rule_errors.contains_key(&rid);
                                    let scope_txt = match rule.target {
                                        TextRuleTarget::Path => "Path",
                                        TextRuleTarget::Name => "Name",
                                        TextRuleTarget::Any => "Path & Name",
                                    };
                                    let val_txt = if rule.mode == TextRuleMode::Regex {
                                        format!("/{}/", rule.value)
                                    } else {
                                        format!("\"{}\"", rule.value)
                                    };
                                    let val_disp = if has_err {
                                        format!("{val_txt} (invalid)")
                                    } else {
                                        val_txt
                                    };
                                    div()
                                        .id(SharedString::from(format!("fr-rule-pill-{rid}")))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .pl(px(4.0))
                                        .pr(px(6.0))
                                        .py(px(3.0))
                                        .rounded(px(8.0))
                                        .border_1()
                                        .border_color(if has_err || is_exc {
                                            Palette::danger()
                                        } else {
                                            Palette::ok()
                                        })
                                        .bg(if is_exc {
                                            Palette::danger_soft()
                                        } else {
                                            Palette::ok_soft()
                                        })
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("fr-rule-flip-{rid}")))
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(if is_exc {
                                                    Palette::danger_soft()
                                                } else {
                                                    Palette::ok_soft()
                                                })
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if is_exc {
                                                    Palette::danger()
                                                } else {
                                                    Palette::ok()
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(r) = this.text_rules.iter_mut().find(|r| r.id == rid) {
                                                        r.action = match r.action {
                                                            TextRuleAction::Include => TextRuleAction::Exclude,
                                                            TextRuleAction::Exclude => TextRuleAction::Include,
                                                        };
                                                        this.persist_ui_filters();
                                                        this.rebuild_filtered_cache();
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(if is_exc { "− Exclude" } else { "+ Include" }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .child(scope_txt),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(Palette::text())
                                                .max_w(px(240.0))
                                                .truncate()
                                                .child(val_disp),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("fr-rule-del-{rid}")))
                                                .w(px(16.0))
                                                .h(px(16.0))
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.text_rules.retain(|r| r.id != rid);
                                                    this.persist_ui_filters();
                                                    this.rebuild_filtered_cache();
                                                    cx.notify();
                                                }))
                                                .child(lucide_icon(IconName::X, 10.5, Palette::muted())),
                                        )
                                })),
                        )
                    })
            })
            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
            // Encodings in Queue + Job Status
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child(lucide_icon(IconName::Film, 12.0, Palette::muted()))
                                            .child("Encodings in Queue"),
                                    )
                                    .child(
                                        div()
                                            .id("fr-codec-any")
                                            .cursor_pointer()
                                            .text_color(if self.selected_codecs.is_empty() && self.codec_filter == CodecFilter::All {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected_codecs.clear();
                                                this.codec_filter = CodecFilter::All;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child("Any"),
                                    )
                                    .child(div().text_color(Palette::muted()).child("·"))
                                    .child(
                                        div()
                                            .id("fr-codec-nonmod")
                                            .cursor_pointer()
                                            .text_color(if excl_modern_on {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected_codecs.clear();
                                                this.codec_filter = CodecFilter::NonModern;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child("Non-HEVC/AV1"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(codec_chips.into_iter().map(|(name, cnt)| {
                                        let on = self.selected_codecs.contains(name);
                                        div()
                                            .id(SharedString::from(format!("fr-cc-{name}")))
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(6.0))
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
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.codec_filter = CodecFilter::All;
                                                if this.selected_codecs.contains(name) {
                                                    this.selected_codecs.remove(name);
                                                } else {
                                                    this.selected_codecs.insert(name);
                                                }
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .w(px(13.0))
                                                    .h(px(13.0))
                                                    .rounded(px(3.5))
                                                    .border_1()
                                                    .border_color(if on {
                                                        Palette::accent()
                                                    } else {
                                                        Palette::border_strong()
                                                    })
                                                    .bg(if on {
                                                        Palette::accent()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(on, |c| {
                                                        c.child(lucide_icon(
                                                            IconName::Check,
                                                            9.5,
                                                            Palette::accent_fg(),
                                                        ))
                                                    }),
                                            )
                                            .child(name)
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(format!("({})", format_compact_count(cnt))),
                                            )
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child(lucide_icon(IconName::Activity, 12.0, Palette::muted()))
                                    .child("Job Status"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(5.0))
                                    .children(
                                        status_pills
                                            .into_iter()
                                            .filter(|(k, _, cnt)| {
                                                *k == "all" || *cnt > 0 || self.status_filter == *k
                                            })
                                            .map(|(k, lbl, cnt)| {
                                                let on = self.status_filter == k;
                                                div()
                                                    .id(SharedString::from(format!("fr-st-{k}")))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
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
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.status_filter = k;
                                                        this.rebuild_filtered_cache();
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                                    .child(
                                                        div()
                                                            .text_color(Palette::muted())
                                                            .child(format!("({})", format_compact_count(cnt))),
                                                    )
                                            }),
                                    ),
                            ),
                    ),
            )
            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
            // 4-Column Threshold Grid: File Size | Bitrate | Resolution | Duration (with custom numeric inputs)
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    // Column 1: File Size
                    .child({
                        let focused = self.active_filter_input == Some(CustomFilterField::Size);
                        let val_disp = if self.size_input_text.is_empty() {
                            if focused { "|".to_string() } else { "Custom…".to_string() }
                        } else if focused {
                            format!("{}|", self.size_input_text)
                        } else {
                            self.size_input_text.clone()
                        };
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("File Size"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if focused { Palette::accent() } else { Palette::border() })
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("fr-sz-op")
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_r_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.size_lt = !this.size_lt;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.size_lt { "<" } else { "≥" }),
                                    )
                                    .child(
                                        div()
                                            .id("fr-sz-input")
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_text()
                                            .text_xs()
                                            .text_color(if self.size_input_text.is_empty() && !focused {
                                                Palette::muted()
                                            } else {
                                                Palette::text()
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.active_filter_input = Some(CustomFilterField::Size);
                                                window.focus(&this.filter_focus_handle, cx);
                                                cx.notify();
                                            }))
                                            .child(val_disp),
                                    )
                                    .child(
                                        div()
                                            .id("fr-sz-unit")
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_l_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.size_unit_gb = !this.size_unit_gb;
                                                this.apply_custom_filter_input(CustomFilterField::Size);
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.size_unit_gb { "GB" } else { "MB" }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .children(size_presets.into_iter().enumerate().map(|(i, (mb, lbl, is_gb, txt))| {
                                        let on = (self.size_min_mb - mb).abs() < 0.01;
                                        div()
                                            .id(SharedString::from(format!("fr-sz-{i}")))
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                            .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.size_min_mb = mb;
                                                this.size_unit_gb = is_gb;
                                                this.size_input_text = txt.to_string();
                                                this.active_filter_input = None;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    })),
                            )
                    })
                    // Column 2: Bitrate
                    .child({
                        let focused = self.active_filter_input == Some(CustomFilterField::Bitrate);
                        let val_disp = if self.bitrate_input_text.is_empty() {
                            if focused { "|".to_string() } else { "Custom…".to_string() }
                        } else if focused {
                            format!("{}|", self.bitrate_input_text)
                        } else {
                            self.bitrate_input_text.clone()
                        };
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("Bitrate"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if focused { Palette::accent() } else { Palette::border() })
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("fr-br-op")
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_r_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.bitrate_lt = !this.bitrate_lt;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.bitrate_lt { "<" } else { "≥" }),
                                    )
                                    .child(
                                        div()
                                            .id("fr-br-input")
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_text()
                                            .text_xs()
                                            .text_color(if self.bitrate_input_text.is_empty() && !focused {
                                                Palette::muted()
                                            } else {
                                                Palette::text()
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.active_filter_input = Some(CustomFilterField::Bitrate);
                                                window.focus(&this.filter_focus_handle, cx);
                                                cx.notify();
                                            }))
                                            .child(val_disp),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(3.0))
                                            .bg(Palette::surface_elevated())
                                            .border_l_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Mbps"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .children(br_presets.into_iter().enumerate().map(|(i, (mbps, lbl, txt))| {
                                        let on = (self.bitrate_mbps - mbps).abs() < 0.01;
                                        div()
                                            .id(SharedString::from(format!("fr-br-{i}")))
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                            .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.bitrate_mbps = mbps;
                                                this.bitrate_input_text = txt.to_string();
                                                this.active_filter_input = None;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    })),
                            )
                    })
                    // Column 3: Resolution
                    .child({
                        let focused = self.active_filter_input == Some(CustomFilterField::Resolution);
                        let val_disp = if self.res_input_text.is_empty() {
                            if focused { "|".to_string() } else { "Custom…".to_string() }
                        } else if focused {
                            format!("{}|", self.res_input_text)
                        } else {
                            self.res_input_text.clone()
                        };
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("Resolution"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if focused { Palette::accent() } else { Palette::border() })
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("fr-res-op")
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_r_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.res_lt = !this.res_lt;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.res_lt { "<" } else { "≥" }),
                                    )
                                    .child(
                                        div()
                                            .id("fr-res-input")
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_text()
                                            .text_xs()
                                            .text_color(if self.res_input_text.is_empty() && !focused {
                                                Palette::muted()
                                            } else {
                                                Palette::text()
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.active_filter_input = Some(CustomFilterField::Resolution);
                                                window.focus(&this.filter_focus_handle, cx);
                                                cx.notify();
                                            }))
                                            .child(val_disp),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(3.0))
                                            .bg(Palette::surface_elevated())
                                            .border_l_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("p"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .children(res_presets.into_iter().map(|(h, lbl)| {
                                        let on = self.res_height == h;
                                        div()
                                            .id(SharedString::from(format!("fr-res-{h}")))
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                            .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.res_height = h;
                                                this.res_input_text = if h > 0 { h.to_string() } else { String::new() };
                                                this.active_filter_input = None;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    })),
                            )
                    })
                    // Column 4: Duration
                    .child({
                        let focused = self.active_filter_input == Some(CustomFilterField::Duration);
                        let val_disp = if self.dur_input_text.is_empty() {
                            if focused { "|".to_string() } else { "Custom…".to_string() }
                        } else if focused {
                            format!("{}|", self.dur_input_text)
                        } else {
                            self.dur_input_text.clone()
                        };
                        let dur_unit_lbl = match self.dur_unit {
                            "h" => "hr",
                            "s" => "sec",
                            _ => "min",
                        };
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("Duration"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if focused { Palette::accent() } else { Palette::border() })
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("fr-dur-op")
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_r_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dur_lt = !this.dur_lt;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.dur_lt { "<" } else { "≥" }),
                                    )
                                    .child(
                                        div()
                                            .id("fr-dur-input")
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_text()
                                            .text_xs()
                                            .text_color(if self.dur_input_text.is_empty() && !focused {
                                                Palette::muted()
                                            } else {
                                                Palette::text()
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.active_filter_input = Some(CustomFilterField::Duration);
                                                window.focus(&this.filter_focus_handle, cx);
                                                cx.notify();
                                            }))
                                            .child(val_disp),
                                    )
                                    .child(
                                        div()
                                            .id("fr-dur-unit")
                                            .px(px(7.0))
                                            .py(px(3.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_l_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dur_unit = match this.dur_unit {
                                                    "m" => "s",
                                                    "s" => "h",
                                                    _ => "m",
                                                };
                                                this.apply_custom_filter_input(CustomFilterField::Duration);
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(dur_unit_lbl),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .children(dur_presets.into_iter().map(|(secs, lbl)| {
                                        let on = self.dur_secs == secs;
                                        div()
                                            .id(SharedString::from(format!("fr-dur-{secs}")))
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                            .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dur_secs = secs;
                                                if secs == 0 {
                                                    this.dur_input_text.clear();
                                                } else if secs >= 3600 {
                                                    this.dur_unit = "h";
                                                    this.dur_input_text = format!("{}", secs / 3600);
                                                } else {
                                                    this.dur_unit = "m";
                                                    this.dur_input_text = format!("{}", secs / 60);
                                                }
                                                this.active_filter_input = None;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    })),
                            )
                    }),
            )
            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
            // Footer: Live Match Count + Select / + Add / Deselect Actions
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(Palette::accent()))
                            .child(
                                div()
                                    .text_color(Palette::text())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{} matches", format_thousands(match_count))),
                            )
                            .child(
                                div()
                                    .text_color(Palette::muted())
                                    .child(format!("({})", format_bytes(match_bytes))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("fr-act-select")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::accent())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_fg())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected_ids.clear();
                                        if let Some(rows) = this.active_rows().cloned() {
                                            for &ix in &this.cached_filtered_indices {
                                                if let Some(j) = rows.get(ix) {
                                                    this.selected_ids.insert(j.id.clone());
                                                }
                                            }
                                        }
                                        this.persist_selected_ids();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(format!("Select {}", format_compact_count(match_count))),
                            )
                            .child(
                                div()
                                    .id("fr-act-add")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(rows) = this.active_rows().cloned() {
                                            for &ix in &this.cached_filtered_indices {
                                                if let Some(j) = rows.get(ix) {
                                                    this.selected_ids.insert(j.id.clone());
                                                }
                                            }
                                        }
                                        this.persist_selected_ids();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child("+ Add"),
                            )
                            .child(
                                div()
                                    .id("fr-act-desel")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_color(Palette::muted())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(rows) = this.active_rows().cloned() {
                                            for &ix in &this.cached_filtered_indices {
                                                if let Some(j) = rows.get(ix) {
                                                    this.selected_ids.remove(&j.id);
                                                }
                                            }
                                        }
                                        this.persist_selected_ids();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child("Deselect"),
                            ),
                    ),
            )
    }

    fn render_explore_filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (c_all, c_unrev, c_comp, c_prot, c_rep) = self.cached_explore_counts;
        let filters = [
            (ExploreFilter::All, format!("All ({c_all})")),
            (ExploreFilter::Unreviewed, format!("Unreviewed ({c_unrev})")),
            (ExploreFilter::Compress, format!("To Compress ({c_comp})")),
            (ExploreFilter::Protected, format!("Protected ({c_prot})")),
            (ExploreFilter::Repair, format!("Repair ({c_rep})")),
        ];

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .children(filters.into_iter().map(|(f, label)| {
                        let active = self.explore_filter == f;
                        div()
                            .id(SharedString::from(format!("exp-flt-{f:?}")))
                            .px(px(9.0))
                            .py(px(3.0))
                            .rounded_full()
                            .cursor_pointer()
                            .text_xs()
                            .bg(if active {
                                Palette::accent_soft()
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(if active {
                                Palette::accent_border()
                            } else {
                                Palette::border()
                            })
                            .text_color(if active {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.explore_filter = f;
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child(label)
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        toolbar_seg_group()
                            .child(
                                div()
                                    .id("exp-view-list")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .h(px(CTRL_BAR_INNER_HEIGHT))
                                    .px(px(7.0))
                                    .rounded(px(CTRL_BAR_INNER_RADIUS))
                                    .cursor_pointer()
                                    .bg(if !self.stats_view_active && self.view_display_mode == ViewDisplayMode::List {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .when(self.stats_view_active || self.view_display_mode != ViewDisplayMode::List, |el| {
                                        el.hover(|s| s.bg(Palette::hover_bg()))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stats_view_active = false;
                                        this.view_display_mode = ViewDisplayMode::List;
                                        this.ensure_posters_warmed_for_active_tab(cx);
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::List,
                                        13.0,
                                        if !self.stats_view_active && self.view_display_mode == ViewDisplayMode::List {
                                            Palette::text()
                                        } else {
                                            Palette::muted()
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("exp-view-gallery")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .h(px(CTRL_BAR_INNER_HEIGHT))
                                    .px(px(7.0))
                                    .rounded(px(CTRL_BAR_INNER_RADIUS))
                                    .cursor_pointer()
                                    .bg(if !self.stats_view_active && self.view_display_mode == ViewDisplayMode::Gallery {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .when(self.stats_view_active || self.view_display_mode != ViewDisplayMode::Gallery, |el| {
                                        el.hover(|s| s.bg(Palette::hover_bg()))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stats_view_active = false;
                                        this.view_display_mode = ViewDisplayMode::Gallery;
                                        this.ensure_posters_warmed_for_active_tab(cx);
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::LayoutGrid,
                                        13.0,
                                        if !self.stats_view_active && self.view_display_mode == ViewDisplayMode::Gallery {
                                            Palette::text()
                                        } else {
                                            Palette::muted()
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("exp-view-stats")
                                    .flex()
                                    .items_center()
                                    .h(px(CTRL_BAR_INNER_HEIGHT))
                                    .gap(px(4.0))
                                    .px(px(8.0))
                                    .rounded(px(CTRL_BAR_INNER_RADIUS))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if self.stats_view_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .bg(if self.stats_view_active {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if self.stats_view_active {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(!self.stats_view_active, |el| {
                                        el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stats_view_active = true;
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::ChartColumn,
                                        12.0,
                                        if self.stats_view_active {
                                            Palette::text()
                                        } else {
                                            Palette::muted()
                                        },
                                    ))
                                    .child("Stats & Graphs"),
                            ),
                    )
                    .when(!self.stats_view_active && self.view_display_mode == ViewDisplayMode::List, |el| {
                        el.child(
                            toolbar_control_btn("exp-toggle-preview", self.show_preview_col)
                                .w(px(CTRL_BAR_HEIGHT))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_preview_col = !this.show_preview_col;
                                    if this.show_preview_col {
                                        this.ensure_posters_warmed_for_active_tab(cx);
                                    }
                                    cx.notify();
                                }))
                                .child(lucide_icon(
                                    IconName::Image,
                                    13.0,
                                    if self.show_preview_col {
                                        Palette::accent_text()
                                    } else {
                                        Palette::muted()
                                    },
                                )),
                        )
                    })
                    .when(!self.stats_view_active && self.view_display_mode == ViewDisplayMode::Gallery, |el| {
                        el.child(self.render_metric_bar_dropdown("exp", cx))
                    })
                    .child(
                        div()
                            .id("exp-sort-toggle")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .text_color(Palette::text())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_by = if this.sort_by == SortBy::BitrateDesc {
                                    SortBy::SizeDesc
                                } else {
                                    SortBy::BitrateDesc
                                };
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child(if self.sort_by == SortBy::BitrateDesc {
                                "Sort: Highest Bitrate First"
                            } else {
                                "Sort: Largest First (Reclaim Max GB)"
                            }),
                    ),
            )
    }

    fn render_forward_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let from_qid = self.active_queue_id();
        let targets = [
            (TabType::Encode, "New Transcode Tab", IconName::Zap),
            (TabType::Explore, "New Explore Tab", IconName::Search),
            (TabType::Organize, "New Organize Tab", IconName::FolderOpen),
            (TabType::Repair, "New Repair Tab", IconName::Wrench),
        ];

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(10.0))
            .bg(Palette::accent_soft())
            .border_1()
            .border_color(Palette::accent_border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::accent_text())
                    .child(lucide_icon(IconName::Send, 13.0, Palette::accent_text()))
                    .child(format!(
                        "Forward {} selected item(s) to:",
                        self.selected_ids.len()
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(targets.into_iter().map(|(mode, label, icon)| {
                        let qid = from_qid.clone();
                        div()
                            .id(SharedString::from(format!("fwd-{label}")))
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border_strong())
                            .text_xs()
                            .text_color(Palette::text())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let ids: Vec<String> =
                                    this.selected_ids.iter().cloned().collect();
                                match this
                                    .backend
                                    .forward_resources_to_tab(&qid, None, mode, &ids)
                                {
                                    Ok(dest) => {
                                        let dest_id = dest.id.clone();
                                        this.status_message = Some(format!(
                                            "Forwarded {} item(s) to \"{}\".",
                                            ids.len(),
                                            dest.name
                                        ));
                                        this.selected_ids.clear();
                                        this.persist_selected_ids();
                                        this.forward_menu_open = false;
                                        this.reload_meta_only(cx);
                                        this.selected_ids = this.backend.load_checked_jobs(&dest_id);
                                        this.ensure_tab_rows_loaded(&dest_id, true, cx);
                                    }
                                    Err(err) => {
                                        this.status_message = Some(err);
                                        cx.notify();
                                    }
                                }
                            }))
                            .child(lucide_icon(icon, 12.0, Palette::accent_text()))
                            .child(label)
                    })),
            )
    }

    fn render_virtualized_table(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered_count = self.cached_filtered_indices.len();
        let active_mode = self
            .active_tab()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);
        let tbl_fs_u8 = self.ui_settings.table_font_size.clamp(9, 16);
        let sub_fs = px((tbl_fs_u8.saturating_sub(1)).max(9) as f32);
        let all_filtered_checked = filtered_count > 0
            && self.selected_ids.len() >= filtered_count
            && self
                .active_rows()
                .map(|rows| {
                    self.cached_filtered_indices.iter().all(|&ix| {
                        rows.get(ix)
                            .map(|j| self.selected_ids.contains(&j.id))
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
        let sort_icon = |asc: SortBy, desc: SortBy| -> Option<IconName> {
            if self.sort_by == asc {
                Some(IconName::ChevronUp)
            } else if self.sort_by == desc {
                Some(IconName::ChevronDown)
            } else {
                None
            }
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .rounded(px(12.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .overflow_hidden()
            .child(
                // Fixed Table Header matching original Media Shack column order:
                // Checkbox | File | Codec | Resolution | Duration | Size | Bitrate | Status | Actions
                div()
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(26.0))
                    .px(px(12.0))
                    .gap(px(10.0))
                    .bg(Palette::surface_elevated())
                    .border_b_1()
                    .border_color(Palette::border())
                    .text_size(sub_fs)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::muted())
                    .child(
                        div()
                            .w(px(22.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id("hdr-chk-all")
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.5))
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(if all_filtered_checked {
                                        Palette::accent()
                                    } else {
                                        Palette::border_strong()
                                    })
                                    .bg(if all_filtered_checked {
                                        Palette::accent()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(rows) = this.active_rows().cloned() {
                                            if all_filtered_checked {
                                                for &ix in &this.cached_filtered_indices {
                                                    if let Some(job) = rows.get(ix) {
                                                        this.selected_ids.remove(&job.id);
                                                    }
                                                }
                                            } else {
                                                for &ix in &this.cached_filtered_indices {
                                                    if let Some(job) = rows.get(ix) {
                                                        this.selected_ids.insert(job.id.clone());
                                                    }
                                                }
                                            }
                                            this.persist_selected_ids();
                                            cx.notify();
                                        }
                                    }))
                                    .when(all_filtered_checked, |el| {
                                        el.child(lucide_icon(
                                            IconName::Check,
                                            10.5,
                                            Palette::accent_fg(),
                                        ))
                                    }),
                            ),
                    )
                    .when(self.show_preview_col, |el| {
                        el.child(
                            div()
                                .w(px(76.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child("Preview"),
                        )
                    })
                    .child(
                        div()
                            .id("hdr-name")
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .cursor_pointer()
                            .hover(|s| s.text_color(Palette::text()))
                            .when(
                                matches!(self.sort_by, SortBy::NameAsc | SortBy::NameDesc),
                                |el| el.text_color(Palette::text()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_by = this.sort_by.toggle(SortBy::NameAsc, SortBy::NameDesc);
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child(match active_mode {
                                TabType::Explore => "File & Triage",
                                TabType::Organize => "Collection File",
                                TabType::Repair => "Damaged Clip",
                                TabType::Encode => "File",
                            })
                            .when_some(sort_icon(SortBy::NameAsc, SortBy::NameDesc), |el, ic| {
                                el.child(lucide_icon(ic, 11.0, Palette::accent_text()))
                            }),
                    )
                    .child(
                        div()
                            .id("hdr-codec")
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .w(px(74.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(|s| s.text_color(Palette::text()))
                            .when(
                                matches!(self.sort_by, SortBy::CodecAsc | SortBy::CodecDesc),
                                |el| el.text_color(Palette::text()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_by = this.sort_by.toggle(SortBy::CodecAsc, SortBy::CodecDesc);
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child("Codec")
                            .when_some(sort_icon(SortBy::CodecAsc, SortBy::CodecDesc), |el, ic| {
                                el.child(lucide_icon(ic, 11.0, Palette::accent_text()))
                            }),
                    )
                    .child(
                        div()
                            .id("hdr-res")
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .w(px(88.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(|s| s.text_color(Palette::text()))
                            .when(
                                matches!(self.sort_by, SortBy::ResAsc | SortBy::ResDesc),
                                |el| el.text_color(Palette::text()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_by = this.sort_by.toggle(SortBy::ResDesc, SortBy::ResAsc);
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child("Resolution")
                            .when_some(sort_icon(SortBy::ResAsc, SortBy::ResDesc), |el, ic| {
                                el.child(lucide_icon(ic, 11.0, Palette::accent_text()))
                            }),
                    )
                    .child(
                        div()
                            .id("hdr-dur")
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .w(px(64.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(|s| s.text_color(Palette::text()))
                            .when(
                                matches!(self.sort_by, SortBy::DurationAsc | SortBy::DurationDesc),
                                |el| el.text_color(Palette::text()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_by =
                                    this.sort_by.toggle(SortBy::DurationDesc, SortBy::DurationAsc);
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child("Duration")
                            .when_some(
                                sort_icon(SortBy::DurationAsc, SortBy::DurationDesc),
                                |el, ic| el.child(lucide_icon(ic, 11.0, Palette::accent_text())),
                            ),
                    )
                    .child(
                        div()
                            .id("hdr-size")
                            .w(px(78.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(3.0))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(|s| s.text_color(Palette::text()))
                            .when(
                                matches!(self.sort_by, SortBy::SizeAsc | SortBy::SizeDesc),
                                |el| el.text_color(Palette::text()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_by = this.sort_by.toggle(SortBy::SizeDesc, SortBy::SizeAsc);
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .when_some(sort_icon(SortBy::SizeAsc, SortBy::SizeDesc), |el, ic| {
                                el.child(lucide_icon(ic, 11.0, Palette::accent_text()))
                            })
                            .child("Size"),
                    )
                    .child(
                        div()
                            .id("hdr-br")
                            .w(px(82.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(3.0))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(|s| s.text_color(Palette::text()))
                            .when(
                                matches!(self.sort_by, SortBy::BitrateAsc | SortBy::BitrateDesc),
                                |el| el.text_color(Palette::text()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_by =
                                    this.sort_by.toggle(SortBy::BitrateDesc, SortBy::BitrateAsc);
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .when_some(
                                sort_icon(SortBy::BitrateAsc, SortBy::BitrateDesc),
                                |el, ic| el.child(lucide_icon(ic, 11.0, Palette::accent_text())),
                            )
                            .child("Bitrate"),
                    )
                    .child(
                        div()
                            .w(if active_mode == TabType::Explore {
                                px(236.0)
                            } else {
                                px(92.0)
                            })
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .child(if active_mode == TabType::Explore {
                                "Triage Actions"
                            } else {
                                "Status"
                            }),
                    )
                    .when(active_mode != TabType::Explore, |el| {
                        el.child(
                            div()
                                .w(px(48.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .whitespace_nowrap()
                                .child("Actions"),
                        )
                    }),
            )
            .when(filtered_count == 0, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_1()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(10.0))
                        .p(px(24.0))
                        .child(lucide_icon(IconName::Search, 24.0, Palette::muted()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("No files match your active filters"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Adjust filter rules or reset filters to see all clips in this tab."),
                        )
                        .child(
                            div()
                                .id("btn-empty-reset-filters")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(Palette::accent())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::accent_fg())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_all_filters();
                                    this.explore_filter = ExploreFilter::All;
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }))
                                .child("Reset Filters"),
                        ),
                )
            })
            .when(filtered_count > 0, |el| {
                el.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                // Native GPU Virtualized List reading compact in-memory `JobRowSummary` rows
                uniform_list(
                    "virtual-file-table",
                    filtered_count,
                    cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                        if this.show_preview_col {
                            this.schedule_posters_debounced(range.clone(), cx);
                        }
                        let Some(meta) = this.meta.as_ref() else {
                            return Vec::new();
                        };
                        let Some(rows) = this.active_rows() else {
                            return Vec::new();
                        };
                        let tbl_fs_u8 = this.ui_settings.table_font_size.clamp(9, 16);
                        let cell_fs = px(tbl_fs_u8 as f32);
                        let sub_fs = px((tbl_fs_u8.saturating_sub(1)).max(9) as f32);
                        let base_h = (tbl_fs_u8 as f32 * 2.6 + 6.0).clamp(30.0, 44.0);
                        let row_h = px(if this.show_preview_col { base_h.max(48.0) } else { base_h });
                        let show_preview = this.show_preview_col;
                        let active_mode = this
                            .active_tab()
                            .map(|t| t.tab_type)
                            .unwrap_or(TabType::Encode);
                        let protected_set: HashSet<&str> = meta
                            .protected_sources
                            .iter()
                            .map(String::as_str)
                            .collect();
                        let decisions = &meta.job_decisions;

                        range
                            .filter_map(|ix| {
                                let job_ix = *this.cached_filtered_indices.get(ix)?;
                                Some((job_ix, rows.get(job_ix)?))
                            })
                            .map(|(job_ix, job)| {
                                let id = job.id.clone();
                                let fname = job.filename_ref().to_string();
                                let rel_path = job.source_rel_path.clone();
                                let codec = if job.video_codec.is_empty() {
                                    "—".to_string()
                                } else {
                                    job.video_codec.clone()
                                };
                                let (codec_bg, codec_fg) = codec_pill_colors(&codec);
                                let res = job.resolution_label();
                                let dur = format_duration(job.duration_secs);
                                let br = format_bitrate(job.bitrate_mbps());
                                let size_str = format_bytes(job.input_bytes);
                                let decision = decisions
                                    .get(&id)
                                    .map(String::as_str)
                                    .unwrap_or("unreviewed");
                                let is_dec_protected = decision == "protected";
                                let is_dec_balanced = decision == "compress_balanced";
                                let is_dec_compact = decision == "compress_compact";
                                let is_dec_repair = decision == "repair";
                                let is_prot = protected_set.contains(job.source_path.as_str())
                                    || is_dec_protected;
                                let is_checked = this.selected_ids.contains(&id);
                                let is_active_row =
                                    this.selected_job_id.as_deref() == Some(id.as_str());
                                let status = job.status;
                                let poster_path = if show_preview {
                                    this.poster_cache_paths
                                        .get(&job.source_path)
                                        .cloned()
                                } else {
                                    None
                                };

                                let id_chk = id.clone();
                                let id_row = id.clone();
                                let id_prot = id.clone();
                                let id_bal = id.clone();
                                let id_cmp = id.clone();
                                let id_rep = id.clone();

                                div()
                                    .id(SharedString::from(format!("vrow-{id}")))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .w_full()
                                    .h(row_h)
                                    .px(px(12.0))
                                    .gap(px(10.0))
                                    .border_b_1()
                                    .border_color(Palette::border())
                                    .cursor_pointer()
                                    .bg(if is_checked || is_active_row {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .when(!is_checked && !is_active_row, |el| {
                                        el.hover(|s| s.bg(Palette::hover_bg()))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_job_id = Some(id_row.clone());
                                        this.selected_job_index = Some(job_ix);
                                        this.sidebar_tab = SidebarTab::JobDetails;
                                        this.ensure_detail_job_loaded(&id_row, cx);
                                        this.sync_inline_preview_for_selected(cx);
                                        cx.notify();
                                    }))

                                    // Checkbox cell (exact 22px wrapper matching header)
                                    .child(
                                        div()
                                            .w(px(22.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("chk-{id}")))
                                                    .w(px(18.0))
                                                    .h(px(18.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(5.0))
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
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        if this.selected_ids.contains(&id_chk) {
                                                            this.selected_ids.remove(&id_chk);
                                                        } else {
                                                            this.selected_ids.insert(id_chk.clone());
                                                        }
                                                        this.persist_selected_ids();
                                                        this.selected_job_id = Some(id_chk.clone());
                                                        this.selected_job_index = Some(job_ix);
                                                        cx.notify();
                                                    }))
                                                    .when(is_checked, |el| {
                                                        el.child(lucide_icon(
                                                            IconName::Check,
                                                            11.0,
                                                            Palette::accent_fg(),
                                                        ))
                                                    }),
                                            ),
                                    )
                                    .when(show_preview, |el| {
                                        el.child(
                                            div()
                                                .w(px(76.0))
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .w(px(68.0))
                                                        .h(px(38.0))
                                                        .rounded(px(5.0))
                                                        .overflow_hidden()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .when_some(poster_path.clone(), |box_el, p| {
                                                            box_el.child(
                                                                img(p)
                                                                    .w_full()
                                                                    .h_full()
                                                                    .object_fit(ObjectFit::Cover),
                                                            )
                                                        })
                                                        .when(poster_path.is_none(), |box_el| {
                                                            box_el.child(lucide_icon(
                                                                IconName::Film,
                                                                13.0,
                                                                Palette::muted(),
                                                            ))
                                                        }),
                                                ),
                                        )
                                    })
                                    // Two-line File cell: chevron + clock + filename + muted relative path + Protected badge
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(lucide_icon(
                                                IconName::ChevronRight,
                                                12.0,
                                                Palette::muted(),
                                            ))
                                            .child(lucide_icon(
                                                IconName::Clock,
                                                12.5,
                                                Palette::muted(),
                                            ))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(0.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .text_size(cell_fs)
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(Palette::text())
                                                                    .truncate()
                                                                    .child(fname),
                                                            )
                                                            .when(is_prot, |el| {
                                                                el.child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(3.0))
                                                                        .px(px(6.0))
                                                                        .py(px(1.0))
                                                                        .rounded_full()
                                                                        .bg(Palette::warn_soft())
                                                                        .text_color(Palette::warn())
                                                                        .text_size(cell_fs)
                                                                        .child(lucide_icon(
                                                                            IconName::Star,
                                                                            10.0,
                                                                            Palette::warn(),
                                                                        ))
                                                                        .child("Protected"),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(sub_fs)
                                                            .text_color(Palette::muted())
                                                            .truncate()
                                                            .child(rel_path),
                                                    ),
                                            ),
                                    )
                                    // Colored Codec Pill Badge (exact 74px width matching header)
                                    .child(
                                        div()
                                            .w(px(74.0))
                                            .flex_shrink_0()
                                            .overflow_hidden()
                                            .flex()
                                            .items_center()
                                            .child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(codec_bg)
                                                    .text_size(sub_fs)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(codec_fg)
                                                    .whitespace_nowrap()
                                                    .child(codec),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w(px(88.0))
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(cell_fs)
                                            .text_color(Palette::muted())
                                            .child(res),
                                    )
                                    .child(
                                        div()
                                            .w(px(64.0))
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(cell_fs)
                                            .text_color(Palette::muted())
                                            .child(dur),
                                    )
                                    .child(
                                        div()
                                            .w(px(78.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .justify_end()
                                            .whitespace_nowrap()
                                            .text_size(cell_fs)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(size_str),
                                    )
                                    .child(
                                        div()
                                            .w(px(82.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .justify_end()
                                            .whitespace_nowrap()
                                            .text_size(cell_fs)
                                            .text_color(Palette::muted())
                                            .child(br),
                                    )
                                    .child(
                                        div()
                                            .w(if active_mode == TabType::Explore {
                                                px(236.0)
                                            } else {
                                                px(92.0)
                                            })
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_start()
                                            .gap(px(4.0))
                                            .when(active_mode == TabType::Explore, |el| {
                                                el.child(
                                                    div()
                                                        .id(SharedString::from(format!("tr-p-{id}")))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(3.0))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .text_size(cell_fs)
                                                        .bg(if is_dec_protected {
                                                            Palette::warn()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if is_dec_protected {
                                                            Palette::warn_fg()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let next = if is_dec_protected {
                                                                "unreviewed"
                                                            } else {
                                                                "protected"
                                                            };
                                                            let _ = this.backend.set_job_decision(&id_prot, next);
                                                            this.reload_meta_only(cx);
                                                        }))
                                                        .child(lucide_icon(
                                                            IconName::Star,
                                                            10.5,
                                                            if is_dec_protected {
                                                                Palette::warn_fg()
                                                            } else {
                                                                Palette::muted()
                                                            },
                                                        ))
                                                        .child("Keep"),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("tr-b-{id}")))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .text_size(cell_fs)
                                                        .bg(if is_dec_balanced {
                                                            Palette::accent()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if is_dec_balanced {
                                                            Palette::accent_fg()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let next = if is_dec_balanced {
                                                                "unreviewed"
                                                            } else {
                                                                "compress_balanced"
                                                            };
                                                            let _ = this.backend.set_job_decision(&id_bal, next);
                                                            this.reload_meta_only(cx);
                                                        }))
                                                        .child("Balanced"),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("tr-c-{id}")))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .text_size(cell_fs)
                                                        .bg(if is_dec_compact {
                                                            Palette::accent()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if is_dec_compact {
                                                            Palette::accent_fg()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let next = if is_dec_compact {
                                                                "unreviewed"
                                                            } else {
                                                                "compress_compact"
                                                            };
                                                            let _ = this.backend.set_job_decision(&id_cmp, next);
                                                            this.reload_meta_only(cx);
                                                        }))
                                                        .child("Compact"),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("tr-r-{id}")))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .text_size(cell_fs)
                                                        .bg(if is_dec_repair {
                                                            Palette::danger()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .text_color(if is_dec_repair {
                                                            Palette::danger_fg()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let next = if is_dec_repair {
                                                                "unreviewed"
                                                            } else {
                                                                "repair"
                                                            };
                                                            let _ = this.backend.set_job_decision(&id_rep, next);
                                                            this.reload_meta_only(cx);
                                                        }))
                                                        .child("Repair"),
                                                )
                                            })
                                            .when(active_mode != TabType::Explore, |el| {
                                                el.child(
                                                    div()
                                                        .px(px(8.0))
                                                        .py(px(2.0))
                                                        .rounded_full()
                                                        .bg(status_bg(status))
                                                        .text_color(status_fg(status))
                                                        .text_size(cell_fs)
                                                        .child(status_label(status)),
                                                )
                                            }),
                                    )
                                    .when(active_mode != TabType::Explore, |el| {
                                        let id_inspect = id.clone();
                                        el.child(
                                            div()
                                                .w(px(48.0))
                                                .flex_shrink_0()
                                                .flex()
                                                .justify_end()
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("row-inspect-{id}")))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .w(px(24.0))
                                                        .h(px(24.0))
                                                        .rounded(px(6.0))
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(Palette::surface_elevated()))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.selected_job_id = Some(id_inspect.clone());
                                                            this.selected_job_index = Some(job_ix);
                                                            this.sidebar_open = true;
                                                            this.sidebar_tab = SidebarTab::JobDetails;
                                                            this.ensure_detail_job_loaded(&id_inspect, cx);
                                                            this.sync_inline_preview_for_selected(cx);
                                                            cx.notify();
                                                        }))
                                                        .child(lucide_icon(
                                                            IconName::PanelRight,
                                                            12.5,
                                                            Palette::muted(),
                                                        )),
                                                ),
                                        )
                                    })
                            })
                            .collect()
                    }),
                )
                .size_full()
                .track_scroll(&self.scroll_handle),
                    )
                    .child(Scrollbar::new(&self.scroll_handle).axis(ScrollbarAxis::Vertical)),
            )
            })
    }

    fn render_stats_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_name = self
            .active_tab()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "Workspace".to_string());

        let mut total_files = 0usize;
        let mut probed_files = 0usize;
        let mut total_bytes = 0u64;
        let mut total_dur = 0.0f64;
        let mut modern_count = 0usize;
        let mut modern_bytes = 0u64;
        let mut legacy_count = 0usize;
        let mut legacy_bytes = 0u64;
        let mut peak_mbps = 0.0f64;
        let mut high_br_count = 0usize;

        // Codec buckets: (count, bytes)
        let mut codec_map: HashMap<String, (usize, u64)> = HashMap::new();
        // Size buckets: <100MB, 100-500MB, 500MB-1GB, 1-2GB, 2-5GB, 5+GB
        let mut size_buckets = [(0usize, 0u64); 6];
        // Resolution buckets: 4K+, 1440p, 1080p, 720p, SD
        let mut res_buckets = [(0usize, 0u64); 5];
        // Bitrate buckets: >20, 10-20, 4-10, <4
        let mut br_buckets = [(0usize, 0u64); 4];
        // Duration buckets: <1m, 1-5m, 5-15m, 15-60m, 1h+
        let mut dur_buckets = [(0usize, 0u64); 5];
        // Container buckets: .MP4, .MOV, .MKV, Other
        let mut ext_buckets = [(0usize, 0u64); 4];

        let mut sizes_for_median: Vec<u64> = Vec::with_capacity(self.cached_filtered_indices.len());
        let mut top_indices: Vec<(usize, u64, f64)> = Vec::with_capacity(16);
        let by_bitrate = self.stats_top_by_bitrate;

        if let Some(rows) = self.active_rows() {
            for &ix in &self.cached_filtered_indices {
                let Some(j) = rows.get(ix) else { continue };
                total_files += 1;
                total_bytes = total_bytes.saturating_add(j.input_bytes);
                sizes_for_median.push(j.input_bytes);

                let c = if j.video_codec.is_empty() {
                    "UNKNOWN"
                } else {
                    j.video_codec.as_str()
                };
                if c != "UNKNOWN" {
                    probed_files += 1;
                }
                let entry = codec_map.entry(c.to_string()).or_insert((0, 0));
                entry.0 += 1;
                entry.1 = entry.1.saturating_add(j.input_bytes);

                if matches!(c, "HEVC" | "H265" | "AV1") {
                    modern_count += 1;
                    modern_bytes = modern_bytes.saturating_add(j.input_bytes);
                } else {
                    legacy_count += 1;
                    legacy_bytes = legacy_bytes.saturating_add(j.input_bytes);
                }

                // Size bucket
                let mb = j.input_bytes as f64 / 1_000_000.0;
                let sb_ix = if mb < 100.0 {
                    0
                } else if mb < 500.0 {
                    1
                } else if mb < 1_000.0 {
                    2
                } else if mb < 2_000.0 {
                    3
                } else if mb < 5_000.0 {
                    4
                } else {
                    5
                };
                size_buckets[sb_ix].0 += 1;
                size_buckets[sb_ix].1 = size_buckets[sb_ix].1.saturating_add(j.input_bytes);

                // Resolution tier
                let h = j.video_height.unwrap_or(0);
                let rb_ix = if h >= 2160 {
                    0
                } else if h >= 1440 {
                    1
                } else if h >= 1080 {
                    2
                } else if h >= 720 {
                    3
                } else {
                    4
                };
                res_buckets[rb_ix].0 += 1;
                res_buckets[rb_ix].1 = res_buckets[rb_ix].1.saturating_add(j.input_bytes);

                // Bitrate bucket
                let br = j.bitrate_mbps().unwrap_or(0.0);
                if br > peak_mbps {
                    peak_mbps = br;
                }
                if br >= 20.0 {
                    high_br_count += 1;
                }
                let bb_ix = if br > 20.0 {
                    0
                } else if br >= 10.0 {
                    1
                } else if br >= 4.0 {
                    2
                } else {
                    3
                };
                br_buckets[bb_ix].0 += 1;
                br_buckets[bb_ix].1 = br_buckets[bb_ix].1.saturating_add(j.input_bytes);

                // Duration bucket
                let d = j.duration_secs.unwrap_or(0.0);
                total_dur += d;
                let db_ix = if d < 60.0 {
                    0
                } else if d < 300.0 {
                    1
                } else if d < 900.0 {
                    2
                } else if d < 3600.0 {
                    3
                } else {
                    4
                };
                dur_buckets[db_ix].0 += 1;
                dur_buckets[db_ix].1 = dur_buckets[db_ix].1.saturating_add(j.input_bytes);

                // Container extension
                let ext = j
                    .source_path
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let eb_ix = match ext.as_str() {
                    "mp4" | "m4v" => 0,
                    "mov" => 1,
                    "mkv" => 2,
                    _ => 3,
                };
                ext_buckets[eb_ix].0 += 1;
                ext_buckets[eb_ix].1 = ext_buckets[eb_ix].1.saturating_add(j.input_bytes);

                // Maintain top-8 buffer in O(N)
                let better = if top_indices.len() < 8 {
                    true
                } else {
                    let last = top_indices[7];
                    if by_bitrate {
                        br > last.2
                    } else {
                        j.input_bytes > last.1
                    }
                };
                if better {
                    top_indices.push((ix, j.input_bytes, br));
                    if by_bitrate {
                        top_indices.sort_by(|a, b| b.2.total_cmp(&a.2));
                    } else {
                        top_indices.sort_by(|a, b| b.1.cmp(&a.1));
                    }
                    top_indices.truncate(8);
                }
            }
        }

        let median_bytes = if sizes_for_median.is_empty() {
            0
        } else {
            let mid = sizes_for_median.len() / 2;
            let (_, med, _) = sizes_for_median.select_nth_unstable(mid);
            *med
        };
        let weighted_avg_mbps = if total_dur > 0.0 {
            (total_bytes as f64 * 8.0) / (total_dur * 1_000_000.0)
        } else {
            0.0
        };
        let legacy_pct = if total_bytes > 0 {
            (legacy_bytes as f64 / total_bytes as f64) * 100.0
        } else {
            0.0
        };
        let modern_pct = if total_bytes > 0 {
            (modern_bytes as f64 / total_bytes as f64) * 100.0
        } else {
            0.0
        };

        let mut codec_rows: Vec<(String, usize, u64)> = codec_map
            .into_iter()
            .map(|(k, (c, b))| (k, c, b))
            .collect();
        codec_rows.sort_by(|a, b| b.2.cmp(&a.2));
        let max_codec_bytes = codec_rows.first().map(|r| r.2).unwrap_or(1).max(1);

        let size_labels = [
            "< 100 MB",
            "100 – 500 MB",
            "500 MB – 1 GB",
            "1 – 2 GB",
            "2 – 5 GB",
            "5+ GB",
        ];
        let size_items: Vec<(&str, usize, u64, Rgba)> = size_labels
            .into_iter()
            .enumerate()
            .map(|(i, l)| (l, size_buckets[i].0, size_buckets[i].1, Palette::accent()))
            .collect();

        let res_labels = [
            ("4K (2160p+)", rgb(0xA78BFA)),
            ("1440p", Palette::accent()),
            ("1080p", Palette::ok()),
            ("720p", Palette::warn()),
            ("SD (< 720p)", Palette::muted()),
        ];
        let res_items: Vec<(&str, usize, u64, Rgba)> = res_labels
            .into_iter()
            .enumerate()
            .map(|(i, (l, col))| (l, res_buckets[i].0, res_buckets[i].1, col))
            .collect();

        let br_labels = [
            ("> 20 Mbps (Very High)", Palette::danger()),
            ("10 – 20 Mbps (High)", Palette::warn()),
            ("4 – 10 Mbps (Medium)", Palette::accent()),
            ("< 4 Mbps (Compact)", Palette::ok()),
        ];
        let br_items: Vec<(&str, usize, u64, Rgba)> = br_labels
            .into_iter()
            .enumerate()
            .map(|(i, (l, col))| (l, br_buckets[i].0, br_buckets[i].1, col))
            .collect();

        let dur_labels = ["< 1 min", "1 – 5 min", "5 – 15 min", "15 – 60 min", "1h+"];
        let dur_items: Vec<(&str, usize, u64, Rgba)> = dur_labels
            .into_iter()
            .enumerate()
            .map(|(i, l)| (l, dur_buckets[i].0, dur_buckets[i].1, rgb(0x60A5FA)))
            .collect();

        let ext_labels = [
            (".MP4", Palette::accent()),
            (".MOV", Palette::warn()),
            (".MKV", Palette::ok()),
            ("Other", Palette::muted()),
        ];
        let ext_items: Vec<(&str, usize, u64, Rgba)> = ext_labels
            .into_iter()
            .enumerate()
            .map(|(i, (l, col))| (l, ext_buckets[i].0, ext_buckets[i].1, col))
            .collect();

        // Resolve top 8 rows for rendering
        let top_rows_data: Vec<(usize, String, String, String, String, String, String, String)> = self
            .active_rows()
            .map(|rows| {
                top_indices
                    .iter()
                    .filter_map(|&(ix, _, br)| {
                        let j = rows.get(ix)?;
                        Some((
                            ix,
                            j.id.clone(),
                            j.filename_ref().to_string(),
                            if j.video_codec.is_empty() {
                                "—".to_string()
                            } else {
                                j.video_codec.clone()
                            },
                            j.resolution_label(),
                            format_duration(j.duration_secs),
                            format_bitrate(Some(br)),
                            format_bytes(j.input_bytes),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(
        div()
            .id("stats-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(12.0))
            .pr(px(4.0))
            // 1. Hero Header Card
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(
                                        IconName::ChartColumn,
                                        15.0,
                                        Palette::accent_text(),
                                    ))
                                    .child(format!(
                                        "Collection Distribution & Media Statistics · {tab_name}"
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "{} probed of {} files · {} total storage · {} total runtime",
                                        format_thousands(probed_files),
                                        format_thousands(total_files),
                                        format_bytes(total_bytes),
                                        format_duration(Some(total_dur))
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("stats-filter-legacy")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(Palette::accent_soft())
                                    .border_1()
                                    .border_color(Palette::accent_border())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.codec_filter = CodecFilter::NonModern;
                                        this.stats_view_active = false;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(format!(
                                        "Filter Non-HEVC/AV1 ({})",
                                        format_thousands(legacy_count)
                                    )),
                            )
                            .child(
                                div()
                                    .id("stats-back-list")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stats_view_active = false;
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(IconName::List, 12.0, Palette::muted()))
                                    .child("Back to List"),
                            ),
                    ),
            )
            // 2. 4 KPI Cards Row
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(stats_kpi_card(
                        "Total Collection",
                        format_bytes(total_bytes),
                        format!("{} files · {}", format_thousands(total_files), format_duration(Some(total_dur))),
                        format!("Median file: {}", format_bytes(median_bytes)),
                        Palette::text(),
                    ))
                    .child(stats_kpi_card(
                        "Re-encodable (H.264 / Legacy)",
                        format_bytes(legacy_bytes),
                        format!("{} files ({:.1}% of size)", format_thousands(legacy_count), legacy_pct),
                        "Prime candidates for HEVC / AV1".to_string(),
                        Palette::accent_text(),
                    ))
                    .child(stats_kpi_card(
                        "Already HEVC / AV1",
                        format_bytes(modern_bytes),
                        format!("{} files ({:.1}% of size)", format_thousands(modern_count), modern_pct),
                        "Already modern archival codecs".to_string(),
                        Palette::ok(),
                    ))
                    .child(stats_kpi_card(
                        "Weighted Avg Bitrate",
                        format!("{weighted_avg_mbps:.1} Mbps"),
                        format!("Peak: {peak_mbps:.1} Mbps"),
                        format!("{} high-bitrate (>20 Mbps)", format_thousands(high_br_count)),
                        Palette::warn(),
                    )),
            )
            // 3. Distribution Charts Row 1 (Codec + File Size)
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    // Chart 1: Encoding Format Distribution (clickable codec rows!)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(8.0))
                            .p(px(14.0))
                            .rounded(px(12.0))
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
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Encoding Format Distribution"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Click codec to filter"),
                                    ),
                            )
                            .children(codec_rows.into_iter().take(6).map(|(codec, cnt, bytes)| {
                                let ratio = ((bytes as f32) / (max_codec_bytes as f32)).clamp(0.02, 1.0);
                                let (_, pill_fg) = codec_pill_colors(&codec);
                                let filter_target = match codec.as_str() {
                                    "H264" | "AVC1" => CodecFilter::H264,
                                    "HEVC" | "H265" => CodecFilter::Hevc,
                                    "AV1" => CodecFilter::Av1,
                                    "PRORES" => CodecFilter::ProRes,
                                    _ => CodecFilter::All,
                                };
                                let id_str = format!("stat-codec-{codec}");
                                div()
                                    .id(SharedString::from(id_str))
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .p(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::surface_elevated()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.codec_filter = filter_target;
                                        this.stats_view_active = false;
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child(codec),
                                            )
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "{} · {} files",
                                                        format_bytes(bytes),
                                                        format_thousands(cnt)
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h(px(7.0))
                                            .w_full()
                                            .rounded_full()
                                            .bg(Palette::canvas())
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(ratio))
                                                    .rounded_full()
                                                    .bg(pill_fg),
                                            ),
                                    )
                            })),
                    )
                    // Chart 2: File Size Distribution
                    .child(render_dist_chart_card(
                        "File Size Distribution",
                        "By file count & storage",
                        size_items,
                        total_files.max(1),
                    )),
            )
            // 4. Distribution Charts Row 2 (Resolution Tiers + Bitrate Distribution)
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(render_dist_chart_card(
                        "Resolution Tiers",
                        "Vertical pixel height",
                        res_items,
                        total_files.max(1),
                    ))
                    .child(render_dist_chart_card(
                        "Bitrate Distribution",
                        "Average stream bitrate",
                        br_items,
                        total_files.max(1),
                    )),
            )
            // 5. Distribution Charts Row 3 (Duration + Containers & Technical Mix)
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(render_dist_chart_card(
                        "Duration Distribution",
                        "Clip length buckets",
                        dur_items,
                        total_files.max(1),
                    ))
                    .child(render_dist_chart_card(
                        "Containers & Technical Mix",
                        "By wrapper format",
                        ext_items,
                        total_files.max(1),
                    )),
            )
            // 6. Top 8 Largest / Highest-Bitrate Files Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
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
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(if by_bitrate {
                                        "Top 8 Highest-Bitrate Files"
                                    } else {
                                        "Top 8 Largest Files"
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(3.0))
                                    .p(px(2.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::seg_track())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .id("top8-by-size")
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if !by_bitrate {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if !by_bitrate {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.stats_top_by_bitrate = false;
                                                cx.notify();
                                            }))
                                            .child("By Size"),
                                    )
                                    .child(
                                        div()
                                            .id("top8-by-br")
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if by_bitrate {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if by_bitrate {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.stats_top_by_bitrate = true;
                                                cx.notify();
                                            }))
                                            .child("By Bitrate"),
                                    ),
                            ),
                    )
                    .children(top_rows_data.into_iter().enumerate().map(
                        |(rank, (job_ix, job_id, fname, codec, res, dur, br, sz))| {
                            let (c_bg, c_fg) = codec_pill_colors(&codec);
                            div()
                                .id(SharedString::from(format!("top8-row-{rank}")))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(Palette::surface_elevated())
                                .cursor_pointer()
                                .hover(|s| s.bg(Palette::seg_active()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_job_id = Some(job_id.clone());
                                    this.selected_job_index = Some(job_ix);
                                    this.sidebar_open = true;
                                    this.sidebar_tab = SidebarTab::JobDetails;
                                    this.sync_inline_preview_for_selected(cx);
                                    this.ensure_detail_job_loaded(&job_id, cx);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w(px(22.0))
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(Palette::muted())
                                                .child(format!("#{}", rank + 1)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(fname),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(c_bg)
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(c_fg)
                                                .child(codec),
                                        )
                                        .child(div().w(px(76.0)).text_xs().text_color(Palette::muted()).child(res))
                                        .child(div().w(px(48.0)).text_xs().text_color(Palette::muted()).child(dur))
                                        .child(div().w(px(72.0)).flex().justify_end().text_xs().text_color(Palette::muted()).child(br))
                                        .child(
                                            div()
                                                .w(px(72.0))
                                                .flex()
                                                .justify_end()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child(sz),
                                        ),
                                )
                        },
                    )),
            )
            .overflow_y_scrollbar(),
            )
    }

    fn render_workspace_main(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let total_count = self.cached_active_count;
        let active_tab = self.active_tab();
        let active_mode = active_tab
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);

        let mut container = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(12.0))
            .gap(px(8.0));

        if let Some(ref msg) = self.status_message {
            let is_err = self.status_is_error;
            let banner_bg = if is_err { Palette::danger_soft() } else { Palette::accent_soft() };
            let banner_border = if is_err { Palette::danger() } else { Palette::accent_border() };
            let banner_fg = if is_err { Palette::danger() } else { Palette::accent_text() };
            container = container.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(banner_bg)
                    .border_1()
                    .border_color(banner_border)
                    .text_xs()
                    .text_color(banner_fg)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(is_err, |el| el.child(lucide_icon(IconName::X, 12.5, banner_fg)))
                            .child(msg.clone()),
                    )
                    .child(
                        div()
                            .id("dismiss-banner")
                            .cursor_pointer()
                            .p(px(2.0))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status_message = None;
                                this.status_is_error = false;
                                cx.notify();
                            }))
                            .child(lucide_icon(IconName::X, 12.0, banner_fg)),
                    ),
            );
        }

        if let Some(ref prog) = self.import_progress {
            container = container.child(self.render_import_progress_card(prog, cx));
        }

        if self.has_paused_waiting_jobs() {
            if let Some(tab) = active_tab {
                if !self.dismissed_paused_banner_tabs.contains(&tab.id) {
                    let qid_resume = tab.id.clone();
                    let qid_dismiss = tab.id.clone();
                    let reason = tab
                        .waiting_reason
                        .clone()
                        .unwrap_or_else(|| "Queue is paused with waiting jobs ready to resume.".to_string());
                    container = container.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(30.0))
                            .gap(px(8.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .bg(Palette::warn_soft())
                            .border_1()
                            .border_color(Palette::warn())
                            .text_xs()
                            .child(div().flex_1().min_w_0().truncate().text_color(Palette::warn()).child(reason))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id("bn-resume-queue")
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_start_queue_with_consent(&qid_resume, None, cx);
                                            }))
                                            .child("Resume Queue"),
                                    )
                                    .child(
                                        div()
                                            .id("bn-dismiss-paused")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dismissed_paused_banner_tabs.insert(qid_dismiss.clone());
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(IconName::X, 12.0, Palette::warn())),
                                    ),
                            ),
                    );
                }
            }
        }

        if self.forward_menu_open && !self.selected_ids.is_empty() {
            container = container.child(self.render_forward_bar(cx));
        }

        if total_count > 0 || self.loading_tab_id.is_some() {
            container = container.child(self.render_lineage_bar(cx));
        }

        if active_mode == TabType::Organize {
            if let Some(groups) = self
                .meta
                .as_ref()
                .and_then(|s| active_tab.and_then(|t| s.tab_dedupe_groups.get(&t.id)))
            {
                if !groups.is_empty() {
                    container = container.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(10.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .child(format!(
                                "Deduplicate: {} group(s) detected ({}) — Protected sources are locked from trash.",
                                groups.len(),
                                groups[0].match_type
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(Palette::ok_soft())
                                    .text_color(Palette::ok())
                                    .child(lucide_icon(IconName::ShieldCheck, 12.0, Palette::ok()))
                                    .child("OS Trash Guard Active"),
                            ),
                    );
                }
            }
        }

        if total_count == 0 && self.loading_tab_id.is_none() {
            if self.import_progress.is_some() {
                return container;
            }
            let tab_name = active_tab
                .map(|t| t.name.clone())
                .unwrap_or_else(|| "Queue 1".to_string());
            let sandbox_blocked = cfg!(debug_assertions) && !self.ui_settings.allow_external_files;
            let qid_empty = active_tab.map(|t| t.id.clone());
            let empty_modes = [
                (TabType::Explore, "Explore", IconName::Search),
                (TabType::Encode, "Transcode", IconName::Zap),
                (TabType::Organize, "Organize", IconName::FolderOpen),
                (TabType::Repair, "Repair", IconName::Wrench),
            ];
            return container.child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(14.0))
                            .w(px(560.0))
                            .p(px(28.0))
                            .rounded(px(16.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border_strong())
                            .child(
                                div()
                                    .w(px(44.0))
                                    .h(px(44.0))
                                    .rounded(px(12.0))
                                    .bg(Palette::accent_soft())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_icon(
                                        IconName::FolderOpen,
                                        20.0,
                                        Palette::accent_text(),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        Label::new(format!(
                                            "Attach videos or a folder to \"{tab_name}\""
                                        ))
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text()),
                                    )
                                    .child(
                                        Label::new(format!(
                                            "Active mode: {} — Original files are preserved by default.",
                                            mode_full_label(active_mode)
                                        ))
                                        .text_xs()
                                        .text_color(Palette::muted()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .justify_center()
                                    .gap(px(6.0))
                                    .pt(px(2.0))
                                    .children(empty_modes.into_iter().map(|(mode, lbl, ic)| {
                                        let on = mode == active_mode;
                                        let qid_m = qid_empty.clone();
                                        div()
                                            .id(SharedString::from(format!("empty-mode-{lbl}")))
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                            .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                            .border_1()
                                            .border_color(if on { Palette::accent_border() } else { Palette::border() })
                                            .text_color(if on { Palette::text() } else { Palette::muted() })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref id) = qid_m {
                                                    let _ = this.backend.set_queue_tab_type(id, mode);
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child(lucide_icon(
                                                ic,
                                                12.5,
                                                if on { mode_accent_color(mode) } else { Palette::muted() },
                                            ))
                                            .child(lbl)
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .pt(px(4.0))
                                    .child(
                                        div()
                                            .id("empty-btn-add-folder")
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .px(px(14.0))
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.trigger_add_folder(cx);
                                            }))
                                            .child(lucide_icon(
                                                IconName::FolderOpen,
                                                13.5,
                                                Palette::accent_fg(),
                                            ))
                                            .child("Browse Folder…"),
                                    )
                                    .child(
                                        div()
                                            .id("empty-btn-add-files")
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .px(px(14.0))
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border_strong())
                                            .hover(|s| s.bg(Palette::seg_active()))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.trigger_add_files(cx);
                                            }))
                                            .child(lucide_icon(
                                                IconName::Plus,
                                                13.5,
                                                Palette::text(),
                                            ))
                                            .child("Add Files…"),
                                    ),
                            )
                            .when(sandbox_blocked, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(Palette::warn_soft())
                                        .border_1()
                                        .border_color(Palette::warn())
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(Palette::warn())
                                                .child("Dev Sandbox Mode is ON — local disk access is blocked."),
                                        )
                                        .child(
                                            div()
                                                .id("empty-btn-disable-sandbox")
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::warn())
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::warn())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_settings.allow_external_files = true;
                                                    this.persist_settings();
                                                    this.status_message = Some(
                                                        "Sandbox Mode disabled (Dev) — you can now add local folders and files."
                                                            .to_string(),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Turn Off"),
                                        ),
                                )
                            }),
                    ),
            );
        }

        if active_mode == TabType::Explore {
            container = container.child(self.render_explore_filter_bar(cx));
        } else if !(active_mode == TabType::Encode && self.queue_view_active && !self.stats_view_active) {
            container = container.child(self.render_transcode_controls_bar(cx));
        }

        if self.stats_view_active {
            container.child(self.render_stats_view(cx))
        } else if active_mode == TabType::Encode && self.queue_view_active {
            container.child(self.render_queue_view(cx))
        } else if self.view_display_mode == ViewDisplayMode::Gallery
            && matches!(active_mode, TabType::Encode | TabType::Explore)
        {
            container.child(self.render_gallery_view(cx))
        } else {
            container.child(self.render_virtualized_table(cx))
        }
    }

    fn render_gallery_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered_count = self.cached_filtered_indices.len();
        let cols = 4usize;
        let row_count = filtered_count.div_ceil(cols);
        let active_mode = self
            .active_tab()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .rounded(px(12.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .overflow_hidden()
            .when(filtered_count == 0, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("No files match your active filters."),
                )
            })
            .when(filtered_count > 0, |el| {
                el.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                    uniform_list(
                        "gallery-grid-rows",
                        row_count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                            let vis_start = range.start.saturating_mul(cols);
                            let vis_end = range.end.saturating_mul(cols).min(this.cached_filtered_indices.len());
                            this.schedule_posters_debounced(vis_start..vis_end, cx);
                            let Some(meta) = this.meta.as_ref() else {
                                return Vec::new();
                            };
                            let Some(rows) = this.active_rows() else {
                                return Vec::new();
                            };
                            let decisions = &meta.job_decisions;
                            let card_h = if active_mode == TabType::Explore { px(226.0) } else { px(198.0) };

                            range
                                .map(|grid_row| {
                                    let start = grid_row * cols;
                                    let mut line = div()
                                        .id(SharedString::from(format!("grow-{grid_row}")))
                                        .flex()
                                        .items_stretch()
                                        .w_full()
                                        .h(card_h)
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .gap(px(10.0));
                                    for c in 0..cols {
                                        let filt_ix = start + c;
                                        let Some(&job_ix) = this.cached_filtered_indices.get(filt_ix) else {
                                            line = line.child(div().flex_1().min_w_0());
                                            continue;
                                        };
                                        let Some(job) = rows.get(job_ix) else {
                                            line = line.child(div().flex_1().min_w_0());
                                            continue;
                                        };
                                        let id = job.id.clone();
                                        let fname = job.filename_ref().to_string();
                                        let codec = if job.video_codec.is_empty() {
                                            "—".to_string()
                                        } else {
                                            job.video_codec.clone()
                                        };
                                        let res = job.resolution_label();
                                        let dur = format_duration(job.duration_secs);
                                        let size_str = format_bytes(job.input_bytes);
                                        let br_str = format_bitrate(job.bitrate_mbps());
                                        let is_checked = this.selected_ids.contains(&id);
                                        let is_active = this.selected_job_id.as_deref() == Some(id.as_str());
                                        let metric_bar = this.metric_bar_ratio_and_color(job);
                                        let poster_path = this
                                            .poster_cache_paths
                                            .get(&job.source_path)
                                            .cloned();
                                        let decision = decisions.get(&id).map(String::as_str).unwrap_or("unreviewed");
                                        let id_card = id.clone();
                                        let id_chk = id.clone();
                                        let id_p = id.clone();
                                        let id_b = id.clone();
                                        let id_c = id.clone();
                                        let id_r = id.clone();

                                        line = line.child(
                                            div()
                                                .id(SharedString::from(format!("gcard-{id}")))
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .min_w_0()
                                                .h_full()
                                                .rounded(px(9.0))
                                                .overflow_hidden()
                                                .cursor_pointer()
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(if is_active || is_checked {
                                                    Palette::accent()
                                                } else {
                                                    Palette::border()
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.selected_job_id = Some(id_card.clone());
                                                    this.selected_job_index = Some(job_ix);
                                                    this.sidebar_tab = SidebarTab::JobDetails;
                                                    this.ensure_detail_job_loaded(&id_card, cx);
                                                    this.sync_inline_preview_for_selected(cx);
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .relative()
                                                        .w_full()
                                                        .h(px(114.0))
                                                        .bg(Palette::surface_elevated())
                                                        .overflow_hidden()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .when_some(poster_path.clone(), |el, p| {
                                                            el.child(
                                                                img(p)
                                                                    .w_full()
                                                                    .h_full()
                                                                    .object_fit(ObjectFit::Cover),
                                                            )
                                                        })
                                                        .when(poster_path.is_none(), |el| {
                                                            el.child(lucide_icon(IconName::Film, 22.0, Palette::muted()))
                                                        })
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("gchk-{id}")))
                                                                .absolute()
                                                                .top(px(6.0))
                                                                .left(px(6.0))
                                                                .w(px(18.0))
                                                                .h(px(18.0))
                                                                .rounded(px(5.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .border_1()
                                                                .border_color(if is_checked {
                                                                    Palette::accent()
                                                                } else {
                                                                    rgba(0xFFFFFF88)
                                                                })
                                                                .bg(if is_checked {
                                                                    Palette::accent()
                                                                } else {
                                                                    rgba(0x0F1218A6)
                                                                })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    if this.selected_ids.contains(&id_chk) {
                                                                        this.selected_ids.remove(&id_chk);
                                                                    } else {
                                                                        this.selected_ids.insert(id_chk.clone());
                                                                    }
                                                                    this.persist_selected_ids();
                                                                    cx.notify();
                                                                }))
                                                                .when(is_checked, |el| {
                                                                    el.child(lucide_icon(IconName::Check, 11.0, Palette::accent_fg()))
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .left(px(6.0))
                                                                .right(px(6.0))
                                                                .bottom(px(5.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(4.0))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(4.0))
                                                                        .child(
                                                                            div()
                                                                                .px(px(5.0))
                                                                                .py(px(1.0))
                                                                                .rounded(px(4.0))
                                                                                .bg(rgba(0x0F1218BA))
                                                                                .text_size(px(10.0))
                                                                                .text_color(rgba(0xF8FAFCFF))
                                                                                .child(codec),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .px(px(5.0))
                                                                                .py(px(1.0))
                                                                                .rounded(px(4.0))
                                                                                .bg(rgba(0x0F1218BA))
                                                                                .text_size(px(10.0))
                                                                                .text_color(rgba(0xF8FAFCFF))
                                                                                .child(res),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .px(px(5.0))
                                                                        .py(px(1.0))
                                                                        .rounded(px(4.0))
                                                                        .bg(rgba(0x0F1218BA))
                                                                        .text_size(px(10.0))
                                                                        .text_color(rgba(0xF8FAFCFF))
                                                                        .child(dur),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(px(8.0))
                                                        .py(px(6.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Palette::text())
                                                                .truncate()
                                                                .child(fname),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .text_size(px(10.5))
                                                                .text_color(Palette::muted())
                                                                .child(format!("{size_str} · {br_str}")),
                                                        )
                                                        .when(active_mode == TabType::Explore, |el| {
                                                            let mk_tag = |tag_id: &'static str, lbl: &'static str, job_id_str: String| {
                                                                let on = decision == tag_id;
                                                                div()
                                                                    .id(SharedString::from(format!("gtag-{job_id_str}-{tag_id}")))
                                                                    .flex_1()
                                                                    .flex()
                                                                    .justify_center()
                                                                    .py(px(2.0))
                                                                    .rounded(px(4.0))
                                                                    .border_1()
                                                                    .border_color(if on { Palette::accent_border() } else { Palette::border() })
                                                                    .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                                                    .text_size(px(10.0))
                                                                    .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        let next = if on { "unreviewed" } else { tag_id };
                                                                        let _ = this.backend.set_job_decision(&job_id_str, next);
                                                                        this.reload_meta_only(cx);
                                                                    }))
                                                                    .child(lbl)
                                                            };
                                                            el.child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.0))
                                                                    .mt(px(2.0))
                                                                    .child(mk_tag("protected", "Keep", id_p))
                                                                    .child(mk_tag("compress_balanced", "Bal", id_b))
                                                                    .child(mk_tag("compress_compact", "Cmp", id_c))
                                                                    .child(mk_tag("repair", "Rep", id_r)),
                                                            )
                                                        }),
                                                )
                                                .when_some(metric_bar, |el, (ratio, col)| {
                                                    el.child(
                                                        div()
                                                            .w_full()
                                                            .h(px(4.0))
                                                            .bg(Palette::surface_elevated())
                                                            .child(div().h_full().w(relative(ratio)).bg(col)),
                                                    )
                                                }),
                                        );
                                    }
                                    line
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.gallery_scroll_handle)
                    .size_full(),
                        )
                        .child(Scrollbar::new(&self.gallery_scroll_handle).axis(ScrollbarAxis::Vertical)),
                )
            })
    }

    fn render_queue_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let tab_name = active_tab
            .as_ref()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "Queue".to_string());
        let is_running = active_tab.as_ref().map(|t| t.is_running).unwrap_or(false);
        let qid = active_tab.as_ref().map(|t| t.id.clone()).unwrap_or_default();
        let has_paused_waiting = self.has_paused_waiting_jobs();

        let all_queued_indices: Vec<usize> = self
            .active_rows()
            .map(|rows| {
                rows.iter()
                    .enumerate()
                    .filter(|(_, j)| !matches!(j.status, JobStatus::Listed))
                    .map(|(ix, _)| ix)
                    .collect()
            })
            .unwrap_or_default();

        let mut active_cnt = 0usize;
        let mut completed_cnt = 0usize;
        let mut failed_cnt = 0usize;
        let mut visible_indices: Vec<usize> = Vec::new();
        if let Some(rows) = self.active_rows() {
            for &ix in &all_queued_indices {
                let Some(j) = rows.get(ix) else { continue };
                let is_act = matches!(
                    j.status,
                    JobStatus::Ready
                        | JobStatus::Queued
                        | JobStatus::Probing
                        | JobStatus::Encoding
                        | JobStatus::Verifying
                        | JobStatus::Publishing
                );
                let is_done = matches!(j.status, JobStatus::Completed | JobStatus::BelowSavingsTarget);
                let is_fail = matches!(
                    j.status,
                    JobStatus::Failed | JobStatus::Interrupted | JobStatus::NeedsAttention | JobStatus::Canceled
                );
                if is_act {
                    active_cnt += 1;
                }
                if is_done {
                    completed_cnt += 1;
                }
                if is_fail {
                    failed_cnt += 1;
                }
                let keep = match self.queue_page_filter {
                    "active" => is_act,
                    "completed" => is_done,
                    "failed" => is_fail,
                    _ => true,
                };
                if keep {
                    visible_indices.push(ix);
                }
            }
        }
        let total_queued = all_queued_indices.len();
        let visible_count = visible_indices.len();
        let visible_arc = Arc::new(visible_indices);
        let qid_pause = qid.clone();
        let qid_resume = qid.clone();
        let filter_pills: [(&'static str, String); 4] = [
            ("all", format!("All ({total_queued})")),
            ("active", format!("Queued & Active ({active_cnt})")),
            ("completed", format!("Completed ({completed_cnt})")),
            ("failed", format!("Failed / Interrupted ({failed_cnt})")),
        ];

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("qp-back-btn")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.queue_view_active = false;
                                                cx.notify();
                                            }))
                                            .child("← Back"),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(format!("{tab_name} · Queue")),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded_full()
                                            .bg(Palette::surface_elevated())
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child(format!(
                                                "{active_cnt} active/waiting · {completed_cnt} completed{}",
                                                if failed_cnt > 0 {
                                                    format!(" · {failed_cnt} failed")
                                                } else {
                                                    String::new()
                                                }
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Queued, active, completed, and failed jobs for this tab."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(is_running, |el| {
                                el.child(
                                    div()
                                        .id("qp-pause-btn")
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(Palette::warn_soft())
                                        .border_1()
                                        .border_color(Palette::warn())
                                        .text_xs()
                                        .text_color(Palette::warn())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !qid_pause.is_empty() {
                                                let _ = this.backend.pause_after_current(&qid_pause);
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child("Pause After File"),
                                )
                                .child(
                                    div()
                                        .id("qp-cancel-btn")
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .text_xs()
                                        .text_color(Palette::danger())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let _ = this.backend.cancel_current_file();
                                            this.reload_meta_only(cx);
                                        }))
                                        .child("Cancel Current"),
                                )
                            })
                            .when(!is_running && has_paused_waiting, |el| {
                                el.child(
                                    div()
                                        .id("qp-resume-btn")
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_fg())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !qid_resume.is_empty() {
                                                this.run_start_queue_with_consent(&qid_resume, None, cx);
                                            }
                                        }))
                                        .child("Resume Queue"),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(filter_pills.into_iter().map(|(key, lbl)| {
                        let on = self.queue_page_filter == key;
                        div()
                            .id(SharedString::from(format!("qp-flt-{key}")))
                            .px(px(9.0))
                            .py(px(4.0))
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
                                Palette::muted()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.queue_page_filter = key;
                                cx.notify();
                            }))
                            .child(lbl)
                    })),
            )
            .child(if visible_count == 0 {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::text())
                            .child(if total_queued == 0 {
                                "No videos in the encode queue yet"
                            } else {
                                "No queued videos match this filter"
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child("Select files in Video List and click Start to queue them."),
                    )
                    .into_any_element()
            } else {
                let vis_for_list = visible_arc.clone();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .w_full()
                            .h(px(30.0))
                            .px(px(12.0))
                            .gap(px(10.0))
                            .bg(Palette::surface_elevated())
                            .border_b_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::muted())
                            .child(div().w(px(38.0)).flex_shrink_0().child("#").into_any_element())
                            .child(div().flex_1().min_w_0().child("Video").into_any_element())
                            .child(div().w(px(82.0)).flex_shrink_0().flex().justify_end().child("Source").into_any_element())
                            .child(div().w(px(140.0)).flex_shrink_0().flex().justify_end().child("Output / Ratio").into_any_element())
                            .child(div().w(px(104.0)).flex_shrink_0().flex().justify_end().child("Status").into_any_element()),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(
                        uniform_list(
                            "virtual-queue-table",
                            visible_count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                let Some(rows) = this.active_rows() else {
                                    return Vec::new();
                                };
                                range
                                    .filter_map(|row_i| {
                                        let job_ix = *vis_for_list.get(row_i)?;
                                        Some((row_i, job_ix, rows.get(job_ix)?))
                                    })
                                    .map(|(row_i, job_ix, job)| {
                                        let id = job.id.clone();
                                        let fname = job.filename_ref().to_string();
                                        let rel = job.source_rel_path.clone();
                                        let is_sel = this.selected_job_id.as_deref() == Some(job.id.as_str());
                                        let (st_lbl, st_bg, st_fg) = match job.status {
                                            JobStatus::Encoding => ("Encoding", Palette::accent_soft(), Palette::accent_text()),
                                            JobStatus::Verifying => ("Verifying", Palette::accent_soft(), Palette::accent_text()),
                                            JobStatus::Publishing => ("Publishing", Palette::accent_soft(), Palette::accent_text()),
                                            JobStatus::Ready | JobStatus::Queued => ("Queued", Palette::surface_elevated(), Palette::text()),
                                            JobStatus::Probing => ("Probing", Palette::surface_elevated(), Palette::muted()),
                                            JobStatus::Completed => ("Completed", Palette::ok_soft(), Palette::ok()),
                                            JobStatus::BelowSavingsTarget => ("Kept Orig", Palette::warn_soft(), Palette::warn()),
                                            JobStatus::Failed => ("Failed", Palette::danger_soft(), Palette::danger()),
                                            JobStatus::Interrupted => ("Interrupted", Palette::warn_soft(), Palette::warn()),
                                            JobStatus::NeedsAttention => ("Attention", Palette::warn_soft(), Palette::warn()),
                                            JobStatus::Canceled => ("Canceled", Palette::surface_elevated(), Palette::muted()),
                                            JobStatus::Listed => ("Listed", Palette::surface_elevated(), Palette::muted()),
                                        };
                                        let out_lbl = match job.output_bytes {
                                            Some(out) if out > 0 && job.input_bytes > 0 => {
                                                let pct = ((1.0 - (out as f64 / job.input_bytes as f64)) * 100.0).round() as i64;
                                                format!("{} ({}%)", format_bytes(out), if pct >= 0 { format!("-{pct}") } else { format!("+{}", -pct) })
                                            }
                                            Some(out) if out > 0 => format_bytes(out),
                                            _ => "—".to_string(),
                                        };
                                        div()
                                            .id(SharedString::from(format!("qp-row-{row_i}")))
                                            .flex()
                                            .items_center()
                                            .w_full()
                                            .h(px(42.0))
                                            .px(px(12.0))
                                            .gap(px(10.0))
                                            .border_b_1()
                                            .border_color(Palette::border())
                                            .bg(if is_sel { Palette::accent_soft() } else { Palette::surface() })
                                            .hover(|s| s.bg(Palette::surface_elevated()))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_job_id = Some(id.clone());
                                                this.selected_job_index = Some(job_ix);
                                                this.sidebar_tab = SidebarTab::JobDetails;
                                                this.sidebar_open = true;
                                                this.ensure_detail_job_loaded(&id, cx);
                                                this.sync_inline_preview_for_selected(cx);
                                                cx.notify();
                                            }))
                                            .child(div().w(px(38.0)).flex_shrink_0().text_xs().text_color(Palette::muted()).child(format!("#{}", row_i + 1)))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(Palette::text()).truncate().child(fname))
                                                    .child(div().text_xs().text_color(Palette::muted()).truncate().child(rel)),
                                            )
                                            .child(div().w(px(82.0)).flex_shrink_0().flex().justify_end().text_xs().text_color(Palette::text()).child(format_bytes(job.input_bytes)))
                                            .child(div().w(px(140.0)).flex_shrink_0().flex().justify_end().text_xs().text_color(Palette::muted()).child(out_lbl))
                                            .child(
                                                div()
                                                    .w(px(104.0))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .justify_end()
                                                    .child(
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(2.0))
                                                            .rounded_full()
                                                            .bg(st_bg)
                                                            .text_xs()
                                                            .text_color(st_fg)
                                                            .child(st_lbl),
                                                    ),
                                            )
                                            .child({
                                                let vis_clone_up = vis_for_list.clone();
                                                let vis_clone_dn = vis_for_list.clone();
                                                let jid_up = job.id.clone();
                                                let jid_dn = job.id.clone();
                                                let jid_deq = job.id.clone();
                                                let jid_ret = job.id.clone();
                                                let is_retryable = matches!(
                                                    job.status,
                                                    JobStatus::Failed | JobStatus::Interrupted | JobStatus::NeedsAttention | JobStatus::Canceled
                                                );
                                                let can_deq = matches!(job.status, JobStatus::Ready | JobStatus::Queued);
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(3.0))
                                                    .when(can_deq, |d| {
                                                        d.child(
                                                            div()
                                                                .id(SharedString::from(format!("qp-up-{row_i}")))
                                                                .p(px(3.0))
                                                                .rounded(px(4.0))
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(Palette::surface_elevated()))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    let qid = this.active_queue_id();
                                                                    if let Some(rows) = this.active_rows() {
                                                                        let all_ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
                                                                        let vis_ids: Vec<String> = vis_clone_up
                                                                            .iter()
                                                                            .filter_map(|&ix| rows.get(ix).map(|r| r.id.clone()))
                                                                            .collect();
                                                                        if let Some(ordered) = reorder_visible_swap(&all_ids, &vis_ids, &jid_up, true) {
                                                                            let _ = this.backend.reorder_jobs(&qid, &ordered);
                                                                            this.ensure_tab_rows_loaded(&qid, true, cx);
                                                                        }
                                                                    }
                                                                }))
                                                                .child(lucide_icon(IconName::ArrowUp, 11.0, Palette::muted())),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("qp-dn-{row_i}")))
                                                                .p(px(3.0))
                                                                .rounded(px(4.0))
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(Palette::surface_elevated()))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    let qid = this.active_queue_id();
                                                                    if let Some(rows) = this.active_rows() {
                                                                        let all_ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
                                                                        let vis_ids: Vec<String> = vis_clone_dn
                                                                            .iter()
                                                                            .filter_map(|&ix| rows.get(ix).map(|r| r.id.clone()))
                                                                            .collect();
                                                                        if let Some(ordered) = reorder_visible_swap(&all_ids, &vis_ids, &jid_dn, false) {
                                                                            let _ = this.backend.reorder_jobs(&qid, &ordered);
                                                                            this.ensure_tab_rows_loaded(&qid, true, cx);
                                                                        }
                                                                    }
                                                                }))
                                                                .child(lucide_icon(IconName::ArrowDown, 11.0, Palette::muted())),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("qp-deq-{row_i}")))
                                                                .px(px(5.0))
                                                                .py(px(1.0))
                                                                .rounded(px(4.0))
                                                                .cursor_pointer()
                                                                .bg(Palette::surface_elevated())
                                                                .text_size(px(10.0))
                                                                .text_color(Palette::muted())
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    let _ = this.backend.dequeue_jobs(&[jid_deq.clone()]);
                                                                    let qid = this.active_queue_id();
                                                                    this.reload_meta_only(cx);
                                                                    this.ensure_tab_rows_loaded(&qid, true, cx);
                                                                }))
                                                                .child("Dequeue"),
                                                        )
                                                    })
                                                    .when(is_retryable, |d| {
                                                        d.child(
                                                            div()
                                                                .id(SharedString::from(format!("qp-ret-{row_i}")))
                                                                .px(px(5.0))
                                                                .py(px(1.0))
                                                                .rounded(px(4.0))
                                                                .cursor_pointer()
                                                                .bg(Palette::accent_soft())
                                                                .text_size(px(10.0))
                                                                .text_color(Palette::accent_text())
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    let _ = this.backend.retry_jobs(&[jid_ret.clone()]);
                                                                    let qid = this.active_queue_id();
                                                                    this.reload_meta_only(cx);
                                                                    this.ensure_tab_rows_loaded(&qid, true, cx);
                                                                }))
                                                                .child("Retry"),
                                                        )
                                                    })
                                            })
                                    })
                                    .collect()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.queue_scroll_handle),
                            )
                            .child(Scrollbar::new(&self.queue_scroll_handle).axis(ScrollbarAxis::Vertical)),
                    )
                    .into_any_element()
            })
    }

    fn stop_inline_preview(&mut self) {
        self.preview_playing = false;
        self.preview_frame_loading = false;
        self.preview_playback_gen = self.preview_playback_gen.wrapping_add(1);
        if let Some(ref mpv) = self.mpv_player {
            mpv.set_paused(true);
        }
    }

    fn use_internal_mpv_player(&self) -> bool {
        self.ui_settings.preview_player != "external"
    }

    fn sync_inline_preview_for_selected(&mut self, cx: &mut Context<Self>) {
        if !self.ui_settings.show_inline_preview {
            self.stop_inline_preview();
            return;
        }
        let job = self
            .selected_job_index
            .and_then(|ix| self.active_rows()?.get(ix))
            .or_else(|| {
                let first_ix = *self.cached_filtered_indices.first()?;
                self.active_rows()?.get(first_ix)
            })
            .cloned();
        let Some(job) = job else {
            self.stop_inline_preview();
            self.preview_job_id = None;
            self.preview_render_image = None;
            self.preview_frame_path = None;
            self.preview_frame_error = None;
            return;
        };
        if self.preview_job_id.as_deref() == Some(job.id.as_str()) {
            return;
        }
        self.stop_inline_preview();
        self.preview_job_id = Some(job.id.clone());
        self.preview_time_secs = 0.0;
        self.preview_duration_secs = job.duration_secs.unwrap_or(0.0);
        self.preview_render_image = None;
        self.preview_frame_path = self.poster_cache_paths.get(&job.source_path).cloned();
        self.preview_frame_error = None;
        let init_dur = self.preview_duration_secs.max(1.0) as f32;
        self.preview_seek_slider.update(cx, |s, cx| {
            s.set_range_and_value(0.0, init_dur, 0.0, cx);
        });

        if job.source_path.starts_with("mock://") {
            return;
        }

        // Always ensure a poster preview image is available immediately (or extracted in background)
        // so the stage never stays blank while libmpv opens or if a file cannot be decoded.
        if self.preview_frame_path.is_none() {
            self.load_inline_poster_preview(
                job.id.clone(),
                job.source_path.clone(),
                job.duration_secs,
                cx,
            );
        }

        if self.use_internal_mpv_player() {
            if let Some(mpv) = self.mpv_player.clone() {
                let jid = job.id.clone();
                let sp = job.source_path.clone();
                self.preview_frame_loading = self.preview_frame_path.is_none();
                cx.spawn(async move |this, cx| {
                    let mpv_bg = mpv.clone();
                    let sp_bg = sp.clone();
                    let muted_bg = this.update(cx, |app, _| app.preview_muted).unwrap_or(false);
                    cx.background_executor()
                        .spawn(async move {
                            mpv_bg.load_file(&sp_bg, false);
                            mpv_bg.set_muted(muted_bg);
                        })
                        .await;
                    // Wait for libmpv to decode a real initial frame (MPV_RENDER_UPDATE_FRAME)
                    for _ in 0..25 {
                        cx.background_executor()
                            .timer(Duration::from_millis(60))
                            .await;
                        let mpv_poll = mpv.clone();
                        let upd = cx
                            .background_executor()
                            .spawn(async move { mpv_poll.poll_frame(640, 360, false) })
                            .await;
                        let mut got_frame = false;
                        let _ = this.update(cx, |app, cx| {
                            if app.preview_job_id.as_deref() != Some(jid.as_str()) {
                                return;
                            }
                            if let Some(u) = upd {
                                if u.duration > 0.0 {
                                    app.preview_duration_secs = u.duration;
                                }
                                app.preview_time_secs = u.time_pos;
                                app.sync_preview_seek_slider(cx);
                                if let Some(img) = u.frame {
                                    app.preview_render_image = Some(img);
                                    app.preview_frame_loading = false;
                                    got_frame = true;
                                }
                            }
                            cx.notify();
                        });
                        if got_frame {
                            break;
                        }
                    }
                    let _ = this.update(cx, |app, cx| {
                        if app.preview_job_id.as_deref() == Some(jid.as_str()) {
                            app.preview_frame_loading = false;
                            cx.notify();
                        }
                    });
                })
                .detach();
                return;
            }
        }
    }

    fn load_inline_poster_preview(
        &mut self,
        job_id: String,
        source_path: String,
        duration_secs: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        self.preview_frame_loading = true;
        self.preview_frame_error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let sp = source_path.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    if sp.starts_with("mock://") {
                        return Err(
                            "Synthetic mock video (virtual filesystem — no disk media to play)."
                                .to_string(),
                        );
                    }
                    backend
                        .warm_poster_for_source(&sp, duration_secs)
                        .ok_or_else(|| "Unable to extract video poster preview.".to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.preview_job_id.as_deref() != Some(job_id.as_str()) {
                    return;
                }
                app.preview_frame_loading = false;
                match res {
                    Ok(path) => {
                        app.poster_cache_paths.insert(source_path.clone(), path.clone());
                        app.preview_frame_path = Some(path);
                        app.preview_frame_error = None;
                    }
                    Err(err) => {
                        app.preview_frame_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_inline_preview_frame(
        &mut self,
        job_id: String,
        source_path: String,
        ts: f64,
        cx: &mut Context<Self>,
    ) {
        self.preview_frame_loading = true;
        self.preview_frame_error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let sp = source_path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend.extract_inline_preview_frame(&sp, ts) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.preview_job_id.as_deref() != Some(job_id.as_str()) {
                    return;
                }
                app.preview_frame_loading = false;
                match res {
                    Ok(path) => {
                        app.preview_frame_path = Some(path);
                        app.preview_frame_error = None;
                    }
                    Err(err) => {
                        app.preview_frame_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn sync_preview_seek_slider(&self, cx: &mut Context<Self>) {
        let dur = self.preview_duration_secs.max(1.0) as f32;
        let pos = self.preview_time_secs.clamp(0.0, dur as f64) as f32;
        self.preview_seek_slider.update(cx, |s, cx| {
            s.sync_range_and_value(0.0, dur, pos, cx);
        });
    }

    pub(super) fn seek_inline_preview(
        &mut self,
        job_id: String,
        source_path: String,
        target_secs: f64,
        duration_secs: f64,
        cx: &mut Context<Self>,
    ) {
        let dur = duration_secs.max(1.0);
        let clamped = target_secs.clamp(0.0, dur);
        let need_load = self.preview_job_id.as_deref() != Some(job_id.as_str());
        if need_load {
            self.preview_job_id = Some(job_id.clone());
            self.preview_duration_secs = dur;
        }
        self.preview_time_secs = clamped;
        self.sync_preview_seek_slider(cx);
        if self.use_internal_mpv_player() {
            if let Some(mpv) = self.mpv_player.clone() {
                let jid = job_id.clone();
                let sp = source_path.clone();
                let is_playing = self.preview_playing;
                let muted = self.preview_muted;
                self.preview_seek_gen = self.preview_seek_gen.wrapping_add(1);
                let seek_gen = self.preview_seek_gen;
                cx.spawn(async move |this, cx| {
                    let mpv_bg = mpv.clone();
                    cx.background_executor()
                        .spawn(async move {
                            if need_load {
                                mpv_bg.load_file(&sp, false);
                                mpv_bg.set_muted(muted);
                            }
                            mpv_bg.seek_absolute(clamped);
                        })
                        .await;
                    if is_playing {
                        return;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(35))
                        .await;
                    let still_latest = this
                        .update(cx, |app, _| {
                            app.preview_seek_gen == seek_gen
                                && app.preview_job_id.as_deref() == Some(jid.as_str())
                        })
                        .unwrap_or(false);
                    if !still_latest {
                        return;
                    }
                    let mpv_poll = mpv.clone();
                    let upd = cx
                        .background_executor()
                        .spawn(async move { mpv_poll.poll_frame(640, 360, true) })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        if app.preview_seek_gen == seek_gen
                            && app.preview_job_id.as_deref() == Some(jid.as_str())
                        {
                            if let Some(u) = upd {
                                app.preview_time_secs = u.time_pos;
                                if u.duration > 0.0 {
                                    app.preview_duration_secs = u.duration;
                                }
                                app.sync_preview_seek_slider(cx);
                                if let Some(img) = u.frame {
                                    app.preview_render_image = Some(img);
                                }
                            }
                            cx.notify();
                        }
                    });
                })
                .detach();
                cx.notify();
                return;
            }
        }
        self.load_inline_preview_frame(job_id, source_path, clamped, cx);
        cx.notify();
    }

    fn toggle_inline_preview_play(
        &mut self,
        job_id: String,
        source_path: String,
        duration_secs: f64,
        cx: &mut Context<Self>,
    ) {
        if source_path.starts_with("mock://") {
            self.preview_frame_error =
                Some("Synthetic mock video (virtual filesystem — no disk media to play).".to_string());
            cx.notify();
            return;
        }

        // External player mode: launch the OS external player directly
        if !self.use_internal_mpv_player() {
            if let Err(err) = self.backend.open_in_default_player(&source_path) {
                self.status_message = Some(err);
                cx.notify();
            }
            return;
        }

        if self.preview_playing {
            self.stop_inline_preview();
            cx.notify();
            return;
        }

        // Native libmpv internal playback (~30 fps RenderImage + full audio)
        if let Some(mpv) = self.mpv_player.clone() {
            let need_load = self.preview_job_id.as_deref() != Some(job_id.as_str());
            self.preview_job_id = Some(job_id.clone());
            self.preview_playing = true;
            self.preview_frame_error = None;
            self.preview_playback_gen = self.preview_playback_gen.wrapping_add(1);
            let my_gen = self.preview_playback_gen;
            let sp = source_path.clone();
            cx.notify();

            cx.spawn(async move |this, cx| {
                let mpv_start = mpv.clone();
                let sp_start = sp.clone();
                let muted_start = this.update(cx, |app, _| app.preview_muted).unwrap_or(false);
                cx.background_executor()
                    .spawn(async move {
                        if need_load {
                            mpv_start.load_file(&sp_start, true);
                        } else {
                            mpv_start.set_paused(false);
                        }
                        mpv_start.set_muted(muted_start);
                    })
                    .await;

                loop {
                    let mpv_poll = mpv.clone();
                    let upd = cx
                        .background_executor()
                        .spawn(async move { mpv_poll.poll_frame(640, 360, false) })
                        .await;
                    let mut keep_going = false;
                    let update_res = this.update(cx, |app, cx| {
                        if !app.preview_playing
                            || app.preview_playback_gen != my_gen
                            || app.preview_job_id.as_deref() != Some(job_id.as_str())
                        {
                            return;
                        }
                        if let Some(u) = upd {
                            app.preview_time_secs = u.time_pos;
                            if u.duration > 0.0 {
                                app.preview_duration_secs = u.duration;
                            }
                            app.sync_preview_seek_slider(cx);
                            if let Some(img) = u.frame {
                                app.preview_render_image = Some(img);
                            }
                            if u.eof {
                                app.preview_playing = false;
                            } else {
                                keep_going = true;
                            }
                        } else {
                            keep_going = true;
                        }
                        cx.notify();
                    });
                    if update_res.is_err() || !keep_going {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                }
            })
            .detach();
            return;
        }

        // Graceful fallback when libmpv is not installed: ffmpeg frame stepper
        self.preview_job_id = Some(job_id.clone());
        self.preview_playing = true;
        self.preview_playback_gen = self.preview_playback_gen.wrapping_add(1);
        let my_gen = self.preview_playback_gen;
        let dur = duration_secs.max(1.0);
        if self.preview_time_secs >= dur - 0.3 {
            self.preview_time_secs = 0.0;
        }
        let mut cur_t = self.preview_time_secs;
        let backend = self.backend.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                let sp = source_path.clone();
                let t_req = cur_t;
                let backend_bg = backend.clone();
                let res = cx
                    .background_executor()
                    .spawn(async move { backend_bg.extract_inline_preview_frame(&sp, t_req) })
                    .await;
                let mut keep_going = false;
                let update_res = this.update(cx, |app, cx| {
                    if !app.preview_playing
                        || app.preview_playback_gen != my_gen
                        || app.preview_job_id.as_deref() != Some(job_id.as_str())
                    {
                        return;
                    }
                    app.preview_time_secs = t_req;
                    app.sync_preview_seek_slider(cx);
                    match res {
                        Ok(path) => {
                            app.preview_frame_path = Some(path);
                            app.preview_frame_error = None;
                            if t_req + 0.35 < dur {
                                cur_t = t_req + 0.35;
                                keep_going = true;
                            } else {
                                app.preview_playing = false;
                            }
                        }
                        Err(err) => {
                            app.preview_frame_error = Some(err);
                            app.preview_playing = false;
                        }
                    }
                    cx.notify();
                });
                if update_res.is_err() || !keep_going {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(240))
                    .await;
            }
        })
        .detach();
    }

    fn render_inline_video_player_card(
        &self,
        job: &JobRowSummary,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_same = self.preview_job_id.as_deref() == Some(job.id.as_str());
        let dur = if is_same && self.preview_duration_secs > 0.0 {
            self.preview_duration_secs
        } else {
            job.duration_secs.unwrap_or(60.0).max(1.0)
        };
        let cur_t = if is_same { self.preview_time_secs } else { 0.0 };
        let playing = is_same && self.preview_playing;
        let render_img = if is_same {
            self.preview_render_image.clone()
        } else {
            None
        };
        let frame_path = if is_same {
            self.preview_frame_path
                .clone()
                .or_else(|| self.poster_cache_paths.get(&job.source_path).cloned())
        } else {
            self.poster_cache_paths.get(&job.source_path).cloned()
        };
        let frame_err = if is_same {
            self.preview_frame_error.clone()
        } else {
            None
        };
        let is_mock = job.source_path.starts_with("mock://");
        let use_mpv = self.use_internal_mpv_player();
        let mpv_ready = self.mpv_player.is_some();
        let has_visual = render_img.is_some() || frame_path.is_some();

        let jid_stage = job.id.clone();
        let sp_stage = job.source_path.clone();
        let jid_play = job.id.clone();
        let sp_play = job.source_path.clone();
        let jid_back = job.id.clone();
        let sp_back = job.source_path.clone();
        let jid_fwd = job.id.clone();
        let sp_fwd = job.source_path.clone();
        let sp_ext = job.source_path.clone();

        let show_preview = self.ui_settings.show_inline_preview;
        if !show_preview {
            return div()
                .flex()
                .items_center()
                .justify_between()
                .min_w_0()
                .px(px(10.0))
                .py(px(7.0))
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
                        .text_color(Palette::muted())
                        .child(lucide_icon(IconName::Film, 12.5, Palette::muted()))
                        .child("Preview hidden"),
                )
                .child(
                    div()
                        .id("btn-toggle-inline-preview")
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .text_color(Palette::accent_text())
                        .hover(|s| s.bg(Palette::hover_bg()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_settings.show_inline_preview = true;
                            this.persist_settings();
                            this.sync_inline_preview_for_selected(cx);
                            cx.notify();
                        }))
                        .child(lucide_icon(IconName::Eye, 12.0, Palette::accent_text()))
                        .child("Show"),
                );
        }

        let muted = self.preview_muted;
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            // Edge-to-edge 16:9 video stage (clickable to play/pause)
            .child(
                div()
                    .id("inline-video-stage")
                    .relative()
                    .w_full()
                    .h(px(192.0))
                    .bg(rgb(0x09090B))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!is_mock, |el| {
                        el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_inline_preview_play(
                                jid_stage.clone(),
                                sp_stage.clone(),
                                dur,
                                cx,
                            );
                        }))
                    })
                    .when_some(render_img.clone(), |el, rimg| {
                        el.child(
                            img(rimg)
                                .w_full()
                                .h_full()
                                .object_fit(ObjectFit::Contain),
                        )
                    })
                    .when(render_img.is_none(), |el| {
                        el.when_some(frame_path.clone(), |el2, p| {
                            el2.child(
                                img(p)
                                    .w_full()
                                    .h_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                    })
                    .when(has_visual && !playing && !is_mock, |el| {
                        el.child(
                            div()
                                .absolute()
                                .w(px(38.0))
                                .h(px(38.0))
                                .rounded_full()
                                .bg(rgba(0x0000008C))
                                .border_1()
                                .border_color(rgba(0xFFFFFF38))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_icon(
                                    if use_mpv {
                                        IconName::Play
                                    } else {
                                        IconName::ExternalLink
                                    },
                                    15.0,
                                    rgb(0xFFFFFF),
                                )),
                        )
                    })
                    .when(!has_visual, |el| {
                        let msg = if is_mock {
                            "Synthetic mock video (no disk media to play)."
                                .to_string()
                        } else if let Some(err) = frame_err {
                            err
                        } else if is_same && self.preview_frame_loading {
                            "Loading video frame…".to_string()
                        } else if !use_mpv {
                            "External Player mode — click to open.".to_string()
                        } else {
                            "Click to play".to_string()
                        };
                        el.child(
                            div()
                                .px(px(12.0))
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(msg),
                        )
                    }),
            )
            // Integrated sleek control deck
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(5.0))
                    .px(px(10.0))
                    .pt(px(6.0))
                    .pb(px(8.0))
                    .border_t_1()
                    .border_color(Palette::border())
                    .when(use_mpv && !mpv_ready && !is_mock, |box_el| {
                        box_el.child(
                            div()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(Palette::warn_soft())
                                .text_size(px(11.0))
                                .text_color(Palette::warn())
                                .child(format!(
                                    "libmpv not detected ({}) — using frame fallback.",
                                    self.mpv_status.install_hint
                                )),
                        )
                    })
                    // Interactive seekable scrubber bar
                    .when(use_mpv && !is_mock, |el| {
                        el.child(self.preview_seek_slider.clone())
                    })
                    // Single-row transport & utility controls
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_w_0()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .id("btn-inline-play-toggle")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(4.0))
                                            .when(use_mpv, |b| b.w(px(26.0)).h(px(26.0)))
                                            .when(!use_mpv, |b| b.h(px(26.0)).px(px(9.0)))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_inline_preview_play(
                                                    jid_play.clone(),
                                                    sp_play.clone(),
                                                    dur,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                if !use_mpv {
                                                    IconName::ExternalLink
                                                } else if playing {
                                                    IconName::Pause
                                                } else {
                                                    IconName::Play
                                                },
                                                12.0,
                                                Palette::accent_fg(),
                                            ))
                                            .when(!use_mpv, |b| b.child("Open in Player")),
                                    )
                                    .when(use_mpv && !is_mock, |el| {
                                        el.child(
                                            div()
                                                .id("btn-inline-seek-back")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .h(px(24.0))
                                                .px(px(5.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(Palette::hover_bg())
                                                        .text_color(Palette::text())
                                                })
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next =
                                                        (this.preview_time_secs - 5.0).max(0.0);
                                                    this.seek_inline_preview(
                                                        jid_back.clone(),
                                                        sp_back.clone(),
                                                        next,
                                                        dur,
                                                        cx,
                                                    );
                                                }))
                                                .child("-5s"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-inline-seek-fwd")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .h(px(24.0))
                                                .px(px(5.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(Palette::hover_bg())
                                                        .text_color(Palette::text())
                                                })
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next =
                                                        (this.preview_time_secs + 5.0).min(dur);
                                                    this.seek_inline_preview(
                                                        jid_fwd.clone(),
                                                        sp_fwd.clone(),
                                                        next,
                                                        dur,
                                                        cx,
                                                    );
                                                }))
                                                .child("+5s"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .pl(px(4.0))
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "{} / {}",
                                                format_duration(Some(cur_t)),
                                                format_duration(Some(dur))
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .gap(px(2.0))
                                    .when(use_mpv, |el| {
                                        el.child(
                                            div()
                                                .id("btn-inline-mute")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(if muted {
                                                    Palette::warn_soft()
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.preview_muted = !this.preview_muted;
                                                    this.ui_settings.preview_muted =
                                                        this.preview_muted;
                                                    let _ = this
                                                        .backend
                                                        .save_ui_settings(&this.ui_settings);
                                                    if let Some(ref mpv) = this.mpv_player {
                                                        mpv.set_muted(this.preview_muted);
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(lucide_icon(
                                                    if muted {
                                                        IconName::VolumeX
                                                    } else {
                                                        IconName::Volume2
                                                    },
                                                    13.0,
                                                    if muted {
                                                        Palette::warn()
                                                    } else {
                                                        Palette::muted()
                                                    },
                                                )),
                                        )
                                    })
                                    .when(!is_mock, |el| {
                                        el.child(
                                            div()
                                                .id("btn-inline-open-ext")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Err(err) = this
                                                        .backend
                                                        .open_in_default_player(&sp_ext)
                                                    {
                                                        this.status_message = Some(err);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(lucide_icon(
                                                    IconName::ExternalLink,
                                                    12.5,
                                                    Palette::muted(),
                                                )),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("btn-toggle-inline-preview")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_settings.show_inline_preview = false;
                                                this.persist_settings();
                                                this.sync_inline_preview_for_selected(cx);
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(
                                                IconName::EyeOff,
                                                12.5,
                                                Palette::muted(),
                                            )),
                                    ),
                            ),
                    ),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let active_mode = active_tab
            .as_ref()
            .map(|t| t.tab_type)
            .unwrap_or(TabType::Encode);
        let selected_job = self
            .selected_job_index
            .and_then(|ix| self.active_rows()?.get(ix))
            .or_else(|| {
                let first_ix = *self.cached_filtered_indices.first()?;
                self.active_rows()?.get(first_ix)
            })
            .cloned();

        let (tab_left_label, tab_right_label) = match active_mode {
            TabType::Encode => ("Queue Setup", "Preview"),
            TabType::Explore => ("Triage Setup", "Preview"),
            TabType::Organize => ("Organize Setup", "Preview"),
            TabType::Repair => ("Repair Setup", "Diagnosis"),
        };

        div()
            .flex()
            .flex_col()
            .w(px(336.0))
            .h_full()
            .bg(Palette::surface())
            .border_l_1()
            .border_color(Palette::border())
            .child(
                div()
                    .p(px(10.0))
                    .border_b_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .gap(px(4.0))
                            .p(px(3.0))
                            .rounded(px(8.0))
                            .bg(Palette::seg_track())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .id("sb-setup")
                                    .flex_1()
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(if self.sidebar_tab == SidebarTab::Setup {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if self.sidebar_tab == SidebarTab::Setup {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(self.sidebar_tab != SidebarTab::Setup, |el| {
                                        el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sidebar_tab = SidebarTab::Setup;
                                        cx.notify();
                                    }))
                                    .child(tab_left_label),
                            )
                            .child(
                                div()
                                    .id("sb-job")
                                    .flex_1()
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(if self.sidebar_tab == SidebarTab::JobDetails {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if self.sidebar_tab == SidebarTab::JobDetails {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(self.sidebar_tab != SidebarTab::JobDetails, |el| {
                                        el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sidebar_tab = SidebarTab::JobDetails;
                                        this.sync_inline_preview_for_selected(cx);
                                        cx.notify();
                                    }))
                                    .child(tab_right_label),
                            )
                            .when(active_mode == TabType::Organize, |el| {
                                el.child(
                                    div()
                                        .id("sb-settings")
                                        .flex_1()
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .flex()
                                        .justify_center()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .bg(if self.sidebar_tab == SidebarTab::Settings {
                                            Palette::seg_active()
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .text_color(if self.sidebar_tab == SidebarTab::Settings {
                                            Palette::text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .when(self.sidebar_tab != SidebarTab::Settings, |el| {
                                            el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sidebar_tab = SidebarTab::Settings;
                                            cx.notify();
                                        }))
                                        .child("Settings"),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                div()
                    .id("sidebar-scroll")
                    .flex()
                    .flex_col()
                    .size_full()
                    .p(px(12.0))
                    .gap(px(10.0))
                    // ──────────────────────────────────────────────────────────────
                    // TAB 1: MODE-SPECIFIC SETUP PANEL
                    // ──────────────────────────────────────────────────────────────
                    .when(
                        self.sidebar_tab == SidebarTab::Setup && active_mode == TabType::Encode,
                        |el| self.render_encode_setup_panel(el, active_tab.clone(), cx),
                    )
                    .when(
                        self.sidebar_tab == SidebarTab::Setup && active_mode == TabType::Explore,
                        |el| self.render_explore_setup_panel(el, cx),
                    )
                    .when(
                        self.sidebar_tab == SidebarTab::Setup && active_mode == TabType::Organize,
                        |el| self.render_organize_setup_real(el, active_tab.clone(), cx),
                    )
                    .when(
                        self.sidebar_tab == SidebarTab::Setup && active_mode == TabType::Repair,
                        |el| self.render_repair_setup_real(el, active_tab.clone(), cx),
                    )
                    // ──────────────────────────────────────────────────────────────
                    // TAB 2: MODE-SPECIFIC DETAIL / INSPECTOR PANEL
                    // ──────────────────────────────────────────────────────────────
                    .when(self.sidebar_tab == SidebarTab::JobDetails, |el| {
                        self.render_mode_detail_panel(el, active_mode, active_tab, selected_job, cx)
                    })
                    // ──────────────────────────────────────────────────────────────
                    // TAB 3: CONTEXTUAL GLOBAL SETTINGS (ORGANIZE)
                    // ──────────────────────────────────────────────────────────────
                    .when(self.sidebar_tab == SidebarTab::Settings, |el| {
                        self.render_organize_settings_panel(el, cx)
                    })
                    .overflow_y_scrollbar(),
                    ),
            )
    }

    fn render_organize_settings_panel(
        &self,
        el: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ocr_eng = self.ocr_engine.clone();
        let ocr_mode = ocr_eng
            .as_ref()
            .map(|e| e.mode.as_str())
            .unwrap_or("auto");
        let ocr_label = ocr_eng
            .as_ref()
            .map(|e| e.active_engine_label.clone())
            .unwrap_or_else(|| "Checking…".to_string());
        let ocr_ai_active = ocr_eng
            .as_ref()
            .map(|e| e.active_engine == "rust_ai" || e.active_engine == "python_rapidocr")
            .unwrap_or(false);
        let models_ready = ocr_eng.as_ref().map(|e| e.rust_models_ready).unwrap_or(false);
        let models_bytes = ocr_eng.as_ref().map(|e| e.rust_models_bytes).unwrap_or(0);
        let modes = [
            ("auto", "Auto"),
            ("rust_ai", "Rust AI"),
            ("python_rapidocr", "Python"),
            ("heuristic_only", "Heuristic"),
        ];

        el.child(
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("AI OCR Engine (Global)"),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(if ocr_ai_active {
                                    Palette::ok_soft()
                                } else {
                                    Palette::surface()
                                })
                                .text_color(if ocr_ai_active {
                                    Palette::ok()
                                } else {
                                    Palette::muted()
                                })
                                .child(ocr_label),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("Native Rust AI OCR (PP-OCRv6, 50+ languages) runs locally without Python. Subtitle HTML/ASS markup is stripped automatically."),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.0))
                        .children(modes.into_iter().map(|(k, lbl)| {
                            let on = ocr_mode == k;
                            div()
                                .id(SharedString::from(format!("sb-ocr-mode-{k}")))
                                .px(px(7.0))
                                .py(px(3.0))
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
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    match this.backend.set_ocr_engine_mode(k) {
                                        Ok(st) => {
                                            this.ocr_engine = Some(st);
                                            this.ocr_download_error = None;
                                        }
                                        Err(e) => this.ocr_download_error = Some(e),
                                    }
                                    cx.notify();
                                }))
                                .child(lbl)
                        })),
                )
                .when(!models_ready, |card| {
                    card.child(
                        div()
                            .id("sb-ocr-download")
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(Palette::accent())
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::accent_fg())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.ocr_downloading {
                                    return;
                                }
                                this.ocr_downloading = true;
                                this.ocr_download_error = None;
                                cx.notify();
                                let backend = this.backend.clone();
                                cx.spawn(async move |this, cx| {
                                    let res = cx
                                        .background_executor()
                                        .spawn(async move { backend.download_ppocrv6_models() })
                                        .await;
                                    let _ = this.update(cx, |app, cx| {
                                        app.ocr_downloading = false;
                                        match res {
                                            Ok(st) => app.ocr_engine = Some(st),
                                            Err(e) => app.ocr_download_error = Some(e),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }))
                            .child(if self.ocr_downloading {
                                "Downloading PP-OCRv6…"
                            } else {
                                "Download AI OCR Models"
                            }),
                    )
                })
                .when(models_ready, |card| {
                    card.child(
                        div()
                            .text_xs()
                            .text_color(Palette::ok())
                            .child(format!("PP-OCRv6 ready ({})", format_bytes(models_bytes))),
                    )
                })
                .when_some(self.ocr_download_error.clone(), |card, err| {
                    card.child(div().text_xs().text_color(Palette::danger()).child(err))
                }),
        )
        .child(
            div()
                .id("sb-org-faces-toggle")
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    let next = !this.ui_settings.faces_enabled;
                    this.set_faces_enabled(next, cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Anonymous Face Grouping"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Opt-in local face clustering across tabs"),
                        ),
                )
                .child(render_toggle_pill(self.ui_settings.faces_enabled)),
        )
        .child(
            div()
                .id("sb-open-full-settings")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .text_xs()
                .text_color(Palette::text())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings_open = true;
                    cx.notify();
                }))
                .child(lucide_icon(IconName::Settings, 12.5, Palette::muted()))
                .child("Open Full Settings"),
        )
    }

    fn render_encode_setup_panel(
        &self,
        el: Stateful<Div>,
        active_tab: Option<QueueTab>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(tab) = active_tab else {
            return el.child(
                div()
                    .text_xs()
                    .text_color(Palette::muted())
                    .child("Loading workspace configuration…"),
            );
        };

        let recipe = tab.recipe.clone();
        let output = tab.output_config.clone();
        let is_remux = recipe.family == PresetFamily::Remux;
        let is_av1 = recipe.codec == VideoCodec::Av1;
        let crf_max = if is_av1 { 63u32 } else { 51u32 };
        let replacing = output.mode == OutputMode::ReplaceOriginal;

        let efforts: [(&str, &str); 4] = if is_av1 {
            [("6", "P6"), ("5", "P5"), ("4", "P4"), ("3", "P3")]
        } else {
            [
                ("medium", "Medium"),
                ("slow", "Slow"),
                ("slower", "Slower"),
                ("veryslow", "Veryslow"),
            ]
        };

        let profiles = self
            .meta
            .as_ref()
            .map(|m| m.profiles.clone())
            .unwrap_or_default();
        let named_presets = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.clone())
            .unwrap_or_default();
        let volume = self.meta.as_ref().and_then(|m| m.volumes.first().cloned());
        let disk_ratio = volume
            .as_ref()
            .filter(|v| v.total_bytes > 0)
            .map(|v| {
                let used = v.total_bytes.saturating_sub(v.free_bytes) as f32;
                (used / v.total_bytes as f32).clamp(0.04, 1.0)
            })
            .unwrap_or(0.0);
        let waiting_count = self.cached_ready_count;

        let cleanup_hint = match tab.cleanup_policy {
            CleanupPolicy::TrashAfterEachFile => {
                "Auto-moves verified originals to OS Trash after each encode"
            }
            CleanupPolicy::ReviewAfterCompletion => {
                "Keeps source files and prompts you to compare & clean up later"
            }
            CleanupPolicy::KeepOriginals => "Keeps source files untouched on disk",
        };
        let prio_label = match tab.priority {
            ProcessPriority::Background => "Background",
            ProcessPriority::BelowNormal => "Below Normal",
            ProcessPriority::Normal => "Normal",
        };
        let advanced_summary = format!(
            "{} · {} · {}",
            prio_label,
            if tab.keep_awake {
                "Keep awake"
            } else {
                "Allow sleep"
            },
            if tab.error_policy == ErrorPolicy::Continue {
                "Continue on error"
            } else {
                "Pause on error"
            }
        );

        let help_crf = self.setup_help_open.contains("crf");
        let help_effort = self.setup_help_open.contains("effort");
        let help_tune = self.setup_help_open.contains("tune");
        let help_tenbit = self.setup_help_open.contains("tenbit");
        let help_flags = self.setup_help_open.contains("flags");
        let help_tmpl = self.setup_help_open.contains("tmpl");

        let help_btn = |id: &'static str, key: &'static str, open: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .w(px(15.0))
                .h(px(15.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_xs()
                .bg(if open {
                    Palette::accent_soft()
                } else {
                    Palette::surface()
                })
                .border_1()
                .border_color(if open {
                    Palette::accent_border()
                } else {
                    Palette::border()
                })
                .text_color(if open {
                    Palette::accent_text()
                } else {
                    Palette::muted()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.setup_help_open.remove(key) {
                        this.setup_help_open.insert(key);
                    }
                    cx.notify();
                }))
                .child("?")
        };

        let tab_reset = tab.clone();
        let tab_arch = tab.clone();
        let tab_remux = tab.clone();
        let tab_hevc = tab.clone();
        let tab_av1 = tab.clone();
        let tab_mkv = tab.clone();
        let tab_mp4 = tab.clone();
        let tab_bal = tab.clone();
        let tab_best = tab.clone();
        let tab_anime = tab.clone();
        let tab_10bit = tab.clone();
        let tab_clr_flags = tab.clone();
        let tab_out_folder = tab.clone();
        let tab_out_replace = tab.clone();
        let tab_reset_dest = tab.clone();
        let tab_choose_dest = tab.clone();
        let tab_rep_cmp = tab.clone();
        let tab_rep_auto = tab.clone();
        let tab_min_sav_tog = tab.clone();
        let tab_pct_dec = tab.clone();
        let tab_pct_inc = tab.clone();
        let tab_mb_dec = tab.clone();
        let tab_mb_inc = tab.clone();
        let tab_sav_50 = tab.clone();
        let tab_sav_5 = tab.clone();
        let tab_rec = tab.clone();
        let tab_awake = tab.clone();
        let tab_decode = tab.clone();
        let qid_apply_waiting = tab.id.clone();
        let qid_cycle_profile = tab.id.clone();
        let current_pid = tab.profile_id.clone();
        let profiles_cycle = profiles.clone();

        el
            // 1. Workflow Profile Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(7.0))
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
                            .min_w_0()
                            .gap(px(6.0))
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .whitespace_nowrap()
                                    .child("Workflow Profile"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .when(waiting_count > 0, |row| {
                                        row.child(
                                            div()
                                                .id("btn-apply-waiting")
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded_full()
                                                .cursor_pointer()
                                                .whitespace_nowrap()
                                                .bg(Palette::accent_soft())
                                                .border_1()
                                                .border_color(Palette::accent_border())
                                                .text_color(Palette::accent_text())
                                                .font_weight(FontWeight::MEDIUM)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    match this
                                                        .backend
                                                        .apply_recipe_to_waiting_jobs(&qid_apply_waiting)
                                                    {
                                                        Ok(n) => {
                                                            this.status_message = Some(format!(
                                                                "Applied queue settings to {n} waiting item(s)."
                                                            ));
                                                            this.reload_meta_only(cx);
                                                        }
                                                        Err(e) => {
                                                            this.status_message = Some(e);
                                                            cx.notify();
                                                        }
                                                    }
                                                }))
                                                .child(format!("Apply to Waiting ({waiting_count})")),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("btn-save-profile")
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .whitespace_nowrap()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_color(Palette::accent_text())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_save_name_modal(SaveNameKind::Profile, window, cx);
                                            }))
                                            .child("+ Save Profile"),
                                    )
                                    .when_some(tab.profile_id.clone(), |d, pid_del| {
                                        d.child(
                                            div()
                                                .id("btn-del-profile")
                                                .p(px(3.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let _ = this.backend.delete_profile(&pid_del);
                                                    this.set_status("Deleted workflow profile.");
                                                    this.reload_meta_only(cx);
                                                }))
                                                .child(lucide_icon(IconName::Trash, 11.0, Palette::danger())),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("sel-workflow-profile")
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(Palette::canvas())
                            .border_1()
                            .border_color(Palette::border())
                            .hover(|s| s.border_color(Palette::accent_border()))
                            .text_xs()
                            .text_color(Palette::text())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if profiles_cycle.is_empty() {
                                    this.status_message = Some(
                                        "No saved Workflow Profiles yet — using Custom / Queue Settings."
                                            .to_string(),
                                    );
                                    cx.notify();
                                    return;
                                }
                                let next_pid: Option<&str> = match current_pid.as_deref() {
                                    None => profiles_cycle.first().map(|p| p.id.as_str()),
                                    Some(cur) => {
                                        let idx = profiles_cycle.iter().position(|p| p.id == cur);
                                        idx.and_then(|i| profiles_cycle.get(i + 1))
                                            .map(|p| p.id.as_str())
                                    }
                                };
                                if let Ok(updated) = this
                                    .backend
                                    .apply_profile_to_queue(&qid_cycle_profile, next_pid)
                                {
                                    let max_c = updated.recipe.codec.crf_range().1 as f32;
                                    this.crf_slider.update(cx, |st, cx| {
                                        st.set_range_and_value(
                                            0.0,
                                            max_c,
                                            updated.recipe.crf as f32,
                                            cx,
                                        );
                                    });
                                    this.reload_meta_only(cx);
                                }
                            }))
                            .child(
                                tab.profile_name
                                    .clone()
                                    .unwrap_or_else(|| "Custom / Queue Settings".to_string()),
                            )
                            .child(lucide_icon(IconName::ChevronDown, 12.5, Palette::muted())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child(if waiting_count > 0 {
                                "Updates already-queued waiting items"
                            } else {
                                "Used automatically when adding to Queue"
                            }),
                    ),
            )
            // 2. Encoding Recipe Card
            .child(
                div()
                    .flex()
                    .flex_col()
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
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Encoding Recipe"),
                            )
                            .when(recipe.is_custom, |row| {
                                row.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(Palette::warn_soft())
                                                .text_color(Palette::warn())
                                                .child("Custom"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-reset-recipe")
                                                .cursor_pointer()
                                                .text_color(Palette::accent_text())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = tab_reset.clone();
                                                    next.recipe = EncodeRecipe::default_for(
                                                        next.recipe.family,
                                                        next.recipe.variant,
                                                        next.recipe.codec,
                                                        next.recipe.container,
                                                    );
                                                    let max_c =
                                                        next.recipe.codec.crf_range().1 as f32;
                                                    let crf_v = next.recipe.crf as f32;
                                                    if this.backend.update_queue_tab(&next).is_ok() {
                                                        this.crf_slider.update(cx, |st, cx| {
                                                            st.set_range_and_value(
                                                                0.0, max_c, crf_v, cx,
                                                            );
                                                        });
                                                        this.reload_meta_only(cx);
                                                    }
                                                }))
                                                .child("Reset"),
                                        ),
                                )
                            }),
                    )
                    // Mode: Archive | Remux
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(div().text_xs().text_color(Palette::muted()).child("Mode"))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(3.0))
                                    .p(px(2.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::seg_track())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .id("seg-mode-archive")
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(if !is_remux {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .bg(if !is_remux {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if !is_remux {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .when(is_remux, |d| {
                                                d.hover(|s| {
                                                    s.bg(Palette::hover_bg())
                                                        .text_color(Palette::text())
                                                })
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_arch.clone();
                                                next.recipe = EncodeRecipe::default_for(
                                                    PresetFamily::Archive,
                                                    next.recipe.variant,
                                                    next.recipe.codec,
                                                    next.recipe.container,
                                                );
                                                let max_c =
                                                    next.recipe.codec.crf_range().1 as f32;
                                                let crf_v = next.recipe.crf as f32;
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.crf_slider.update(cx, |st, cx| {
                                                        st.set_range_and_value(
                                                            0.0, max_c, crf_v, cx,
                                                        );
                                                    });
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child("Archive"),
                                    )
                                    .child(
                                        div()
                                            .id("seg-mode-remux")
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(if is_remux {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .bg(if is_remux {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if is_remux {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .when(!is_remux, |d| {
                                                d.hover(|s| {
                                                    s.bg(Palette::hover_bg())
                                                        .text_color(Palette::text())
                                                })
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_remux.clone();
                                                next.recipe = EncodeRecipe::default_for(
                                                    PresetFamily::Remux,
                                                    next.recipe.variant,
                                                    next.recipe.codec,
                                                    next.recipe.container,
                                                );
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child("Remux"),
                                    ),
                            ),
                    )
                    // Encode-only controls (hidden when Mode == Remux, matching Tauri QueueSetup)
                    .when(!is_remux, |card| {
                        let tune_opts: [(Option<&str>, &str); 4] = [
                            (None, "Default"),
                            (Some("animation"), "Anime"),
                            (Some("grain"), "Film / Grain"),
                            (Some("fastdecode"), "Fast Decode"),
                        ];
                        let aq_opts: [(Option<u8>, &str); 3] = [
                            (None, "Default"),
                            (Some(3), "AQ 3: Dark/Flat"),
                            (Some(1), "AQ 1: Uniform"),
                        ];
                        let flag_presets: [(&str, &str); 3] = [
                            ("1080p", r#"-vf "scale=-2:1080""#),
                            ("Deblock", r#"-x265-params "deblock=-1,-1""#),
                            ("128k AAC", "-c:a aac -b:a 128k"),
                        ];

                        card
                            // Codec + Container side-by-side
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Codec"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(2.0))
                                                    .p(px(2.0))
                                                    .rounded(px(7.0))
                                                    .bg(Palette::seg_track())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .child(
                                                        div()
                                                            .id("seg-hevc")
                                                            .flex_1()
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .flex()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(if !is_av1 {
                                                                Palette::seg_active()
                                                            } else {
                                                                rgba(0x00000000)
                                                            })
                                                            .text_color(if !is_av1 {
                                                                Palette::text()
                                                            } else {
                                                                Palette::muted()
                                                            })
                                                            .when(is_av1, |d| {
                                                                d.hover(|s| {
                                                                    s.bg(Palette::hover_bg())
                                                                        .text_color(Palette::text())
                                                                })
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let mut next = tab_hevc.clone();
                                                                    next.recipe =
                                                                        EncodeRecipe::default_for(
                                                                            next.recipe.family,
                                                                            next.recipe.variant,
                                                                            VideoCodec::Hevc,
                                                                            next.recipe.container,
                                                                        );
                                                                    let crf_v =
                                                                        next.recipe.crf as f32;
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.crf_slider.update(
                                                                            cx,
                                                                            |st, cx| {
                                                                                st.set_range_and_value(
                                                                                    0.0, 51.0,
                                                                                    crf_v, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                },
                                                            ))
                                                            .child("HEVC"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("seg-av1")
                                                            .flex_1()
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .flex()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(if is_av1 {
                                                                Palette::seg_active()
                                                            } else {
                                                                rgba(0x00000000)
                                                            })
                                                            .text_color(if is_av1 {
                                                                Palette::text()
                                                            } else {
                                                                Palette::muted()
                                                            })
                                                            .when(!is_av1, |d| {
                                                                d.hover(|s| {
                                                                    s.bg(Palette::hover_bg())
                                                                        .text_color(Palette::text())
                                                                })
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let mut next = tab_av1.clone();
                                                                    next.recipe =
                                                                        EncodeRecipe::default_for(
                                                                            next.recipe.family,
                                                                            next.recipe.variant,
                                                                            VideoCodec::Av1,
                                                                            next.recipe.container,
                                                                        );
                                                                    let crf_v =
                                                                        next.recipe.crf as f32;
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.crf_slider.update(
                                                                            cx,
                                                                            |st, cx| {
                                                                                st.set_range_and_value(
                                                                                    0.0, 63.0,
                                                                                    crf_v, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                },
                                                            ))
                                                            .child("AV1"),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Container"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(2.0))
                                                    .p(px(2.0))
                                                    .rounded(px(7.0))
                                                    .bg(Palette::seg_track())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .child(
                                                        div()
                                                            .id("seg-mkv")
                                                            .flex_1()
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .flex()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(
                                                                if recipe.container
                                                                    == ContainerFormat::Mkv
                                                                {
                                                                    Palette::seg_active()
                                                                } else {
                                                                    rgba(0x00000000)
                                                                },
                                                            )
                                                            .text_color(
                                                                if recipe.container
                                                                    == ContainerFormat::Mkv
                                                                {
                                                                    Palette::text()
                                                                } else {
                                                                    Palette::muted()
                                                                },
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let mut next = tab_mkv.clone();
                                                                    next.recipe.container =
                                                                        ContainerFormat::Mkv;
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                },
                                                            ))
                                                            .child("MKV"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("seg-mp4")
                                                            .flex_1()
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .flex()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(
                                                                if recipe.container
                                                                    == ContainerFormat::Mp4
                                                                {
                                                                    Palette::seg_active()
                                                                } else {
                                                                    rgba(0x00000000)
                                                                },
                                                            )
                                                            .text_color(
                                                                if recipe.container
                                                                    == ContainerFormat::Mp4
                                                                {
                                                                    Palette::text()
                                                                } else {
                                                                    Palette::muted()
                                                                },
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let mut next = tab_mp4.clone();
                                                                    next.recipe.container =
                                                                        ContainerFormat::Mp4;
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                },
                                                            ))
                                                            .child("MP4"),
                                                    ),
                                            ),
                                    ),
                            )
                            // Preset Tier: Balanced | Best
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Preset Tier"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(3.0))
                                            .p(px(2.0))
                                            .rounded(px(7.0))
                                            .bg(Palette::seg_track())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .child(
                                                div()
                                                    .id("seg-tier-balanced")
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(
                                                        if recipe.variant == PresetVariant::Balanced
                                                        {
                                                            Palette::seg_active()
                                                        } else {
                                                            rgba(0x00000000)
                                                        },
                                                    )
                                                    .text_color(
                                                        if recipe.variant == PresetVariant::Balanced
                                                        {
                                                            Palette::text()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = tab_bal.clone();
                                                        next.recipe = EncodeRecipe::default_for(
                                                            next.recipe.family,
                                                            PresetVariant::Balanced,
                                                            next.recipe.codec,
                                                            next.recipe.container,
                                                        );
                                                        let max_c =
                                                            next.recipe.codec.crf_range().1 as f32;
                                                        let crf_v = next.recipe.crf as f32;
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.crf_slider.update(cx, |st, cx| {
                                                                st.set_range_and_value(
                                                                    0.0, max_c, crf_v, cx,
                                                                );
                                                            });
                                                            this.reload_meta_only(cx);
                                                        }
                                                    }))
                                                    .child("Balanced"),
                                            )
                                            .child(
                                                div()
                                                    .id("seg-tier-best")
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if recipe.variant == PresetVariant::Best {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(
                                                        if recipe.variant == PresetVariant::Best {
                                                            Palette::text()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = tab_best.clone();
                                                        next.recipe = EncodeRecipe::default_for(
                                                            next.recipe.family,
                                                            PresetVariant::Best,
                                                            next.recipe.codec,
                                                            next.recipe.container,
                                                        );
                                                        let max_c =
                                                            next.recipe.codec.crf_range().1 as f32;
                                                        let crf_v = next.recipe.crf as f32;
                                                        if this
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            this.crf_slider.update(cx, |st, cx| {
                                                                st.set_range_and_value(
                                                                    0.0, max_c, crf_v, cx,
                                                                );
                                                            });
                                                            this.reload_meta_only(cx);
                                                        }
                                                    }))
                                                    .child("Best"),
                                            ),
                                    ),
                            )
                            // Constant Quality (CRF 0–51 / 0–63)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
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
                                                    .gap(px(5.0))
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "Constant Quality (CRF 0–{crf_max})"
                                                    ))
                                                    .child(help_btn(
                                                        "help-btn-crf",
                                                        "crf",
                                                        help_crf,
                                                        cx,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded(px(6.0))
                                                    .bg(Palette::canvas())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child(format!("{}", recipe.crf)),
                                            ),
                                    )
                                    .child(self.crf_slider.clone())
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Higher quality")
                                            .child("Smaller file"),
                                    )
                                    .when(help_crf, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child(if is_av1 {
                                                    "AV1 (SVT-AV1) CRF guide: 20–24 Archival · 25–29 Balanced · 30–34 Compact"
                                                } else {
                                                    "HEVC (x265) CRF guide: 16–18 Archival · 19–21 Balanced · 22–24 Compact"
                                                }),
                                        )
                                    }),
                            )
                            // Encoding Effort 4-segment bar (exact Tauri HEVC & AV1 keys)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Encoding Effort")
                                            .child(help_btn(
                                                "help-btn-effort",
                                                "effort",
                                                help_effort,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(2.0))
                                            .p(px(2.0))
                                            .rounded(px(7.0))
                                            .bg(Palette::seg_track())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .children(efforts.into_iter().map(|(val, lbl)| {
                                                let active =
                                                    recipe.effort.eq_ignore_ascii_case(val);
                                                let tab_e = tab.clone();
                                                let val_s = val.to_string();
                                                div()
                                                    .id(SharedString::from(format!("eff-{val}")))
                                                    .flex_1()
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .flex()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if active {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if active {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .when(!active, |d| {
                                                        d.hover(|s| {
                                                            s.bg(Palette::hover_bg())
                                                                .text_color(Palette::text())
                                                        })
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let mut next = tab_e.clone();
                                                            next.recipe.effort = val_s.clone();
                                                            if this
                                                                .backend
                                                                .update_queue_tab(&next)
                                                                .is_ok()
                                                            {
                                                                this.reload_meta_only(cx);
                                                            }
                                                        },
                                                    ))
                                                    .child(lbl)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Faster encode")
                                            .child("Smaller file (more CPU time)"),
                                    )
                                    .when(help_effort, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child(if is_av1 {
                                                    "At the same CRF, lower P-presets spend more CPU time for smaller files (P6 fastest → P3 maximum savings)."
                                                } else {
                                                    "At the same CRF, slower presets spend more CPU time for smaller files (Medium fastest → Veryslow maximum savings)."
                                                }),
                                        )
                                    }),
                            )
                            // Fine-Tuning (HEVC only: Anime Preset + Content Tune + AQ Mode)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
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
                                                    .gap(px(5.0))
                                                    .text_color(Palette::muted())
                                                    .child("Fine-Tuning")
                                                    .child(help_btn(
                                                        "help-btn-tune",
                                                        "tune",
                                                        help_tune,
                                                        cx,
                                                    )),
                                            )
                                            .when(!is_av1, |row| {
                                                row.child(
                                                    div()
                                                        .id("btn-anime-preset-quick")
                                                        .px(px(8.0))
                                                        .py(px(2.0))
                                                        .rounded_full()
                                                        .cursor_pointer()
                                                        .bg(Palette::accent_soft())
                                                        .border_1()
                                                        .border_color(Palette::accent_border())
                                                        .text_color(Palette::accent_text())
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_anime.clone();
                                                                next.recipe.codec =
                                                                    VideoCodec::Hevc;
                                                                next.recipe.tune =
                                                                    Some("animation".to_string());
                                                                next.recipe.ten_bit = true;
                                                                next.recipe.aq_mode = Some(3);
                                                                if next.recipe.crf > 21 {
                                                                    next.recipe.crf = 19;
                                                                }
                                                                let crf_v = next.recipe.crf as f32;
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.crf_slider.update(
                                                                        cx,
                                                                        |st, cx| {
                                                                            st.set_range_and_value(
                                                                                0.0, 51.0, crf_v,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    this.status_message = Some(
                                                                        "Applied Anime 10-bit HEVC tuning."
                                                                            .to_string(),
                                                                    );
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child("Anime Preset"),
                                                )
                                            }),
                                    )
                                    .when(is_av1, |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Content Tune & AQ Mode apply to HEVC (x265) only."),
                                        )
                                    })
                                    .when(!is_av1, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(4.0))
                                                .children(tune_opts.into_iter().map(
                                                    |(val, lbl)| {
                                                        let on = recipe.tune.as_deref() == val;
                                                        let tab_t = tab.clone();
                                                        let val_o = val.map(str::to_string);
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "tune-{}",
                                                                val.unwrap_or("default")
                                                            )))
                                                            .px(px(7.0))
                                                            .py(px(3.0))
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
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let mut next = tab_t.clone();
                                                                    next.recipe.tune =
                                                                        val_o.clone();
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                },
                                                            ))
                                                            .child(format!("Tune: {lbl}"))
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(4.0))
                                                .children(aq_opts.into_iter().map(
                                                    |(val, lbl)| {
                                                        let on = recipe.aq_mode == val;
                                                        let tab_a = tab.clone();
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "aq-{}",
                                                                val.map(|v| v.to_string())
                                                                    .unwrap_or_else(|| {
                                                                        "default".to_string()
                                                                    })
                                                            )))
                                                            .px(px(7.0))
                                                            .py(px(3.0))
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
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let mut next = tab_a.clone();
                                                                    next.recipe.aq_mode = val;
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                },
                                                            ))
                                                            .child(lbl)
                                                    },
                                                )),
                                        )
                                    })
                                    .when(help_tune, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("HEVC Fine-Tuning: Animation (-tune animation) preserves flat cel art & crisp lines; AQ 3 (aq-mode=3) allocates extra bits to dark shadows to prevent banding; Film/Grain keeps organic grain."),
                                        )
                                    }),
                            )
                            // 10-bit Color Depth toggle
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .id("toggle-10bit")
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .pt(px(2.0))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_10bit.clone();
                                                next.recipe.ten_bit = !next.recipe.ten_bit;
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(5.0))
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Palette::text())
                                                            .child("10-bit Color Depth")
                                                            .child(help_btn(
                                                                "help-btn-tenbit",
                                                                "tenbit",
                                                                help_tenbit,
                                                                cx,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child("On by default (HEVC Main 10 & AV1)"),
                                                    ),
                                            )
                                            .child(render_toggle_pill(recipe.ten_bit)),
                                    )
                                    .when(help_tenbit, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("On: 10-bit (yuv420p10le) gives smoother gradients and less banding (~15-25% slower). Off: 8-bit (yuv420p) for faster encodes and legacy players."),
                                        )
                                    }),
                            )
                            // Custom FFmpeg Flags
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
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
                                                    .gap(px(5.0))
                                                    .text_color(Palette::muted())
                                                    .child("Custom FFmpeg Flags")
                                                    .child(help_btn(
                                                        "help-btn-flags",
                                                        "flags",
                                                        help_flags,
                                                        cx,
                                                    )),
                                            )
                                            .when(
                                                recipe
                                                    .custom_flags
                                                    .as_deref()
                                                    .map(|s| !s.trim().is_empty())
                                                    .unwrap_or(false),
                                                |row| {
                                                    row.child(
                                                        div()
                                                            .id("btn-clr-custom-flags")
                                                            .cursor_pointer()
                                                            .text_color(Palette::accent_text())
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let mut next =
                                                                        tab_clr_flags.clone();
                                                                    next.recipe.custom_flags = None;
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                },
                                                            ))
                                                            .child("Clear"),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(5.0))
                                            .rounded(px(6.0))
                                            .bg(Palette::canvas())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(if recipe.custom_flags.is_some() {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .child(
                                                recipe
                                                    .custom_flags
                                                    .clone()
                                                    .unwrap_or_else(|| "None (using recipe defaults)".to_string()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(4.0))
                                            .children(flag_presets.into_iter().map(
                                                |(lbl, flg)| {
                                                    let on = recipe
                                                        .custom_flags
                                                        .as_deref()
                                                        .map(|s| s.contains(flg))
                                                        .unwrap_or(false);
                                                    let tab_f = tab.clone();
                                                    let flg_s = flg.to_string();
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "cflg-{lbl}"
                                                        )))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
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
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_f.clone();
                                                                if on {
                                                                    next.recipe.custom_flags = None;
                                                                } else {
                                                                    next.recipe.custom_flags =
                                                                        Some(flg_s.clone());
                                                                }
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child(format!("+ {lbl}"))
                                                },
                                            )),
                                    )
                                    .when(help_flags, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Appended to the FFmpeg output command for this queue (saved with queue profiles and presets)."),
                                        )
                                    }),
                            )
                            // Saved Presets (+ Save Preset & Delete)
                            .child({
                                let qid_pr = tab.id.clone();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child("Saved Presets"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-save-named-preset")
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_color(Palette::accent_text())
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.open_save_name_modal(SaveNameKind::Preset, window, cx);
                                                    }))
                                                    .child("+ Save Preset"),
                                            ),
                                    )
                                    .when(!named_presets.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(4.0))
                                                .children(named_presets.into_iter().map(|pr| {
                                                    let on = recipe.preset_name.as_deref()
                                                        == Some(pr.name.as_str());
                                                    let qid_p = qid_pr.clone();
                                                    let pid = pr.id.clone();
                                                    let pid_del = pr.id.clone();
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "preset-{}",
                                                            pr.id
                                                        )))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .px(px(7.0))
                                                        .py(px(3.0))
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
                                                            Palette::text()
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Ok(updated) = this
                                                                    .backend
                                                                    .apply_named_preset_to_queue(
                                                                        &qid_p, &pid,
                                                                    )
                                                                {
                                                                    let max_c = updated
                                                                        .recipe
                                                                        .codec
                                                                        .crf_range()
                                                                        .1
                                                                        as f32;
                                                                    this.crf_slider.update(
                                                                        cx,
                                                                        |st, cx| {
                                                                            st.set_range_and_value(
                                                                                0.0,
                                                                                max_c,
                                                                                updated.recipe.crf
                                                                                    as f32,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child(pr.name)
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("del-pr-{pid_del}")))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    let _ = this.backend.delete_named_preset(&pid_del);
                                                                    this.reload_meta_only(cx);
                                                                }))
                                                                .child(lucide_icon(IconName::X, 10.0, Palette::muted())),
                                                        )
                                                })),
                                        )
                                    })
                            })
                    }),
            )
            // 3. Encoded File Location & Storage Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(9.0))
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
                            .child("Encoded File Location & Storage"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Where to Put Encoded Files"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(3.0))
                                    .p(px(2.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::seg_track())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .id("seg-out-folder")
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if !replacing {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if !replacing {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_out_folder.clone();
                                                next.output_config.mode =
                                                    OutputMode::TemplateFolder;
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child("Save to Folder"),
                                    )
                                    .child(
                                        div()
                                            .id("seg-out-replace")
                                            .flex_1()
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if replacing {
                                                Palette::seg_active()
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_color(if replacing {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_out_replace.clone();
                                                next.output_config.mode =
                                                    OutputMode::ReplaceOriginal;
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child("Replace Original"),
                                    ),
                            ),
                    )
                    .when(!replacing, |card| {
                        let tmpl_presets: [(Option<&str>, &str); 3] = [
                            (None, "Default"),
                            (
                                Some("$sourceFolder/encoded/$sourceFileName"),
                                "$sourceFolder/encoded",
                            ),
                            (
                                Some("$sourceFilePath/../${sourceFileNameStem}.encoded.${ext}"),
                                "../*.encoded",
                            ),
                        ];
                        card
                            // Base Folder + Change + Reset
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .text_xs()
                                                    .child(
                                                        div()
                                                            .text_color(Palette::muted())
                                                            .child("Base Folder"),
                                                    )
                                                    .when(tab.destination_root.is_some(), |row| {
                                                        row.child(
                                                            div()
                                                                .id("btn-reset-dest-root")
                                                                .cursor_pointer()
                                                                .text_color(Palette::accent_text())
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let mut next =
                                                                            tab_reset_dest.clone();
                                                                        next.destination_root =
                                                                            None;
                                                                        if this
                                                                            .backend
                                                                            .update_queue_tab(&next)
                                                                            .is_ok()
                                                                        {
                                                                            this.reload_meta_only(
                                                                                cx,
                                                                            );
                                                                        }
                                                                    },
                                                                ))
                                                                .child("Reset"),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(
                                                        tab.destination_root
                                                            .clone()
                                                            .unwrap_or_else(|| {
                                                                "Same folder as source".to_string()
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("btn-choose-dest-folder")
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |_this, _, _, cx| {
                                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                                    files: false,
                                                    directories: true,
                                                    multiple: false,
                                                    prompt: Some(
                                                        "Choose Encoded Output Folder".into(),
                                                    ),
                                                });
                                                let tab_bg = tab_choose_dest.clone();
                                                cx.spawn(async move |this, cx| {
                                                    let Ok(Ok(Some(paths))) = rx.await else {
                                                        return;
                                                    };
                                                    let Some(first) = paths.first() else {
                                                        return;
                                                    };
                                                    let chosen =
                                                        first.to_string_lossy().to_string();
                                                    let _ = this.update(cx, |app, cx| {
                                                        let mut next = tab_bg.clone();
                                                        next.destination_root = Some(chosen);
                                                        if app
                                                            .backend
                                                            .update_queue_tab(&next)
                                                            .is_ok()
                                                        {
                                                            app.reload_meta_only(cx);
                                                        }
                                                    });
                                                })
                                                .detach();
                                            }))
                                            .child("Change"),
                                    ),
                            )
                            // Path & Name Template
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Path & Name Template")
                                            .child(help_btn(
                                                "help-btn-tmpl",
                                                "tmpl",
                                                help_tmpl,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(4.0))
                                            .children(tmpl_presets.into_iter().map(
                                                |(val, lbl)| {
                                                    let on = output.path_template.as_deref() == val;
                                                    let tab_tm = tab.clone();
                                                    let val_o = val.map(str::to_string);
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "tmpl-{lbl}"
                                                        )))
                                                        .px(px(7.0))
                                                        .py(px(3.0))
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
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_tm.clone();
                                                                next.output_config.path_template =
                                                                    val_o.clone();
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child(lbl)
                                                },
                                            )),
                                    )
                                    .child(Input::new(&self.output_tmpl_input).with_size(ComponentSize::XSmall))
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(div().flex_1().child(Input::new(&self.regex_find_input).with_size(ComponentSize::XSmall)))
                                            .child(div().flex_1().child(Input::new(&self.regex_replace_input).with_size(ComponentSize::XSmall))),
                                    )
                                    .child({
                                        let tab_sv = tab.clone();
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .id("btn-apply-tmpl-regex")
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let tmpl = this.output_tmpl_input.read(cx).value().trim().to_string();
                                                        let rxf = this.regex_find_input.read(cx).value().trim().to_string();
                                                        let rxr = this.regex_replace_input.read(cx).value().to_string();
                                                        let mut next = tab_sv.clone();
                                                        next.output_config.path_template =
                                                            if tmpl.is_empty() { None } else { Some(tmpl) };
                                                        next.output_config.regex_find =
                                                            if rxf.is_empty() { None } else { Some(rxf) };
                                                        next.output_config.regex_replace =
                                                            if rxr.is_empty() { None } else { Some(rxr) };
                                                        if this.backend.update_queue_tab(&next).is_ok() {
                                                            this.set_status("Saved output template & regex rule.");
                                                            this.reload_meta_only(cx);
                                                        }
                                                    }))
                                                    .child("Apply Template / Regex"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-check-preflight")
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::accent_soft())
                                                    .border_1()
                                                    .border_color(Palette::accent_border())
                                                    .text_xs()
                                                    .text_color(Palette::accent_text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.run_active_preflight_check(cx);
                                                    }))
                                                    .child("Check Preflight"),
                                            )
                                    })
                                    .when_some(self.preflight_report.as_ref(), |d, rep| {
                                        d.child(
                                            div()
                                                .id("preflight-report-scroll")
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.0))
                                                .p(px(8.0))
                                                .max_h(px(220.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(if rep.ok { Palette::ok() } else { Palette::danger() })
                                                .text_xs()
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if rep.ok { Palette::ok() } else { Palette::danger() })
                                                        .child(if rep.ok {
                                                            format!(
                                                                "Preflight OK · {} preview(s) · {} warning(s)",
                                                                rep.previews.len(),
                                                                rep.warnings.len()
                                                            )
                                                        } else {
                                                            format!(
                                                                "{} blocking issue(s) · {} warning(s)",
                                                                rep.blocking_errors.len(),
                                                                rep.warnings.len()
                                                            )
                                                        }),
                                                )
                                                .children(rep.blocking_errors.iter().map(|e| {
                                                    div().text_color(Palette::danger()).child(e.clone())
                                                }))
                                                .children(rep.warnings.iter().map(|w| {
                                                    div().text_color(Palette::warn()).child(w.clone())
                                                }))
                                                .children(rep.previews.iter().enumerate().map(|(pi, pv)| {
                                                    div()
                                                        .id(SharedString::from(format!("pf-pv-{pi}")))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.0))
                                                        .px(px(6.0))
                                                        .py(px(3.0))
                                                        .rounded(px(5.0))
                                                        .bg(Palette::surface())
                                                        .child(
                                                            div()
                                                                .text_color(Palette::text())
                                                                .truncate()
                                                                .child(format!("{} → {}", pv.source_path, pv.destination_path)),
                                                        )
                                                        .when(
                                                            pv.collides_with_source
                                                                || pv.target_exists
                                                                || pv.trash_supported == Some(false)
                                                                || pv.error.is_some(),
                                                            |b| {
                                                                b.child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_wrap()
                                                                        .gap(px(4.0))
                                                                        .when(pv.collides_with_source, |b2| {
                                                                            b2.child(div().text_color(Palette::danger()).child("Collides w/ source"))
                                                                        })
                                                                        .when(pv.target_exists, |b2| {
                                                                            b2.child(div().text_color(Palette::warn()).child("Target exists"))
                                                                        })
                                                                        .when(pv.trash_supported == Some(false), |b2| {
                                                                            b2.child(div().text_color(Palette::warn()).child("OS Trash unsupported"))
                                                                        })
                                                                        .when_some(pv.error.as_ref(), |b2, err| {
                                                                            b2.child(div().text_color(Palette::danger()).child(err.clone()))
                                                                        }),
                                                                )
                                                            },
                                                        )
                                                }))
                                                .overflow_y_scrollbar(),
                                        )
                                    })
                                    .when(help_tmpl, |d| {
                                        d.child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::canvas())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Variables: $sourceFolder · $sourceFilePath · $sourceFileName · $sourceFileNameStem · $sourceExt · $ext · $tag · $codec · $crf · $destRoot · $relDir"),
                                        )
                                    }),
                            )
                    })
                    .when(replacing, |card| {
                        let keep_cmp =
                            output.replace_behavior == ReplaceBehavior::KeepForComparison;
                        card.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Original File Handling"),
                                )
                                .child(
                                    div()
                                        .id("rep-keep-cmp")
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if keep_cmp {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface()
                                        })
                                        .border_1()
                                        .border_color(if keep_cmp {
                                            Palette::accent_border()
                                        } else {
                                            Palette::border()
                                        })
                                        .text_color(if keep_cmp {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_rep_cmp.clone();
                                            next.output_config.replace_behavior =
                                                ReplaceBehavior::KeepForComparison;
                                            if this.backend.update_queue_tab(&next).is_ok() {
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child("Compare before deleting original (safest)"),
                                )
                                .child(
                                    div()
                                        .id("rep-auto-del")
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if !keep_cmp {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface()
                                        })
                                        .border_1()
                                        .border_color(if !keep_cmp {
                                            Palette::accent_border()
                                        } else {
                                            Palette::border()
                                        })
                                        .text_color(if !keep_cmp {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_rep_auto.clone();
                                            next.output_config.replace_behavior =
                                                ReplaceBehavior::AutoDeleteOriginal;
                                            if this.backend.update_queue_tab(&next).is_ok() {
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child("Replace & remove original after verify"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Uses fault-tolerant staged replacement: verifies new output first, backs up original before swap, and preserves staged output if anything fails."),
                                ),
                        )
                    })
                    // Free Space bar
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(div().text_color(Palette::muted()).child("Free Space"))
                                    .child(div().text_color(Palette::text()).child(
                                        match volume.as_ref() {
                                            Some(v) => format!(
                                                "{} free ({})",
                                                format_bytes(v.free_bytes),
                                                v.mount_point
                                            ),
                                            None => "Auto".to_string(),
                                        },
                                    )),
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
                                            .w(relative(disk_ratio))
                                            .rounded_full()
                                            .bg(Palette::accent()),
                                    ),
                            ),
                    ),
            )
            // 4. Originals & Decide Later Card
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
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child("Originals & Decide Later"),
                    )
                    .when(!replacing, |card| {
                        let policies = [
                            (CleanupPolicy::KeepOriginals, "Keep originals (default)"),
                            (
                                CleanupPolicy::ReviewAfterCompletion,
                                "Keep & prompt to review later",
                            ),
                            (
                                CleanupPolicy::TrashAfterEachFile,
                                "Auto-delete / Trash after verify",
                            ),
                        ];
                        card.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("After Encoding Policy"),
                                )
                                .children(policies.into_iter().map(|(pol, lbl)| {
                                    let on = tab.cleanup_policy == pol;
                                    let tab_p = tab.clone();
                                    div()
                                        .id(SharedString::from(format!("clean-{pol:?}")))
                                        .px(px(8.0))
                                        .py(px(5.0))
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
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_p.clone();
                                            next.cleanup_policy = pol;
                                            if this.backend.update_queue_tab(&next).is_ok() {
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child(lbl)
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(cleanup_hint),
                                ),
                        )
                    })
                    // Minimum savings guardrail + Tauri presets
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("toggle-min-savings")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = tab_min_sav_tog.clone();
                                        next.min_savings_enabled = !next.min_savings_enabled;
                                        if this.backend.update_queue_tab(&next).is_ok() {
                                            this.reload_meta_only(cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Minimum savings guardrail"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "Keep original if < {:.0}% or < {:.0} MB",
                                                        tab.min_savings_pct, tab.min_savings_mb
                                                    )),
                                            ),
                                    )
                                    .child(render_toggle_pill(tab.min_savings_enabled)),
                            )
                            .when(tab.min_savings_enabled, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .text_xs()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .id("btn-sav-pct-dec")
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_pct_dec.clone();
                                                                next.min_savings_pct =
                                                                    (next.min_savings_pct - 1.0)
                                                                        .max(0.0);
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child("−"),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(Palette::text())
                                                        .child(format!(
                                                            "{:.0}%",
                                                            tab.min_savings_pct
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-sav-pct-inc")
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_pct_inc.clone();
                                                                next.min_savings_pct =
                                                                    (next.min_savings_pct + 1.0)
                                                                        .min(95.0);
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child("+"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .id("btn-sav-mb-dec")
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_mb_dec.clone();
                                                                next.min_savings_mb =
                                                                    (next.min_savings_mb - 5.0)
                                                                        .max(0.0);
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child("−"),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(Palette::text())
                                                        .child(format!(
                                                            "{:.0} MB",
                                                            tab.min_savings_mb
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-sav-mb-inc")
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_mb_inc.clone();
                                                                next.min_savings_mb =
                                                                    (next.min_savings_mb + 5.0)
                                                                        .min(50000.0);
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child("+"),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(5.0))
                                    .child({
                                        let on = tab.min_savings_enabled
                                            && (tab.min_savings_pct - 5.0).abs() < 0.01
                                            && (tab.min_savings_mb - 50.0).abs() < 0.01;
                                        div()
                                            .id("preset-sav-5-50")
                                            .px(px(7.0))
                                            .py(px(3.0))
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
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_sav_50.clone();
                                                next.min_savings_enabled = true;
                                                next.min_savings_pct = 5.0;
                                                next.min_savings_mb = 50.0;
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child("Preset: 5% & 50 MB")
                                    })
                                    .child({
                                        let on = tab.min_savings_enabled
                                            && (tab.min_savings_pct - 5.0).abs() < 0.01
                                            && (tab.min_savings_mb - 5.0).abs() < 0.01;
                                        div()
                                            .id("preset-sav-5-5")
                                            .px(px(7.0))
                                            .py(px(3.0))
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
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = tab_sav_5.clone();
                                                next.min_savings_enabled = true;
                                                next.min_savings_pct = 5.0;
                                                next.min_savings_mb = 5.0;
                                                if this.backend.update_queue_tab(&next).is_ok() {
                                                    this.reload_meta_only(cx);
                                                }
                                            }))
                                            .child("Preset: 5% & 5 MB")
                                    }),
                            ),
                    ),
            )
            // 5. Overnight & System Rules (Collapsible Accordion Card)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    .child(
                        div()
                            .id("btn-toggle-advanced-rules")
                            .flex()
                            .items_center()
                            .justify_between()
                            .p(px(12.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.setup_advanced_open = !this.setup_advanced_open;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Overnight & System Rules"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child(advanced_summary),
                                    ),
                            )
                            .child(lucide_icon(
                                if self.setup_advanced_open {
                                    IconName::ChevronUp
                                } else {
                                    IconName::ChevronDown
                                },
                                13.0,
                                Palette::muted(),
                            )),
                    )
                    .when(self.setup_advanced_open, |card| {
                        let prios = [
                            (ProcessPriority::Background, "Background"),
                            (ProcessPriority::BelowNormal, "Quiet"),
                            (ProcessPriority::Normal, "Normal"),
                        ];
                        let err_policies = [
                            (ErrorPolicy::Continue, "Continue on error"),
                            (ErrorPolicy::PauseOnFirst, "Pause on first error"),
                        ];
                        card.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.0))
                                .px(px(12.0))
                                .pb(px(12.0))
                                .pt(px(2.0))
                                .border_t_1()
                                .border_color(Palette::border())
                                // CPU Priority
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("CPU Priority (applies live & next files)"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap(px(2.0))
                                                .p(px(2.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::seg_track())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .children(prios.into_iter().map(|(pr, lbl)| {
                                                    let on = tab.priority == pr;
                                                    let tab_pr = tab.clone();
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "prio-{pr:?}"
                                                        )))
                                                        .flex_1()
                                                        .py(px(4.0))
                                                        .rounded(px(5.0))
                                                        .flex()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .text_xs()
                                                        .bg(if on {
                                                            Palette::seg_active()
                                                        } else {
                                                            rgba(0x00000000)
                                                        })
                                                        .text_color(if on {
                                                            Palette::text()
                                                        } else {
                                                            Palette::muted()
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut next = tab_pr.clone();
                                                                next.priority = pr;
                                                                if this
                                                                    .backend
                                                                    .update_queue_tab(&next)
                                                                    .is_ok()
                                                                {
                                                                    this.reload_meta_only(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child(lbl)
                                                })),
                                        ),
                                )
                                // Error Policy
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Error Policy"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap(px(2.0))
                                                .p(px(2.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::seg_track())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .children(err_policies.into_iter().map(
                                                    |(ep, lbl)| {
                                                        let on = tab.error_policy == ep;
                                                        let tab_ep = tab.clone();
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "errpol-{ep:?}"
                                                            )))
                                                            .flex_1()
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .flex()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(if on {
                                                                Palette::seg_active()
                                                            } else {
                                                                rgba(0x00000000)
                                                            })
                                                            .text_color(if on {
                                                                Palette::text()
                                                            } else {
                                                                Palette::muted()
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let mut next = tab_ep.clone();
                                                                    next.error_policy = ep;
                                                                    if this
                                                                        .backend
                                                                        .update_queue_tab(&next)
                                                                        .is_ok()
                                                                    {
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                },
                                                            ))
                                                            .child(lbl)
                                                    },
                                                )),
                                        ),
                                )
                                // Toggles: Include nested subfolders, Keep computer awake, Full A/V decode verify
                                .child(
                                    div()
                                        .id("tog-recursive-import")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_rec.clone();
                                            next.recursive_import = !next.recursive_import;
                                            if this.backend.update_queue_tab(&next).is_ok() {
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(Palette::text())
                                                .child("Include nested subfolders"),
                                        )
                                        .child(render_toggle_pill(tab.recursive_import)),
                                )
                                .child(
                                    div()
                                        .id("tog-keep-awake")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_awake.clone();
                                            next.keep_awake = !next.keep_awake;
                                            if this.backend.update_queue_tab(&next).is_ok() {
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(Palette::text())
                                                .child("Keep computer awake"),
                                        )
                                        .child(render_toggle_pill(tab.keep_awake)),
                                )
                                .child(
                                    div()
                                        .id("tog-full-decode")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = tab_decode.clone();
                                            next.full_decode_verify = !next.full_decode_verify;
                                            if this.backend.update_queue_tab(&next).is_ok() {
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(Palette::text())
                                                .child("Full A/V decode verify"),
                                        )
                                        .child(render_toggle_pill(tab.full_decode_verify)),
                                ),
                        )
                    }),
            )
    }

    fn render_explore_setup_panel(
        &self,
        el: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (c_all, c_unrev, c_comp, c_prot, c_rep) = self.cached_explore_counts;
        let est_reclaim_bytes = (self.cached_total_bytes as f64 * 0.45) as u64;
        let rows_data = [
            ("Unreviewed", c_unrev, Palette::muted()),
            ("Marked to Compress", c_comp, Palette::accent_text()),
            ("Protected Originals", c_prot, Palette::warn()),
            ("Flagged for Repair", c_rep, Palette::danger()),
        ];

        el.child(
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
                        .gap(px(6.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(lucide_icon(IconName::Search, 12.5, Palette::accent_text()))
                        .child("Explore & Triage Summary"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(format!(
                            "{} total clips · {} total · est. ~{} reclaimable",
                            format_thousands(c_all),
                            format_bytes(self.cached_total_bytes),
                            format_bytes(est_reclaim_bytes)
                        )),
                )
                .children(rows_data.into_iter().map(|(lbl, cnt, col)| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(Palette::canvas())
                        .text_xs()
                        .child(div().text_color(Palette::text()).child(lbl))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(col)
                                .child(format_thousands(cnt)),
                        )
                })),
        )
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
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child("Triage Actions"),
                )
                .child(
                    div()
                        .id("exp-sb-open-stats")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .cursor_pointer()
                        .bg(Palette::accent_soft())
                        .border_1()
                        .border_color(Palette::accent_border())
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::accent_text())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.stats_view_active = !this.stats_view_active;
                            cx.notify();
                        }))
                        .child(lucide_icon(
                            IconName::ChartColumn,
                            13.0,
                            Palette::accent_text(),
                        ))
                        .child(if self.stats_view_active {
                            "Switch to Triage List"
                        } else {
                            "Open Stats & Graphs"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("Select clips and use Send (→) in the toolbar to forward decisions to a dedicated Transcode or Repair tab."),
                ),
        )
    }

    fn render_mode_detail_panel(
        &self,
        el: Stateful<Div>,
        active_mode: TabType,
        active_tab: Option<QueueTab>,
        selected_job: Option<JobRowSummary>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(job) = selected_job else {
            return el.child(
                div()
                    .text_xs()
                    .text_color(Palette::muted())
                    .child("Select a file to play it inline and inspect its streams."),
            );
        };

        let fname = job.filename_ref().to_string();
        let _dur_secs = job.duration_secs.unwrap_or(60.0);
        let codec_str = if job.video_codec.is_empty() {
            "—".to_string()
        } else {
            job.video_codec.clone()
        };

        let mut out = el.child(self.render_inline_video_player_card(&job, cx));
        let show_rel_path = !job.source_rel_path.is_empty() && job.source_rel_path != fname;
        out = out.child(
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
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(fname),
                )
                .when(show_rel_path, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child(job.source_rel_path.clone()),
                    )
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::text())
                        .child(format!(
                            "{codec_str} · {} · {} · {}",
                            job.resolution_label(),
                            format_bitrate(job.bitrate_mbps()),
                            format_bytes(job.input_bytes),
                        )),
                ),
        );

        if active_mode == TabType::Organize {
            if let Some(groups) = self
                .meta
                .as_ref()
                .and_then(|m| active_tab.as_ref().and_then(|t| m.tab_dedupe_groups.get(&t.id)))
            {
                if !groups.is_empty() {
                    let (g_idx, g) = groups
                        .iter()
                        .enumerate()
                        .find(|(_, grp)| grp.items.iter().any(|it| it.job_id == job.id))
                        .unwrap_or((0, &groups[0]));
                    out = out.child(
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
                                            .child(format!("Duplicate Group #{} ({})", g_idx + 1, g.match_type)),
                                    )
                                    .child(
                                        div()
                                            .text_color(Palette::accent_text())
                                            .child(format!("{} copies", g.items.len())),
                                    ),
                            )
                            .children(g.items.iter().enumerate().map(|(i, item)| {
                                let is_prot = self
                                    .meta
                                    .as_ref()
                                    .map(|m| m.protected_sources.iter().any(|p| p == &item.path))
                                    .unwrap_or(false);
                                let is_keep = i == 0 || item.role == "keep" || is_prot;
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if is_keep { Palette::ok() } else { Palette::border() })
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
                                                    .truncate()
                                                    .child(item.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.0))
                                                    .rounded_full()
                                                    .bg(if is_keep { Palette::ok_soft() } else { Palette::warn_soft() })
                                                    .text_color(if is_keep { Palette::ok() } else { Palette::warn() })
                                                    .child(if is_prot { "★ Protected" } else if is_keep { "Keep Master" } else { "Trash Candidate" }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child(format!(
                                                "{} · {} · {} · {:.1} Mbps",
                                                format_bytes(item.input_bytes),
                                                item.resolution,
                                                item.codec,
                                                item.bitrate_mbps
                                            )),
                                    )
                            })),
                    );
                }
            }
        }

        if active_mode == TabType::Organize {
            out = out.children(self.render_organize_detail_real(&job, cx));
        }

        if active_mode == TabType::Repair {
            out = out.child(self.render_repair_detail_real(&job, cx));
        } else {
            let full_rec = self
                .detail_job_record
                .as_ref()
                .filter(|d| d.id == job.id);
            out = out.children(self.render_job_record_detail_sections(&job, full_rec, cx));

            if active_mode == TabType::Explore {
                let jid_p = job.id.clone();
                let jid_b = job.id.clone();
                let jid_c = job.id.clone();
                let jid_r = job.id.clone();
                out = out.child(
                    div()
                        .flex()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id("sb-exp-keep")
                                .flex_1()
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .bg(Palette::warn_soft())
                                .text_xs()
                                .text_color(Palette::warn())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = this.backend.set_job_decision(&jid_p, "protected");
                                    this.reload_meta_only(cx);
                                }))
                                .child("★ Keep"),
                        )
                        .child(
                            div()
                                .id("sb-exp-bal")
                                .flex_1()
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .bg(Palette::accent_soft())
                                .text_xs()
                                .text_color(Palette::accent_text())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ =
                                        this.backend.set_job_decision(&jid_b, "compress_balanced");
                                    this.reload_meta_only(cx);
                                }))
                                .child("Balanced"),
                        )
                        .child(
                            div()
                                .id("sb-exp-cmp")
                                .flex_1()
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .bg(Palette::accent_soft())
                                .text_xs()
                                .text_color(Palette::accent_text())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ =
                                        this.backend.set_job_decision(&jid_c, "compress_compact");
                                    this.reload_meta_only(cx);
                                }))
                                .child("Compact"),
                        )
                        .child(
                            div()
                                .id("sb-exp-rep")
                                .flex_1()
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .bg(Palette::danger_soft())
                                .text_xs()
                                .text_color(Palette::danger())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = this.backend.set_job_decision(&jid_r, "repair");
                                    this.reload_meta_only(cx);
                                }))
                                .child("Repair"),
                        ),
                );
            }
        }
        out
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let power_active = self
            .meta
            .as_ref()
            .map(|s| s.power_assertion_active)
            .unwrap_or(false);
        let tools_ok = self
            .meta
            .as_ref()
            .map(|s| s.tools.discovered)
            .unwrap_or(false);
        let tools_label: String = if tools_ok {
            let short_ver = self
                .meta
                .as_ref()
                .and_then(|s| s.tools.capabilities.as_ref())
                .and_then(|c| extract_ffmpeg_short_version(&c.ffmpeg_version));
            match short_ver {
                Some(ver) => format!("FFmpeg v{ver}"),
                None => "FFmpeg ready".to_string(),
            }
        } else {
            "Locate FFmpeg".to_string()
        };
        let cached_tabs = self.tab_rows_cache.len();
        let cached_rows: usize = self.tab_rows_cache.values().map(|v| v.len()).sum();

        let mut active_tasks: Vec<String> = Vec::new();
        if let Some(ref prog) = self.import_progress {
            let lbl = match prog.phase {
                ImportPhase::ScanningFiles => format!(
                    "Scanning files · {} dir(s) · {} found",
                    format_thousands(prog.dirs_scanned),
                    format_thousands(prog.files_found),
                ),
                ImportPhase::ProbingMetadata => {
                    let pct = if prog.probed_total > 0 {
                        ((prog.probed_done as f64 / prog.probed_total as f64) * 100.0)
                            .clamp(0.0, 100.0)
                    } else {
                        100.0
                    };
                    format!(
                        "Probing metadata · {}/{} ({:.0}%)",
                        format_thousands(prog.probed_done),
                        format_thousands(prog.probed_total),
                        pct,
                    )
                }
                ImportPhase::SavingCatalog => "Saving catalog…".to_string(),
            };
            active_tasks.push(lbl);
        }
        if self.is_generating_stress {
            active_tasks.push("Generating 100k…".to_string());
        }
        if self.is_rescanning {
            active_tasks.push("Rescanning…".to_string());
        }
        if self.reloading_ffprobe_tab {
            active_tasks.push("Reloading ffprobe…".to_string());
        }
        if self.ocr_downloading {
            active_tasks.push("Downloading PP-OCRv6…".to_string());
        }
        if self.loading_tab_id.is_some() {
            active_tasks.push("Loading tab…".to_string());
        }

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(26.0))
            .pl(px(12.0))
            .pr(px(0.0))
            .bg(Palette::tab_strip())
            .border_t_1()
            .border_color(Palette::border())
            .text_size(px(11.5))
            .text_color(Palette::muted())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child({
                        let loading_previews = self.poster_bg_loading_active || !self.poster_inflight_keys.is_empty();
                        let status_label = if power_active {
                            "Encoding".to_string()
                        } else if loading_previews {
                            let total = self.poster_warm_total.max(self.poster_inflight_keys.len());
                            let done = self.poster_warm_done.min(total);
                            format!("Loading previews ({done}/{total})")
                        } else {
                            "Idle".to_string()
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(if power_active || loading_previews {
                                        Palette::accent()
                                    } else {
                                        Palette::muted()
                                    }),
                            )
                            .child(
                                div()
                                    .text_color(if loading_previews && !power_active {
                                        Palette::accent_text()
                                    } else {
                                        Palette::text()
                                    })
                                    .child(status_label),
                            )
                    })
                    .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    .child(format!(
                        "{} rows · {} tab(s)",
                        format_thousands(cached_rows),
                        cached_tabs
                    ))
                    .when(power_active, |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.0))
                                .text_color(Palette::warn())
                                .child(lucide_icon(IconName::Sun, 11.5, Palette::warn()))
                                .child("Keep Awake"),
                        )
                    })
                    .children(active_tasks.into_iter().map(|lbl| {
                        div()
                            .px(px(7.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(Palette::accent_soft())
                            .text_color(Palette::accent_text())
                            .child(lbl)
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(0.0))
                    .h_full()
                    .when(cfg!(debug_assertions), |el| {
                        let sandbox_on = !self.ui_settings.allow_external_files;
                        el.child(
                            div()
                                .id("btn-status-sandbox")
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(12.0))
                                .h_full()
                                .cursor_pointer()
                                .hover(|s| s.bg(Palette::surface_elevated()))
                                .text_color(if sandbox_on {
                                    Palette::accent_text()
                                } else {
                                    Palette::warn()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_settings.allow_external_files =
                                        !this.ui_settings.allow_external_files;
                                    this.persist_settings();
                                    this.status_message = Some(if this.ui_settings.allow_external_files {
                                        "Sandbox Mode disabled (Dev) — external local file & folder access is now allowed."
                                            .to_string()
                                    } else {
                                        "Sandbox Mode enabled (Dev) — restricted to isolated mock catalog."
                                            .to_string()
                                    });
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(if sandbox_on {
                                            Palette::accent()
                                        } else {
                                            Palette::warn()
                                        }),
                                )
                                .child(if sandbox_on {
                                    "Sandbox"
                                } else {
                                    "Sandbox: Off"
                                }),
                        )
                        .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    })
                    .child(
                        div()
                            .id("btn-recheck-tools")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(12.0))
                            .h_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .text_color(Palette::text())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.backend.recheck_tools();
                                this.reload_meta_only(cx);
                            }))
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(if tools_ok {
                                        Palette::ok()
                                    } else {
                                        Palette::danger()
                                    }),
                            )
                            .child(tools_label),
                    )
                    .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    .child(
                        div()
                            .id("btn-open-palette")
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(10.0))
                            .h_full()
                            .cursor_pointer()
                            .bg(if self.palette_open {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .text_color(if self.palette_open {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_palette(window, cx);
                            }))
                            .child(lucide_icon(
                                IconName::Command,
                                12.0,
                                if self.palette_open {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            ))
                            .child("Command"),
                    )
                    .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border()))
                    .child(
                        div()
                            .id("btn-open-settings-tab")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(36.0))
                            .h_full()
                            .cursor_pointer()
                            .bg(if self.settings_open {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(Palette::surface_elevated()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_open = !this.settings_open;
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                IconName::Settings,
                                14.0,
                                if self.settings_open {
                                    Palette::accent_text()
                                } else {
                                    Palette::muted()
                                },
                            )),
                    ),
            )
    }

    pub(super) fn persist_settings(&self) {
        let _ = self.backend.save_ui_settings(&self.ui_settings);
    }

    fn render_settings_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tools_ok = self
            .meta
            .as_ref()
            .map(|s| s.tools.discovered)
            .unwrap_or(false);
        let ffmpeg_ver = self
            .meta
            .as_ref()
            .and_then(|s| s.tools.capabilities.as_ref().map(|c| c.ffmpeg_version.clone()))
            .unwrap_or_else(|| "Not detected".to_string());
        let cached_tabs = self.tab_rows_cache.len();
        let cached_rows: usize = self.tab_rows_cache.values().map(|v| v.len()).sum();
        let est_ram_mb = (cached_rows as f64 * 160.0) / (1024.0 * 1024.0);
        let s = &self.ui_settings;

        let themes = [
            ("auto", "Auto"),
            ("dark", "Dark"),
            ("light", "Light"),
            ("high-contrast", "High Contrast"),
        ];
        let accents = [
            ("neutral", "Neutral", rgb(0x71717A), "#71717A"),
            ("amber", "Amber", rgb(0xF59E0B), "#F59E0B"),
            ("sage", "Sage", rgb(0x5FA78E), "#5FA78E"),
        ];
        let swatches = [
            ("#3B82F6", rgb(0x3B82F6)),
            ("#8B5CF6", rgb(0x8B5CF6)),
            ("#EC4899", rgb(0xEC4899)),
            ("#14B8A6", rgb(0x14B8A6)),
        ];
        let active_hex = accents
            .iter()
            .find(|(k, _, _, _)| *k == s.accent.as_str())
            .map(|(_, _, _, h)| *h)
            .or_else(|| {
                swatches
                    .iter()
                    .find(|(h, _)| *h == s.accent.as_str())
                    .map(|(h, _)| *h)
            })
            .unwrap_or("#5FA78E");
        #[cfg(target_os = "windows")]
        let materials = [
            ("opaque", "Opaque"),
            ("blur", "Acrylic"),
            ("mica", "Mica"),
        ];
        #[cfg(not(target_os = "windows"))]
        let materials = [
            ("opaque", "Opaque"),
            ("blur", "Classic Blur"),
            ("liquid_glass", "Liquid Glass (26+)"),
        ];
        let glass_styles = [("regular", "Regular"), ("clear", "Clear")];
        let llm_providers = [
            ("ollama", "Ollama", "http://localhost:11434"),
            ("lm_studio", "LM Studio", "http://localhost:1234/v1"),
            ("openai_compat", "OpenAI-Compat", "https://api.openai.com/v1"),
        ];
        let aliases = s.ocr_aliases.clone();
        let alias_count = aliases.len();
        let exiftool_sub = self
            .optional_tools
            .exiftool_path
            .clone()
            .unwrap_or_else(|| "Extended camera EXIF & container metadata inspection".to_string());
        let exiftool_ok = self.optional_tools.exiftool_path.is_some();
        let par2_sub = self
            .optional_tools
            .par2_path
            .clone()
            .unwrap_or_else(|| "Parity recovery volumes for archival media integrity".to_string());
        let par2_ok = self.optional_tools.par2_path.is_some();

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(
        div()
            .id("settings-scroll")
            .flex()
            .flex_col()
            .items_center()
            .size_full()
            .p(px(20.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(900.0))
                    .gap(px(14.0))
                    .pb(px(28.0))
                    // Header Row
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(
                                        IconName::Settings,
                                        16.0,
                                        Palette::accent_text(),
                                    ))
                                    .child("Settings"),
                            )
                            .child(
                                div()
                                    .id("btn-settings-back")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_open = false;
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(IconName::X, 12.0, Palette::muted()))
                                    .child("Back to Workspace"),
                            ),
                    )
                    .when_some(self.settings_banner.clone(), |el, msg| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .px(px(12.0))
                                .py(px(7.0))
                                .rounded(px(9.0))
                                .bg(Palette::accent_soft())
                                .border_1()
                                .border_color(Palette::accent_border())
                                .text_xs()
                                .text_color(Palette::accent_text())
                                .child(msg)
                                .child(
                                    div()
                                        .id("st-dismiss-banner")
                                        .cursor_pointer()
                                        .p(px(2.0))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings_banner = None;
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(IconName::X, 11.5, Palette::accent_text())),
                                ),
                        )
                    })
                    // 0. Developer Sandbox Mode Card (Dev builds only — hidden in production)
                    .when(cfg!(debug_assertions), |page| {
                        let sandbox_on = !s.allow_external_files;
                        page.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .p(px(16.0))
                                .rounded(px(12.0))
                                .bg(Palette::surface())
                                .border_1()
                                .border_color(if sandbox_on {
                                    Palette::accent_border()
                                } else {
                                    Palette::warn()
                                })
                                .child(
                                    div()
                                        .id("st-sandbox-mode")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_settings.allow_external_files =
                                                !this.ui_settings.allow_external_files;
                                            this.persist_settings();
                                            this.settings_banner = Some(if this.ui_settings.allow_external_files {
                                                "Sandbox Mode disabled — use + Files or Folder in any tab to read real local media (isolated dev DB; originals untouched)."
                                                    .to_string()
                                            } else {
                                                "Sandbox Mode enabled — restricted to isolated synthetic Mock DB."
                                                    .to_string()
                                            });
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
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
                                                                .child("Sandbox Mode"),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(6.0))
                                                                .py(px(1.0))
                                                                .rounded_full()
                                                                .bg(if sandbox_on {
                                                                    Palette::accent_soft()
                                                                } else {
                                                                    Palette::warn_soft()
                                                                })
                                                                .text_xs()
                                                                .text_color(if sandbox_on {
                                                                    Palette::accent_text()
                                                                } else {
                                                                    Palette::warn()
                                                                })
                                                                .child("Dev Only"),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(Palette::muted())
                                                        .child("When enabled, restricts this dev build to the isolated mock catalog. Turn off to read external local files & folders into the dev DB."),
                                                ),
                                        )
                                        .child(render_toggle_pill(sandbox_on)),
                                ),
                        )
                    })
                    // 1. Appearance & Theme Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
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
                                            .child("Appearance & Theme"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Changes apply immediately and are saved automatically."),
                                    ),
                            )
                            // Theme Mode + Accent Color row
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(16.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Theme Mode"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(2.0))
                                                    .p(px(2.0))
                                                    .rounded(px(8.0))
                                                    .bg(Palette::seg_track())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .children(themes.into_iter().map(|(key, lbl)| {
                                                        let on = s.theme == key;
                                                        div()
                                                            .id(SharedString::from(format!("st-th-{key}")))
                                                            .px(px(9.0))
                                                            .py(px(4.0))
                                                            .rounded(px(6.0))
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(if on {
                                                                Palette::seg_active()
                                                            } else {
                                                                rgba(0x00000000)
                                                            })
                                                            .text_color(if on {
                                                                Palette::text()
                                                            } else {
                                                                Palette::muted()
                                                            })
                                                            .when(!on, |el| {
                                                                el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                                            })
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.ui_settings.theme = key.to_string();
                                                                Palette::set_theme_mode(key, Some(cx));
                                                                Palette::apply_window_appearance(window, cx);
                                                                this.persist_settings();
                                                                cx.notify();
                                                            }))
                                                            .child(lbl)
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Accent Color"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .gap(px(2.0))
                                                            .p(px(2.0))
                                                            .rounded(px(8.0))
                                                            .bg(Palette::seg_track())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .children(accents.into_iter().map(|(key, lbl, dot, _)| {
                                                                let on = s.accent == key;
                                                                div()
                                                                    .id(SharedString::from(format!("st-ac-{key}")))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.0))
                                                                    .px(px(9.0))
                                                                    .py(px(4.0))
                                                                    .rounded(px(6.0))
                                                                    .cursor_pointer()
                                                                    .text_xs()
                                                                    .bg(if on {
                                                                        Palette::seg_active()
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .text_color(if on {
                                                                        Palette::text()
                                                                    } else {
                                                                        Palette::muted()
                                                                    })
                                                                    .when(!on, |el| {
                                                                        el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.ui_settings.accent = key.to_string();
                                                                        Palette::set_accent_key(key, Some(cx));
                                                                        this.persist_settings();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(dot))
                                                                    .child(lbl)
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.0))
                                                            .p(px(3.0))
                                                            .rounded(px(8.0))
                                                            .bg(Palette::seg_track())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .children(swatches.into_iter().map(|(hex, col)| {
                                                                let on = s.accent == hex;
                                                                div()
                                                                    .id(SharedString::from(format!("st-sw-{hex}")))
                                                                    .w(px(20.0))
                                                                    .h(px(20.0))
                                                                    .rounded(px(5.0))
                                                                    .cursor_pointer()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .bg(if on {
                                                                        Palette::seg_active()
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.ui_settings.accent = hex.to_string();
                                                                        Palette::set_accent_key(hex, Some(cx));
                                                                        this.persist_settings();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(col))
                                                            }))
                                                            .child(
                                                                div()
                                                                    .px(px(7.0))
                                                                    .py(px(2.0))
                                                                    .rounded(px(5.0))
                                                                    .bg(Palette::surface())
                                                                    .text_xs()
                                                                    .text_color(Palette::muted())
                                                                    .child(active_hex),
                                                            ),
                                                    ),
                                            ),
                                    ),
                            )
                            // Window Material (macOS)
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(16.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(if cfg!(target_os = "windows") {
                                                        "Window Material (Windows)"
                                                    } else if cfg!(target_os = "macos") {
                                                        "Window Material (macOS)"
                                                    } else {
                                                        "Window Material"
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(2.0))
                                                    .p(px(2.0))
                                                    .rounded(px(8.0))
                                                    .bg(Palette::seg_track())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .children(materials.into_iter().map(|(key, lbl)| {
                                                        let on = s.window_material == key;
                                                        div()
                                                            .id(SharedString::from(format!("st-mat-{key}")))
                                                            .px(px(9.0))
                                                            .py(px(4.0))
                                                            .rounded(px(6.0))
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(if on {
                                                                Palette::seg_active()
                                                            } else {
                                                                rgba(0x00000000)
                                                            })
                                                            .text_color(if on {
                                                                Palette::text()
                                                            } else {
                                                                Palette::muted()
                                                            })
                                                            .when(!on, |el| {
                                                                el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                                            })
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.ui_settings.window_material = key.to_string();
                                                                Palette::set_window_material(
                                                                    &this.ui_settings.window_material,
                                                                    this.ui_settings.titlebar_alpha,
                                                                    this.ui_settings.bg_alpha,
                                                                );
                                                                Palette::apply_window_appearance(window, cx);
                                                                this.persist_settings();
                                                                cx.notify();
                                                            }))
                                                            .child(lbl)
                                                    })),
                                            ),
                                    )
                                    .when(s.window_material == "liquid_glass", |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(5.0))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(Palette::muted())
                                                        .child("Glass Style"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap(px(2.0))
                                                        .p(px(2.0))
                                                        .rounded(px(8.0))
                                                        .bg(Palette::seg_track())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .children(glass_styles.into_iter().map(|(key, lbl)| {
                                                            let on = s.glass_style == key;
                                                            div()
                                                                .id(SharedString::from(format!("st-gl-{key}")))
                                                                .px(px(9.0))
                                                                .py(px(4.0))
                                                                .rounded(px(6.0))
                                                                .cursor_pointer()
                                                                .text_xs()
                                                                .bg(if on {
                                                                    Palette::seg_active()
                                                                } else {
                                                                    rgba(0x00000000)
                                                                })
                                                                .text_color(if on {
                                                                    Palette::text()
                                                                } else {
                                                                    Palette::muted()
                                                                })
                                                                .when(!on, |el| {
                                                                    el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                                                })
                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                    this.ui_settings.glass_style = key.to_string();
                                                                    Palette::set_glass_style(&this.ui_settings.glass_style);
                                                                    Palette::apply_window_appearance(window, cx);
                                                                    this.persist_settings();
                                                                    cx.notify();
                                                                }))
                                                                .child(lbl)
                                                        })),
                                                ),
                                        )
                                    }),
                            )
                            .when(s.window_material != "opaque", |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .gap(px(14.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .gap(px(5.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .text_xs()
                                                        .child(div().text_color(Palette::muted()).child("Title Bar Transparency"))
                                                        .child(div().text_color(Palette::text()).child(format!("{}%", s.titlebar_alpha))),
                                                )
                                                .child(div().w_full().py(px(2.0)).child(self.titlebar_alpha_slider.clone())),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .gap(px(5.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .text_xs()
                                                        .child(div().text_color(Palette::muted()).child("Background Transparency"))
                                                        .child(div().text_color(Palette::text()).child(format!("{}%", s.bg_alpha))),
                                                )
                                                .child(div().w_full().py(px(2.0)).child(self.bg_alpha_slider.clone())),
                                        )
                                        .child(
                                            div()
                                                .id("st-alpha-reset")
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface_elevated())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let defaults = AppUiSettings::default();
                                                    this.ui_settings.titlebar_alpha = defaults.titlebar_alpha;
                                                    this.ui_settings.bg_alpha = defaults.bg_alpha;
                                                    this.titlebar_alpha_slider.update(cx, |st, cx| {
                                                        st.set_value(defaults.titlebar_alpha as f32, cx);
                                                    });
                                                    this.bg_alpha_slider.update(cx, |st, cx| {
                                                        st.set_value(defaults.bg_alpha as f32, cx);
                                                    });
                                                    Palette::set_window_material(
                                                        &this.ui_settings.window_material,
                                                        defaults.titlebar_alpha,
                                                        defaults.bg_alpha,
                                                    );
                                                    Palette::apply_window_appearance(window, cx);
                                                    this.persist_settings();
                                                    cx.notify();
                                                }))
                                                .child("Reset"),
                                        ),
                                )
                            })
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .id("st-show-status-bar")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_settings.show_status_bar =
                                            !this.ui_settings.show_status_bar;
                                        this.persist_settings();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Show bottom status bar"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Display power status, background progress, FFmpeg status, and Settings icon at the bottom"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.show_status_bar)),
                            )
                            .child(
                                div()
                                    .id("st-show-inline-preview")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_settings.show_inline_preview =
                                            !this.ui_settings.show_inline_preview;
                                        this.persist_settings();
                                        this.sync_inline_preview_for_selected(cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Show inline preview"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Display the embedded video preview in the side panel"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.show_inline_preview)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Palette::text())
                                                            .child("Preview Player (GPUI)"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(6.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(if self.mpv_status.available {
                                                                Palette::ok_soft()
                                                            } else {
                                                                Palette::warn_soft()
                                                            })
                                                            .text_xs()
                                                            .text_color(if self.mpv_status.available {
                                                                Palette::ok()
                                                            } else {
                                                                Palette::warn()
                                                            })
                                                            .child(if self.mpv_status.available {
                                                                "libmpv ready"
                                                            } else {
                                                                "libmpv not found"
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(if self.mpv_status.available {
                                                        format!(
                                                            "Native GPU playback via libmpv ({}) or launch your OS external player.",
                                                            self.mpv_status.library_path.as_deref().unwrap_or("libmpv")
                                                        )
                                                    } else {
                                                        format!(
                                                            "{} — or switch to External Player.",
                                                            self.mpv_status.install_hint
                                                        )
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(2.0))
                                                    .p(px(2.0))
                                                    .rounded(px(8.0))
                                                    .bg(Palette::seg_track())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .children(
                                                        [
                                                            ("internal_mpv", "Internal (MPV)"),
                                                            ("external", "External Player"),
                                                        ]
                                                        .into_iter()
                                                        .map(|(key, lbl)| {
                                                            let on = s.preview_player == key;
                                                            div()
                                                                .id(SharedString::from(format!("st-prev-player-{key}")))
                                                                .px(px(9.0))
                                                                .py(px(4.0))
                                                                .rounded(px(6.0))
                                                                .cursor_pointer()
                                                                .text_xs()
                                                                .bg(if on {
                                                                    Palette::seg_active()
                                                                } else {
                                                                    rgba(0x00000000)
                                                                })
                                                                .text_color(if on {
                                                                    Palette::text()
                                                                } else {
                                                                    Palette::muted()
                                                                })
                                                                .when(!on, |el| {
                                                                    el.hover(|st| {
                                                                        st.bg(Palette::hover_bg())
                                                                            .text_color(Palette::text())
                                                                    })
                                                                })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_settings.preview_player = key.to_string();
                                                                    if key == "external" {
                                                                        this.stop_inline_preview();
                                                                    }
                                                                    this.persist_settings();
                                                                    this.sync_inline_preview_for_selected(cx);
                                                                    cx.notify();
                                                                }))
                                                                .child(lbl)
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-recheck-libmpv")
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .hover(|st| st.bg(Palette::hover_bg()))
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.mpv_status = probe_libmpv_status();
                                                        if this.mpv_status.available && this.mpv_player.is_none() {
                                                            this.mpv_player = MpvPlayer::new().ok();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("Recheck"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Table Font Size"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Adjust text size for queue, explore, and organize tables (default 11px)"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(2.0))
                                            .p(px(2.0))
                                            .rounded(px(8.0))
                                            .bg(Palette::seg_track())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .children([10u8, 11, 12, 13, 14].into_iter().map(|sz| {
                                                let on = s.table_font_size == sz;
                                                div()
                                                    .id(SharedString::from(format!("st-tbl-fs-{sz}")))
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if on {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if on {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .when(!on, |el| {
                                                        el.hover(|st| {
                                                            st.bg(Palette::hover_bg())
                                                                .text_color(Palette::text())
                                                        })
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ui_settings.table_font_size = sz;
                                                        this.persist_settings();
                                                        cx.notify();
                                                    }))
                                                    .child(format!("{sz}px"))
                                            })),
                                    ),
                            ),
                    )
                    // 2. Software Updates Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child("Software Updates"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(Palette::ok_soft())
                                                            .text_xs()
                                                            .text_color(Palette::ok())
                                                            .child(if self.update_checking {
                                                                "Checking…".to_string()
                                                            } else {
                                                                self.update_badge_text.clone()
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "Installed v{} · {} (GPUI Native)",
                                                        env!("CARGO_PKG_VERSION"),
                                                        crate::updater::current_platform_label()
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("st-check-updates")
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.update_checking {
                                                    return;
                                                }
                                                this.update_checking = true;
                                                this.settings_banner =
                                                    Some("Checking GitHub releases for updates…".to_string());
                                                cx.notify();
                                                cx.spawn(async move |this, cx| {
                                                    let res = cx
                                                        .background_executor()
                                                        .spawn(async move {
                                                            crate::updater::check_latest_release_for_product(
                                                                env!("CARGO_PKG_VERSION"),
                                                                crate::updater::UpdateTargetProduct::Gpui,
                                                            )
                                                        })
                                                        .await;
                                                    let _ = this.update(cx, |app, cx| {
                                                        app.update_checking = false;
                                                        match res {
                                                            Ok(info) => {
                                                                if info.update_available {
                                                                    app.update_badge_text =
                                                                        format!("{} available", info.tag_name);
                                                                    app.settings_banner = Some(format!(
                                                                        "Update {} is available (installed v{}).",
                                                                        info.tag_name, info.current_version
                                                                    ));
                                                                } else {
                                                                    app.update_badge_text = "Up to date".to_string();
                                                                    app.settings_banner = Some(format!(
                                                                        "You are on the latest release (v{}).",
                                                                        info.current_version
                                                                    ));
                                                                }
                                                                app.tasks_ui.update_result = Some(info);
                                                            }
                                                            Err(err) => {
                                                                app.update_badge_text = "Check failed".to_string();
                                                                app.settings_banner = Some(format!("Update check: {err}"));
                                                            }
                                                        }
                                                        cx.notify();
                                                    });
                                                })
                                                .detach();
                                            }))
                                            .child(lucide_icon(
                                                IconName::RotateCcw,
                                                12.0,
                                                Palette::muted(),
                                            ))
                                            .child(if self.update_checking {
                                                "Checking…"
                                            } else {
                                                "Check Now"
                                            }),
                                    ),
                            )
                            .when_some(
                                self.tasks_ui
                                    .update_result
                                    .as_ref()
                                    .filter(|u| u.update_available)
                                    .cloned(),
                                |d, upd| {
                                    let dl_url = upd.asset_url.clone().unwrap_or(upd.html_url.clone());
                                    let asset_name = upd
                                        .asset_name
                                        .clone()
                                        .unwrap_or_else(|| format!("media-shack-{}.installer", upd.tag_name));
                                    let has_asset = upd.asset_url.is_some();
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .p(px(10.0))
                                            .rounded(px(8.0))
                                            .bg(Palette::accent_soft())
                                            .text_xs()
                                            .child(div().text_color(Palette::accent_text()).child(format!(
                                                "{} ready ({})",
                                                upd.release_name, asset_name
                                            )))
                                            .child(crate::ui::palette::modal_btn(
                                                "st-install-update",
                                                if self.tasks_ui.updating {
                                                    "Installing…"
                                                } else if has_asset {
                                                    "Download & Install"
                                                } else {
                                                    "Open Release"
                                                },
                                                true,
                                                cx.listener(move |this, _, _, cx| {
                                                    if !has_asset {
                                                        let _ = this.backend.open_external_url(&dl_url);
                                                        return;
                                                    }
                                                    if this.tasks_ui.updating {
                                                        return;
                                                    }
                                                    this.tasks_ui.updating = true;
                                                    this.settings_banner = Some("Downloading release installer…".to_string());
                                                    cx.notify();
                                                    let backend = this.backend.clone();
                                                    let u = dl_url.clone();
                                                    let a = asset_name.clone();
                                                    cx.spawn(async move |this, cx| {
                                                        let res = cx
                                                            .background_executor()
                                                            .spawn(async move { backend.download_and_install_update(&u, &a) })
                                                            .await;
                                                        let _ = this.update(cx, |app, cx| {
                                                            app.tasks_ui.updating = false;
                                                            app.settings_banner = Some(match res {
                                                                Ok(msg) => msg,
                                                                Err(e) => e,
                                                            });
                                                            cx.notify();
                                                        });
                                                    })
                                                    .detach();
                                                }),
                                            )),
                                    )
                                },
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .id("st-auto-update")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_settings.auto_update_check = !this.ui_settings.auto_update_check;
                                        this.persist_settings();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Check for updates on launch"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Automatically check for new releases when Media Shack starts"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.auto_update_check)),
                            ),
                    )
                    // 3. Media Tools & Catalog Database Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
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
                                                    .child("Media Tools & Catalog Database"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Configure FFmpeg binaries, back up your SQLite catalog, and inspect optional local tools."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .id("settings-recheck-tools")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let st = this.backend.recheck_tools();
                                                        this.optional_tools = this.backend.detect_optional_tools();
                                                        this.reload_meta_only(cx);
                                                        this.settings_banner = Some(if st.discovered {
                                                            "FFmpeg, FFprobe, ExifTool, and PAR2 rechecked.".to_string()
                                                        } else {
                                                            "FFmpeg not found on PATH.".to_string()
                                                        });
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::Wrench,
                                                        12.0,
                                                        Palette::muted(),
                                                    ))
                                                    .child("Configure FFmpeg…"),
                                            )
                                            .child(
                                                div()
                                                    .id("settings-backup-db")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        match this.backend.backup_catalog_snapshot() {
                                                            Ok(path) => {
                                                                this.settings_banner =
                                                                    Some(format!("Catalog backed up via VACUUM INTO → {path}"));
                                                            }
                                                            Err(err) => {
                                                                this.settings_banner = Some(err);
                                                            }
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::Database,
                                                        12.0,
                                                        Palette::muted(),
                                                    ))
                                                    .child("Backup Catalog…"),
                                            )
                                            .child(
                                                div()
                                                    .id("settings-clear-cache")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let active_qid = this.active_queue_id();
                                                        this.tab_rows_cache.clear();
                                                        if !active_qid.is_empty() {
                                                            this.ensure_tab_rows_loaded(&active_qid, true, cx);
                                                        }
                                                        this.settings_banner = Some("Flushed inactive tabs from RAM row cache.".to_string());
                                                        cx.notify();
                                                    }))
                                                    .child("Flush Cache"),
                                            ),
                                    ),
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(settings_tool_status_row(
                                "FFmpeg / FFprobe",
                                &ffmpeg_ver,
                                if tools_ok { "Available" } else { "Not found" },
                                tools_ok,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(crate::ui::palette::modal_btn(
                                        "st-loc-ffmpeg",
                                        "Locate FFmpeg…",
                                        false,
                                        cx.listener(|_this, _, _, cx| {
                                            let rx = cx.prompt_for_paths(PathPromptOptions {
                                                files: true,
                                                directories: false,
                                                multiple: false,
                                                prompt: Some("Select ffmpeg Executable".into()),
                                            });
                                            cx.spawn(async move |this, cx| {
                                                let Ok(Ok(Some(paths))) = rx.await else { return };
                                                let Some(p) = paths.first() else { return };
                                                let s = p.to_string_lossy().to_string();
                                                let _ = this.update(cx, |app, cx| {
                                                    match app.backend.locate_ffmpeg_tools(Some(&s), None, None) {
                                                        Ok(ts) => {
                                                            app.settings_banner = Some(if ts.discovered {
                                                                format!("Configured FFmpeg: {s}")
                                                            } else {
                                                                ts.error.unwrap_or_else(|| "FFmpeg check failed".to_string())
                                                            });
                                                            app.reload_meta_only(cx);
                                                        }
                                                        Err(e) => app.settings_banner = Some(e),
                                                    }
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        }),
                                    ))
                                    .child(crate::ui::palette::modal_btn(
                                        "st-loc-ffprobe",
                                        "Locate ffprobe…",
                                        false,
                                        cx.listener(|_this, _, _, cx| {
                                            let rx = cx.prompt_for_paths(PathPromptOptions {
                                                files: true,
                                                directories: false,
                                                multiple: false,
                                                prompt: Some("Select ffprobe Executable".into()),
                                            });
                                            cx.spawn(async move |this, cx| {
                                                let Ok(Ok(Some(paths))) = rx.await else { return };
                                                let Some(p) = paths.first() else { return };
                                                let s = p.to_string_lossy().to_string();
                                                let _ = this.update(cx, |app, cx| {
                                                    let _ = app.backend.locate_ffmpeg_tools(None, Some(&s), None);
                                                    app.settings_banner = Some(format!("Configured ffprobe: {s}"));
                                                    app.reload_meta_only(cx);
                                                });
                                            })
                                            .detach();
                                        }),
                                    )),
                            )
                            .child(settings_tool_status_row(
                                "ExifTool",
                                &exiftool_sub,
                                if exiftool_ok { "Available" } else { "Optional · Not installed" },
                                exiftool_ok,
                            ))
                            .child(settings_tool_status_row(
                                "PAR2",
                                &par2_sub,
                                if par2_ok { "Available" } else { "Optional · Not installed" },
                                par2_ok,
                            ))
                            .child({
                                let ocr_eng = self.ocr_engine.clone();
                                let ocr_mode = ocr_eng.as_ref().map(|e| e.mode.as_str()).unwrap_or("auto");
                                let ocr_label = ocr_eng
                                    .as_ref()
                                    .map(|e| e.active_engine_label.clone())
                                    .unwrap_or_else(|| "Checking…".to_string());
                                let ocr_ok = ocr_eng
                                    .as_ref()
                                    .map(|e| e.active_engine == "rust_ai" || e.active_engine == "python_rapidocr")
                                    .unwrap_or(false);
                                let models_ready = ocr_eng.as_ref().map(|e| e.rust_models_ready).unwrap_or(false);
                                let models_bytes = ocr_eng.as_ref().map(|e| e.rust_models_bytes).unwrap_or(0);
                                let ocr_modes = [
                                    ("auto", "Auto"),
                                    ("rust_ai", "Rust AI (PP-OCRv6)"),
                                    ("python_rapidocr", "Python RapidOCR"),
                                    ("heuristic_only", "Heuristic Only"),
                                ];
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .py(px(4.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(1.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Palette::text())
                                                            .child("AI OCR & Watermark Engine"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child("Cross-platform native Rust AI OCR (PP-OCRv6, 50+ languages, no Python required)"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(if ocr_ok {
                                                        Palette::ok_soft()
                                                    } else {
                                                        Palette::surface_elevated()
                                                    })
                                                    .text_xs()
                                                    .text_color(if ocr_ok {
                                                        Palette::ok()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .child(ocr_label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(6.0))
                                            .children(ocr_modes.into_iter().map(|(k, lbl)| {
                                                let on = ocr_mode == k;
                                                div()
                                                    .id(SharedString::from(format!("st-ocr-mode-{k}")))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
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
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match this.backend.set_ocr_engine_mode(k) {
                                                            Ok(st) => {
                                                                this.ocr_engine = Some(st);
                                                                this.ocr_download_error = None;
                                                            }
                                                            Err(e) => this.ocr_download_error = Some(e),
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            }))
                                            .when(!models_ready, |row| {
                                                row.child(
                                                    div()
                                                        .id("st-ocr-download")
                                                        .px(px(9.0))
                                                        .py(px(3.0))
                                                        .rounded(px(6.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::accent())
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::accent_fg())
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if this.ocr_downloading {
                                                                return;
                                                            }
                                                            this.ocr_downloading = true;
                                                            this.ocr_download_error = None;
                                                            cx.notify();
                                                            let backend = this.backend.clone();
                                                            cx.spawn(async move |this, cx| {
                                                                let res = cx
                                                                    .background_executor()
                                                                    .spawn(async move { backend.download_ppocrv6_models() })
                                                                    .await;
                                                                let _ = this.update(cx, |app, cx| {
                                                                    app.ocr_downloading = false;
                                                                    match res {
                                                                        Ok(st) => app.ocr_engine = Some(st),
                                                                        Err(e) => app.ocr_download_error = Some(e),
                                                                    }
                                                                    cx.notify();
                                                                });
                                                            })
                                                            .detach();
                                                        }))
                                                        .child(if self.ocr_downloading {
                                                            "Downloading PP-OCRv6…"
                                                        } else {
                                                            "Download AI OCR Models"
                                                        }),
                                                )
                                            })
                                            .when(models_ready, |row| {
                                                row.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(Palette::ok())
                                                        .child(format!("PP-OCRv6 ready ({})", format_bytes(models_bytes))),
                                                )
                                            }),
                                    )
                                    .when_some(self.ocr_download_error.clone(), |row, err| {
                                        row.child(div().text_xs().text_color(Palette::danger()).child(err))
                                    })
                            })
                            .child(settings_tool_status_row(
                                "Catalog & Scalar RAM Cache",
                                &format!(
                                    "{} · {} rows across {} tab(s) (~{:.1} MB)",
                                    crate::backend::APP_DATA_DIR_NAME,
                                    format_thousands(cached_rows),
                                    cached_tabs,
                                    est_ram_mb
                                ),
                                if cfg!(debug_assertions) {
                                    if s.allow_external_files {
                                        "Dev DB · Real Files"
                                    } else {
                                        "Dev DB · Sandbox"
                                    }
                                } else {
                                    "SQLite Ready"
                                },
                                true,
                            ))

                    )
                    // 3.5. Cache Management Card
                    .child({
                        let total_bytes = self
                            .cache_overview
                            .as_ref()
                            .map(|o| o.total_bytes)
                            .unwrap_or(0);
                        let total_items = self
                            .cache_overview
                            .as_ref()
                            .map(|o| o.total_items)
                            .unwrap_or(0);
                        let categories = self
                            .cache_overview
                            .as_ref()
                            .map(|o| o.categories.clone())
                            .unwrap_or_default();
                        let prefs_snapshot = self
                            .cache_overview
                            .as_ref()
                            .map(|o| o.preferences.clone())
                            .unwrap_or_default();
                        let cache_busy = self.cache_busy;

                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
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
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child("Cache Management"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(1.5))
                                                            .rounded_full()
                                                            .bg(Palette::surface_elevated())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child(format_bytes(total_bytes)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Choose which media caches Media Shack keeps on disk and delete cached data at any time."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .id("st-cache-refresh")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.cache_busy {
                                                            return;
                                                        }
                                                        this.cache_busy = true;
                                                        cx.notify();
                                                        let backend = this.backend.clone();
                                                        cx.spawn(async move |this, cx| {
                                                            let res = cx
                                                                .background_executor()
                                                                .spawn(async move { backend.get_cache_overview() })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.cache_busy = false;
                                                                match res {
                                                                    Ok(ov) => app.cache_overview = Some(ov),
                                                                    Err(e) => app.settings_banner = Some(e),
                                                                }
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::RefreshCw,
                                                        12.0,
                                                        Palette::muted(),
                                                    ))
                                                    .child(if cache_busy { "Refreshing…" } else { "Refresh" }),
                                            )
                                            .child(
                                                div()
                                                    .id("st-cache-clear-all")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(if total_bytes > 0 || total_items > 0 {
                                                        Palette::danger()
                                                    } else {
                                                        Palette::border()
                                                    })
                                                    .text_xs()
                                                    .text_color(if total_bytes > 0 || total_items > 0 {
                                                        Palette::danger()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if this.cache_busy || (total_bytes == 0 && total_items == 0) {
                                                            return;
                                                        }
                                                        this.cache_busy = true;
                                                        cx.notify();
                                                        let backend = this.backend.clone();
                                                        cx.spawn(async move |this, cx| {
                                                            let res = cx
                                                                .background_executor()
                                                                .spawn(async move { backend.clear_all_caches() })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.cache_busy = false;
                                                                match res {
                                                                    Ok(cleared) => {
                                                                        app.cache_overview = Some(cleared.overview);
                                                                        app.settings_banner = Some(format!(
                                                                            "Cleared all caches: freed {} ({} items).",
                                                                            format_bytes(cleared.freed_bytes),
                                                                            cleared.removed_items
                                                                        ));
                                                                    }
                                                                    Err(e) => app.settings_banner = Some(e),
                                                                }
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::Trash,
                                                        12.0,
                                                        if total_bytes > 0 || total_items > 0 {
                                                            Palette::danger()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    ))
                                                    .child("Clear All Caches"),
                                            ),
                                    ),
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .children(categories.into_iter().map(|cat| {
                                let cat_id_toggle = cat.id.clone();
                                let cat_id_clear = cat.id.clone();
                                let cat_label_clear = cat.label.clone();
                                let prefs_for_toggle = prefs_snapshot.clone();
                                let is_empty = cat.bytes == 0 && cat.item_count == 0;
                                let size_pill = if cat.item_unit == "entries" {
                                    format!(
                                        "{} {}",
                                        cat.item_count,
                                        if cat.item_count == 1 { "entry" } else { "entries" }
                                    )
                                } else {
                                    format!(
                                        "{} · {} {}",
                                        format_bytes(cat.bytes),
                                        cat.item_count,
                                        if cat.item_count == 1 { "file" } else { "files" }
                                    )
                                };

                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .py(px(6.0))
                                    .border_b_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Palette::text())
                                                            .child(cat.label.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(6.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(Palette::surface_elevated())
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child(size_pill),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(cat.description.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .flex_shrink_0()
                                            .when_some(cat.enabled, |row, enabled| {
                                                row.child(
                                                    div()
                                                        .id(SharedString::from(format!("st-cache-tog-{}", cat.id)))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if this.cache_busy {
                                                                return;
                                                            }
                                                            let mut next = prefs_for_toggle.clone();
                                                            match cat_id_toggle.as_str() {
                                                                "posters" => next.posters = !enabled,
                                                                "inline_previews" => next.inline_previews = !enabled,
                                                                "storyboards" => next.storyboards = !enabled,
                                                                "analysis_frames" => next.analysis_frames = !enabled,
                                                                "file_hashes" => next.file_hashes = !enabled,
                                                                _ => return,
                                                            }
                                                            match this.backend.save_cache_preferences(&next) {
                                                                Ok(ov) => this.cache_overview = Some(ov),
                                                                Err(e) => this.settings_banner = Some(e),
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(Palette::muted())
                                                                .child(if enabled { "Cache" } else { "Off" }),
                                                        )
                                                        .child(render_toggle_pill(enabled)),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("st-cache-del-{}", cat.id)))
                                                    .px(px(8.0))
                                                    .py(px(3.5))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(if is_empty || cache_busy {
                                                        Palette::muted()
                                                    } else {
                                                        Palette::text()
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if this.cache_busy || is_empty {
                                                            return;
                                                        }
                                                        this.cache_busy = true;
                                                        cx.notify();
                                                        let backend = this.backend.clone();
                                                        let cid = cat_id_clear.clone();
                                                        let clabel = cat_label_clear.clone();
                                                        cx.spawn(async move |this, cx| {
                                                            let res = cx
                                                                .background_executor()
                                                                .spawn(async move {
                                                                    backend.clear_cache_category(&cid)
                                                                })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.cache_busy = false;
                                                                match res {
                                                                    Ok(cleared) => {
                                                                        app.cache_overview = Some(cleared.overview);
                                                                        let detail = if cleared.freed_bytes > 0 {
                                                                            format!(
                                                                                "{} ({} items)",
                                                                                format_bytes(cleared.freed_bytes),
                                                                                cleared.removed_items
                                                                            )
                                                                        } else {
                                                                            format!("{} entries", cleared.removed_items)
                                                                        };
                                                                        app.settings_banner = Some(format!(
                                                                            "Cleared {clabel}: removed {detail}."
                                                                        ));
                                                                    }
                                                                    Err(e) => app.settings_banner = Some(e),
                                                                }
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }))
                                                    .child("Delete"),
                                            ),
                                    )
                            }))
                            // In-memory GPUI scalar row cache row
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .pt(px(4.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Palette::text())
                                                            .child("Tab Row RAM Cache"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(6.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(Palette::surface_elevated())
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child(format!(
                                                                "~{:.1} MB · {} rows ({} tab(s))",
                                                                est_ram_mb,
                                                                format_thousands(cached_rows),
                                                                cached_tabs
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("In-memory scalar rows kept for instant tab switching."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("st-cache-flush-ram")
                                            .px(px(8.0))
                                            .py(px(3.5))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let active_qid = this.active_queue_id();
                                                this.tab_rows_cache.clear();
                                                if !active_qid.is_empty() {
                                                    this.ensure_tab_rows_loaded(&active_qid, true, cx);
                                                }
                                                this.settings_banner = Some(
                                                    "Flushed inactive tabs from RAM row cache.".to_string(),
                                                );
                                                cx.notify();
                                            }))
                                            .child("Flush RAM"),
                                    ),
                            )
                    })
                    // 4. Privacy & Optional Intelligence Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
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
                                            .child("Privacy & Optional Intelligence"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("All processing stays on your device unless you configure a remote API endpoint."),
                                    ),
                            )
                            .child(
                                div()
                                    .id("st-faces-toggle")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = !this.ui_settings.faces_enabled;
                                        this.set_faces_enabled(next, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Anonymous Face Grouping"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Enable opt-in local face clustering in the Organize → People tab"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.faces_enabled)),
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .id("st-llm-toggle")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_settings.llm_enabled = !this.ui_settings.llm_enabled;
                                        this.persist_settings();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Local LLM Assistant"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Connect Ollama, LM Studio, or an OpenAI-compatible server for AI tagging & rename rules"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.llm_enabled)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .p(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("Provider"))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .gap(px(2.0))
                                                            .p(px(2.0))
                                                            .rounded(px(7.0))
                                                            .bg(Palette::seg_track())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .children(llm_providers.into_iter().map(|(k, lbl, ep)| {
                                                                let on = s.llm_provider == k;
                                                                div()
                                                                    .id(SharedString::from(format!("st-llm-{k}")))
                                                                    .px(px(8.0))
                                                                    .py(px(3.0))
                                                                    .rounded(px(5.0))
                                                                    .cursor_pointer()
                                                                    .text_xs()
                                                                    .bg(if on {
                                                                        Palette::seg_active()
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .text_color(if on {
                                                                        Palette::text()
                                                                    } else {
                                                                        Palette::muted()
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.ui_settings.llm_provider = k.to_string();
                                                                        this.ui_settings.llm_endpoint = ep.to_string();
                                                                        this.persist_settings();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(lbl)
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .flex_1()
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("Endpoint URL"))
                                                    .child(Input::new(&self.llm_endpoint_input).with_size(ComponentSize::XSmall)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .w(px(160.0))
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("Model"))
                                                    .child(Input::new(&self.llm_model_input).with_size(ComponentSize::XSmall)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .w(px(150.0))
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("API Key"))
                                                    .child(Input::new(&self.llm_api_key_input).with_size(ComponentSize::XSmall)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(if s.llm_enabled {
                                                        "Active — persisted to SQLite."
                                                    } else {
                                                        "Enable the toggle above and save to activate."
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id("st-save-llm")
                                                    .px(px(10.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::accent())
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::accent_fg())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let ep = this.llm_endpoint_input.read(cx).value().trim().to_string();
                                                        let mdl = this.llm_model_input.read(cx).value().trim().to_string();
                                                        let key_raw = this.llm_api_key_input.read(cx).value().trim().to_string();
                                                        if !ep.is_empty() {
                                                            this.ui_settings.llm_endpoint = ep;
                                                        }
                                                        if !mdl.is_empty() {
                                                            this.ui_settings.llm_model = mdl;
                                                        }
                                                        this.persist_settings();
                                                        let cfg = crate::intelligence::LlmConfig {
                                                            enabled: this.ui_settings.llm_enabled,
                                                            provider: this.ui_settings.llm_provider.clone(),
                                                            endpoint_url: this.ui_settings.llm_endpoint.clone(),
                                                            model_name: this.ui_settings.llm_model.clone(),
                                                            api_key: if key_raw.is_empty() { None } else { Some(key_raw) },
                                                        };
                                                        let _ = this.backend.llm_save_config(&cfg);
                                                        this.settings_banner = Some(format!(
                                                            "Saved Local LLM config ({} · {} · {}).",
                                                            this.ui_settings.llm_provider, this.ui_settings.llm_endpoint, this.ui_settings.llm_model
                                                        ));
                                                        cx.notify();
                                                    }))
                                                    .child("Save LLM Config"),
                                            ),
                                    ),
                            ),
                    )
                    // 4b. Vision (SigLIP 2) & Face Recognition Engines Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Vision (SigLIP 2) & Face Engines"),
                            )
                            .child({
                                let v_mode = self.vision_engine.as_ref().map(|v| v.mode.as_str()).unwrap_or("auto");
                                let v_ready = self.vision_engine.as_ref().map(|v| v.rust_model_ready).unwrap_or(false);
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .text_color(Palette::text())
                                            .child(format!("Vision Semantic Engine ({})", if v_ready { "Models Ready" } else { "Not Downloaded" })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .children(["auto", "rust", "python"].into_iter().map(|m| {
                                                let on = v_mode == m;
                                                div()
                                                    .id(SharedString::from(format!("st-vis-mode-{m}")))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                                    .border_1()
                                                    .border_color(if on { Palette::accent_border() } else { Palette::border() })
                                                    .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match this.backend.vision_set_engine_mode(m) {
                                                            Ok(st) => {
                                                                this.vision_engine = Some(st);
                                                                this.settings_banner = Some(format!("Vision engine set to {m}."));
                                                            }
                                                            Err(e) => this.settings_banner = Some(e),
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(m)
                                            })),
                                    )
                            })
                            .child({
                                let f_mode = self.face_engine.as_ref().map(|f| f.mode.as_str()).unwrap_or("auto");
                                let f_ready = self.face_engine.as_ref().map(|f| f.fast_models_ready || f.quality_models_ready).unwrap_or(false);
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .text_color(Palette::text())
                                            .child(format!("Face Recognition Engine ({})", if f_ready { "Models Ready" } else { "Not Downloaded" })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .children(["auto", "rust", "python"].into_iter().map(|m| {
                                                let on = f_mode == m;
                                                div()
                                                    .id(SharedString::from(format!("st-face-mode-{m}")))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                                    .border_1()
                                                    .border_color(if on { Palette::accent_border() } else { Palette::border() })
                                                    .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match this.backend.faces_set_engine_mode(m) {
                                                            Ok(st) => {
                                                                this.face_engine = Some(st);
                                                                this.settings_banner = Some(format!("Face engine set to {m}."));
                                                            }
                                                            Err(e) => this.settings_banner = Some(e),
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(m)
                                            })),
                                    )
                            }),
                    )
                    // 5. OCR & Watermark Review Queue Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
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
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child("OCR & Watermark Review Queue"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(Palette::surface_elevated())
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child(format!("{} pending", self.ocr_pending_count)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Map watermark aliases to canonical creators and approve detected tags."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded_full()
                                            .bg(Palette::surface_elevated())
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child(format!("{alias_count} aliases")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_1().child(Input::new(&self.ocr_alias_from_input).with_size(ComponentSize::XSmall)))
                                    .child(div().text_xs().text_color(Palette::muted()).child("→"))
                                    .child(div().flex_1().child(Input::new(&self.ocr_alias_to_input).with_size(ComponentSize::XSmall)))
                                    .child(
                                        div()
                                            .id("st-save-alias")
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let from = this.ocr_alias_from_input.read(cx).value().trim().to_string();
                                                let to = this.ocr_alias_to_input.read(cx).value().trim().to_string();
                                                if from.is_empty() || to.is_empty() {
                                                    this.settings_banner = Some("Enter both OCR alias and canonical creator.".to_string());
                                                    cx.notify();
                                                    return;
                                                }
                                                let _ = this.backend.ocr_save_creator_alias(&from, &to);
                                                this.ui_settings.ocr_aliases.push((from, to));
                                                this.persist_settings();
                                                this.ocr_alias_from_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.ocr_alias_to_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.settings_banner =
                                                    Some("OCR creator alias saved to SQLite.".to_string());
                                                cx.notify();
                                            }))
                                            .child("Save Alias"),
                                    ),
                            )
                            .when(!aliases.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .children(aliases.into_iter().enumerate().map(|(i, (from, to))| {
                                            div()
                                                .id(SharedString::from(format!("st-al-del-{i}")))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .px(px(8.0))
                                                .py(px(3.0))
                                                .rounded_full()
                                                .cursor_pointer()
                                                .bg(Palette::accent_soft())
                                                .text_xs()
                                                .text_color(Palette::accent_text())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if i < this.ui_settings.ocr_aliases.len() {
                                                        this.ui_settings.ocr_aliases.remove(i);
                                                        this.persist_settings();
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(format!("{from} → {to}"))
                                                .child(lucide_icon(IconName::X, 10.5, Palette::accent_text()))
                                        })),
                                )
                            })
                            .child({
                                let pending = self
                                    .backend
                                    .ocr_list_detections(Some("pending"))
                                    .unwrap_or_default();
                                let cnt = pending.len();
                                let ids_app: Vec<String> = pending.iter().map(|d| d.id.clone()).collect();
                                let ids_rej = ids_app.clone();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .when(cnt == 0, |d| {
                                        d.child(
                                            div()
                                                .py(px(4.0))
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("No pending OCR or watermark detections to review."),
                                        )
                                    })
                                    .when(cnt > 0, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .text_xs()
                                                .child(div().text_color(Palette::text()).child(format!("{cnt} pending detection(s)")))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap(px(5.0))
                                                        .child(crate::ui::palette::modal_btn(
                                                            "st-ocr-approve-all",
                                                            "Approve All",
                                                            true,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Ok(n) = this.backend.ocr_review_batch(&ids_app, true, Some("creator")) {
                                                                    this.settings_banner = Some(format!("Approved {n} OCR detection(s)."));
                                                                }
                                                                cx.notify();
                                                            }),
                                                        ))
                                                        .child(crate::ui::palette::modal_btn(
                                                            "st-ocr-reject-all",
                                                            "Reject All",
                                                            false,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Ok(n) = this.backend.ocr_review_batch(&ids_rej, false, None) {
                                                                    this.settings_banner = Some(format!("Rejected {n} OCR detection(s)."));
                                                                }
                                                                cx.notify();
                                                            }),
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("st-ocr-pending-scroll")
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.0))
                                                .max_h(px(200.0))
                                                .children(pending.into_iter().enumerate().map(|(di, det)| {
                                                    let did_app = det.id.clone();
                                                    let did_rej = det.id.clone();
                                                    div()
                                                        .id(SharedString::from(format!("st-ocr-det-{di}")))
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(6.0))
                                                        .px(px(8.0))
                                                        .py(px(4.0))
                                                        .rounded(px(6.0))
                                                        .bg(Palette::canvas())
                                                        .text_xs()
                                                        .child(
                                                            div()
                                                                .text_color(Palette::text())
                                                                .truncate()
                                                                .child(format!(
                                                                    "{} → {} ({:.0}%)",
                                                                    det.raw_text,
                                                                    det.normalized_text,
                                                                    det.confidence * 100.0
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(4.0))
                                                                .flex_shrink_0()
                                                                .child(crate::ui::palette::modal_btn(
                                                                    SharedString::from(format!("st-ocr-app-{di}")),
                                                                    "Approve",
                                                                    true,
                                                                    cx.listener(move |this, _, _, cx| {
                                                                        if let Ok(n) = this.backend.ocr_review_batch(&[did_app.clone()], true, Some("creator")) {
                                                                            this.settings_banner = Some(format!("Approved {n} OCR detection."));
                                                                            this.ocr_pending_count = this.backend.ocr_list_detections(Some("pending")).map(|v| v.len()).unwrap_or(0);
                                                                        }
                                                                        cx.notify();
                                                                    }),
                                                                ))
                                                                .child(crate::ui::palette::modal_btn(
                                                                    SharedString::from(format!("st-ocr-rej-{di}")),
                                                                    "Reject",
                                                                    false,
                                                                    cx.listener(move |this, _, _, cx| {
                                                                        if let Ok(n) = this.backend.ocr_review_batch(&[did_rej.clone()], false, None) {
                                                                            this.settings_banner = Some(format!("Rejected {n} OCR detection."));
                                                                            this.ocr_pending_count = this.backend.ocr_list_detections(Some("pending")).map(|v| v.len()).unwrap_or(0);
                                                                        }
                                                                        cx.notify();
                                                                    }),
                                                                )),
                                                        )
                                                }))
                                                .overflow_y_scrollbar(),
                                        )
                                    })
                            }),
                    ),
            )
            .overflow_y_scrollbar(),
            )
    }
}

pub(crate) fn reorder_visible_swap(
    all_ids: &[String],
    visible_ids: &[String],
    target_id: &str,
    move_up: bool,
) -> Option<Vec<String>> {
    let vis_pos = visible_ids.iter().position(|id| id == target_id)?;
    let neighbor_id = if move_up {
        if vis_pos == 0 {
            return None;
        }
        &visible_ids[vis_pos - 1]
    } else {
        if vis_pos + 1 >= visible_ids.len() {
            return None;
        }
        &visible_ids[vis_pos + 1]
    };
    let pos_a = all_ids.iter().position(|id| id == target_id)?;
    let pos_b = all_ids.iter().position(|id| id == neighbor_id)?;
    let mut out = all_ids.to_vec();
    out.swap(pos_a, pos_b);
    Some(out)
}

impl Render for MediaShackApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .track_focus(&self.filter_focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_filter_key_down(ev, window, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                let dropped: Vec<std::path::PathBuf> = paths.paths().to_vec();
                if dropped.is_empty() {
                    return;
                }
                if cfg!(debug_assertions) && !this.ui_settings.allow_external_files {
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
                    .when(self.palette_open, |el| el.opacity(0.32))
                    .child(self.render_tab_bar(cx))
                    .when(!self.settings_open && !self.library_view_active, |el| {
                        el.child(self.render_action_bar(cx))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .bg(Palette::canvas())
                            .when(self.settings_open, |el| el.child(self.render_settings_view(cx)))
                            .when(!self.settings_open && self.library_view_active, |el| {
                                el.child(self.render_library_view(cx))
                            })
                            .when(!self.settings_open && !self.library_view_active, |el| {
                                el.child(self.render_workspace_main(cx))
                                    .when(self.sidebar_open, |el| el.child(self.render_sidebar(cx)))
                            }),
                    )
                    .when(self.ui_settings.show_status_bar, |el| {
                        el.child(self.render_status_bar(cx))
                    }),
            )
            .children(self.render_phase1_modals(cx))
            .when(self.preview_compare_open, |el| {
                el.child(self.render_preview_compare_modal(cx))
            })
            .when(self.tasks_modal_open, |el| {
                el.child(self.render_tasks_modal(cx))
            })
    }
}

const CTRL_BAR_HEIGHT: f32 = 30.0;
const CTRL_BAR_RADIUS: f32 = 8.0;
const CTRL_BAR_INNER_HEIGHT: f32 = 24.0;
const CTRL_BAR_INNER_RADIUS: f32 = 6.0;

fn toolbar_control_btn(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(CTRL_BAR_HEIGHT))
        .rounded(px(CTRL_BAR_RADIUS))
        .cursor_pointer()
        .border_1()
        .border_color(if active {
            Palette::accent_border()
        } else {
            Palette::border()
        })
        .bg(if active {
            Palette::accent_soft()
        } else {
            Palette::surface_elevated()
        })
        .text_xs()
        .text_color(if active {
            Palette::accent_text()
        } else {
            Palette::text()
        })
}

fn toolbar_seg_group() -> Div {
    div()
        .flex()
        .items_center()
        .h(px(CTRL_BAR_HEIGHT))
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(CTRL_BAR_RADIUS))
        .bg(Palette::seg_track())
        .border_1()
        .border_color(Palette::border())
}

pub(super) fn lucide_icon(name: IconName, sz: f32, color: Rgba) -> Icon {
    Icon::new(name).with_size(px(sz)).text_color(color)
}

pub(super) fn format_bytes_pub(bytes: u64) -> String {
    format_bytes(bytes)
}

pub(super) fn format_duration_pub(secs: Option<f64>) -> String {
    format_duration(secs)
}

fn mode_icon_name(mode: TabType) -> IconName {
    match mode {
        TabType::Explore => IconName::Search,
        TabType::Encode => IconName::Zap,
        TabType::Organize => IconName::FolderOpen,
        TabType::Repair => IconName::Wrench,
    }
}

fn mode_accent_color(mode: TabType) -> Rgba {
    if Palette::is_high_contrast() {
        return Palette::accent_text();
    }
    if Palette::is_light() {
        return match mode {
            TabType::Explore => rgb(0x0284C7),
            TabType::Encode => rgb(0x059669),
            TabType::Organize => rgb(0xB45309),
            TabType::Repair => rgb(0xE11D48),
        };
    }
    match mode {
        TabType::Explore => rgb(0x38BDF8),
        TabType::Encode => rgb(0x34D399),
        TabType::Organize => rgb(0xFBBF24),
        TabType::Repair => rgb(0xFB7185),
    }
}


fn mode_full_label(mode: TabType) -> &'static str {
    match mode {
        TabType::Explore => "Explore & Triage",
        TabType::Encode => "Transcode Queue",
        TabType::Organize => "Organize & Deduplicate",
        TabType::Repair => "Repair Videos",
    }
}

fn format_duration(secs: Option<f64>) -> String {
    let Some(s) = secs else {
        return "—".to_string();
    };
    let total = s.max(0.0) as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let r = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{r:02}")
    } else {
        format!("{m}:{r:02}")
    }
}

fn format_bitrate(mbps: Option<f64>) -> String {
    match mbps {
        Some(v) if v >= 10.0 => format!("{v:.1} Mbps"),
        Some(v) if v > 0.0 => format!("{v:.2} Mbps"),
        _ => "—".to_string(),
    }
}

fn format_compact_count(n: usize) -> String {
    if n >= 10_000 {
        format!("{}k", n / 1_000)
    } else {
        n.to_string()
    }
}

fn format_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn status_label(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Listed => "Listed",
        JobStatus::Queued => "Queued",
        JobStatus::Probing => "Probing",
        JobStatus::Ready => "Ready",
        JobStatus::NeedsAttention => "Attention",
        JobStatus::Encoding => "Encoding",
        JobStatus::Verifying => "Verifying",
        JobStatus::Publishing => "Publishing",
        JobStatus::Completed => "Completed",
        JobStatus::BelowSavingsTarget => "Kept Orig",
        JobStatus::Failed => "Failed",
        JobStatus::Canceled => "Canceled",
        JobStatus::Interrupted => "Interrupted",
    }
}

fn status_bg(status: JobStatus) -> Rgba {
    match status {
        JobStatus::Completed => Palette::ok_soft(),
        JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing => Palette::accent_soft(),
        JobStatus::Failed | JobStatus::NeedsAttention => Palette::danger_soft(),
        JobStatus::BelowSavingsTarget | JobStatus::Canceled | JobStatus::Interrupted => {
            Palette::warn_soft()
        }
        _ => Palette::surface_elevated(),
    }
}

fn status_fg(status: JobStatus) -> Rgba {
    match status {
        JobStatus::Completed => Palette::ok(),
        JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing => Palette::accent_text(),
        JobStatus::Failed | JobStatus::NeedsAttention => Palette::danger(),
        JobStatus::BelowSavingsTarget | JobStatus::Canceled | JobStatus::Interrupted => {
            Palette::warn()
        }
        _ => Palette::muted(),
    }
}

fn codec_pill_colors(codec: &str) -> (Rgba, Rgba) {
    let light = Palette::is_light();
    match codec {
        "AV1" => {
            if light {
                (rgba(0xB453091A), rgb(0x92400E))
            } else {
                (rgba(0xF59E0B26), rgb(0xFBBF24))
            }
        }
        "HEVC" | "H265" => (Palette::accent_soft(), Palette::accent_text()),
        "PRORES" => {
            if light {
                (rgba(0x7E22CE1A), rgb(0x6B21A8))
            } else {
                (rgba(0xA855F722), rgb(0xD8B4FE))
            }
        }
        "H264" | "AVC1" => (Palette::surface_elevated(), Palette::text()),
        _ => (Palette::surface_elevated(), Palette::muted()),
    }
}

fn stats_kpi_card(
    title: &str,
    value: String,
    sub1: String,
    sub2: String,
    value_color: Rgba,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(4.0))
        .p(px(12.0))
        .rounded(px(12.0))
        .bg(Palette::surface())
        .border_1()
        .border_color(Palette::border())
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(Palette::muted())
                .child(title.to_string()),
        )
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .text_color(value_color)
                .child(value),
        )
        .child(div().text_xs().text_color(Palette::text()).child(sub1))
        .child(div().text_xs().text_color(Palette::muted()).child(sub2))
}

fn render_dist_chart_card(
    title: &str,
    subtitle: &str,
    items: Vec<(&str, usize, u64, Rgba)>,
    total_count: usize,
) -> impl IntoElement {
    let max_cnt = items.iter().map(|i| i.1).max().unwrap_or(1).max(1);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(8.0))
        .p(px(14.0))
        .rounded(px(12.0))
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
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(subtitle.to_string()),
                ),
        )
        .children(items.into_iter().map(move |(label, cnt, bytes, color)| {
            let bar_w = if cnt == 0 {
                0.01
            } else {
                ((cnt as f32) / (max_cnt as f32)).clamp(0.03, 1.0)
            };
            let pct = (cnt as f64 / total_count as f64) * 100.0;
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_xs()
                        .child(div().text_color(Palette::text()).child(label.to_string()))
                        .child(div().text_color(Palette::muted()).child(format!(
                            "{} ({:.1}%) · {}",
                            format_thousands(cnt),
                            pct,
                            format_bytes(bytes)
                        ))),
                )
                .child(
                    div()
                        .h(px(7.0))
                        .w_full()
                        .rounded_full()
                        .bg(Palette::canvas())
                        .overflow_hidden()
                        .child(div().h_full().w(relative(bar_w)).rounded_full().bg(color)),
                )
        }))
}

fn render_toggle_pill(on: bool) -> impl IntoElement {
    div()
        .w(px(36.0))
        .h(px(20.0))
        .px(px(2.0))
        .rounded_full()
        .border_1()
        .flex()
        .items_center()
        .flex_shrink_0()
        .when(on, |s| {
            s.justify_end()
                .bg(Palette::accent())
                .border_color(Palette::accent())
        })
        .when(!on, |s| {
            s.justify_start()
                .bg(Palette::surface_elevated())
                .border_color(Palette::border_strong())
        })
        .child(
            div()
                .w(px(14.0))
                .h(px(14.0))
                .rounded_full()
                .bg(if on {
                    Palette::accent_fg()
                } else {
                    Palette::muted()
                }),
        )
}

fn settings_tool_status_row(
    title: &str,
    sub: &str,
    badge: &str,
    ok: bool,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .py(px(4.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .min_w_0()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Palette::text())
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .truncate()
                        .child(sub.to_string()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(2.0))
                .rounded_full()
                .bg(if ok {
                    Palette::ok_soft()
                } else {
                    Palette::surface_elevated()
                })
                .text_xs()
                .text_color(if ok {
                    Palette::ok()
                } else {
                    Palette::muted()
                })
                .child(badge.to_string()),
        )
}

fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1000.0 && idx < UNITS.len() - 1 {
        val /= 1000.0;
        idx += 1;
    }
    if val >= 100.0 {
        format!("{val:.0} {}", UNITS[idx])
    } else if val >= 10.0 {
        format!("{val:.1} {}", UNITS[idx])
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}

fn extract_ffmpeg_short_version(raw: &str) -> Option<String> {
    for token in raw.split(|c: char| !c.is_ascii_digit() && c != '.') {
        if token.is_empty() || token.starts_with('.') || token.ends_with('.') {
            continue;
        }
        let parts: Vec<&str> = token.split('.').collect();
        if (parts.len() == 2 || parts.len() == 3)
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(token.to_string());
        }
    }
    None
}

/// Apply a face-grouping consent toggle against the authoritative backend store.
/// Returns `Ok(authoritative)` when the write succeeds, or `Err((authoritative, err))` when
/// the write fails so the UI never displays an unsaved value.
fn apply_face_consent_toggle<FSet, FGet>(
    current: bool,
    desired: bool,
    set_fn: FSet,
    get_fn: FGet,
) -> Result<bool, (bool, String)>
where
    FSet: FnOnce(bool) -> Result<(), String>,
    FGet: FnOnce() -> Result<bool, String>,
{
    match set_fn(desired) {
        Ok(()) => Ok(get_fn().unwrap_or(desired)),
        Err(err) => {
            let authoritative = get_fn().unwrap_or(current);
            Err((authoritative, err))
        }
    }
}

/// Returns the earliest retry deadline among visible source paths that are not yet cached or in-flight.
pub(super) fn earliest_visible_poster_retry_deadline<'a, I>(
    visible_paths: I,
    cached: &std::collections::HashMap<String, std::path::PathBuf>,
    inflight: &std::collections::HashSet<String>,
    retry_after: &std::collections::HashMap<String, std::time::Instant>,
) -> Option<std::time::Instant>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut earliest: Option<std::time::Instant> = None;
    for src in visible_paths {
        if src.is_empty() || src.starts_with("mock://") {
            continue;
        }
        if cached.contains_key(src) || inflight.contains(src) {
            continue;
        }
        if let Some(&deadline) = retry_after.get(src) {
            earliest = Some(match earliest {
                Some(prev) => prev.min(deadline),
                None => deadline,
            });
        }
    }
    earliest
}

#[cfg(test)]
mod app_shell_tests {
    use super::{apply_face_consent_toggle, earliest_visible_poster_retry_deadline};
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
        assert!(cached.contains_key("/tmp/a.mp4"), "recovered visible poster must be cached");

        // Next wake-up now targets remaining visible item B.
        let next_wake = earliest_visible_poster_retry_deadline(
            visible.iter().copied(),
            &cached,
            &inflight,
            &retry_after,
        );
        assert_eq!(next_wake, Some(d_b));
    }
}
