use crate::backend::{AppUiSettings, OptionalToolsInfo};
use crate::models::{
    CompatOverrides, EncodeRecipe, JobProgressEvent, JobRecord, JobStatus, QueuePreflightReport,
};
use crate::mpv_player::{MpvPlayer, MpvStatus};
use crate::ui::palette::{
    BatchReviewModalState, CommandPaletteView, DeleteOutputModalState, DeleteSourceModalState,
    DequeueJobsModalState, PendingCleanupConsent, ReplaceLargerModalState, SaveNameKind,
};
use crate::ui::preview_modal::{InlinePreviewCompareState, PreviewCompareState};
use crate::ui::slider::MediaSlider;
use gpui_kit::component::input::InputState;
use gpui_kit::{Entity, FocusHandle, RenderImage, ScrollHandle, Task, UniformListScrollHandle};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SidebarTab {
    Setup,
    JobDetails,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct RunningEncodeDisplay {
    pub(in crate::ui) job_id: String,
    pub(in crate::ui) queue_id: String,
    pub(in crate::ui) queue_name: String,
    pub(in crate::ui) file_name: String,
    pub(in crate::ui) pct: Option<f64>,
    pub(in crate::ui) speed_label: String,
    pub(in crate::ui) eta_label: String,
    pub(in crate::ui) status: JobStatus,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct WaitingQueueDisplay {
    pub(in crate::ui) queue_id: String,
    pub(in crate::ui) queue_name: String,
    pub(in crate::ui) waiting_count: usize,
    pub(in crate::ui) next_file_name: Option<String>,
    pub(in crate::ui) waiting_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SearchMode {
    Name,
    Path,
    Regex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TextRuleAction {
    Include,
    Exclude,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TextRuleTarget {
    Any,
    Path,
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TextRuleMode {
    Text,
    Regex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TextIncludeMatch {
    All,
    Any,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) struct TextFilterRule {
    pub(super) id: u64,
    pub(super) action: TextRuleAction,
    pub(super) target: TextRuleTarget,
    pub(super) mode: TextRuleMode,
    pub(super) value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum CodecFilter {
    All,
    H264,
    Hevc,
    Av1,
    ProRes,
    NonModern,
    ModernOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ExploreFilter {
    All,
    Unreviewed,
    Compress,
    Protected,
    Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ExploreSmartFilter {
    None,
    Legacy,
    Uhd,
    HighBitrate,
    Large,
    Unprobed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SortBy {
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
    pub(super) fn toggle(self, primary: Self, alternate: Self) -> Self {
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
pub(in crate::ui) enum CustomFilterField {
    Size,
    Bitrate,
    Resolution,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ViewDisplayMode {
    List,
    Gallery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum GalleryCardSize {
    Small,
    Medium,
    Large,
    ExtraLarge,
}

impl GalleryCardSize {
    pub(in crate::ui) const ALL: [Self; 4] = [
        Self::Small,
        Self::Medium,
        Self::Large,
        Self::ExtraLarge,
    ];

    pub(in crate::ui) fn short_label(self) -> &'static str {
        match self {
            Self::Small => "S",
            Self::Medium => "M",
            Self::Large => "L",
            Self::ExtraLarge => "XL",
        }
    }

    pub(in crate::ui) fn as_str(self) -> &'static str {
        match self {
            Self::Small => "sm",
            Self::Medium => "md",
            Self::Large => "lg",
            Self::ExtraLarge => "xl",
        }
    }

    pub(in crate::ui) fn from_str(s: &str) -> Self {
        match s {
            "sm" => Self::Small,
            "lg" => Self::Large,
            "xl" => Self::ExtraLarge,
            _ => Self::Medium,
        }
    }

    pub(in crate::ui) fn card_width(self) -> f32 {
        match self {
            Self::Small => 184.0,
            Self::Medium => 236.0,
            Self::Large => 300.0,
            Self::ExtraLarge => 372.0,
        }
    }

    pub(in crate::ui) fn thumb_height(self) -> f32 {
        match self {
            Self::Small => 104.0,
            Self::Medium => 132.0,
            Self::Large => 168.0,
            Self::ExtraLarge => 209.0,
        }
    }
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(in crate::ui) struct VideoListColWidths {
    pub(super) codec: f32,
    pub(super) res: f32,
    pub(super) dur: f32,
    pub(super) size: f32,
    pub(super) bitrate: f32,
    pub(super) status: f32,
    pub(super) actions: f32,
}

impl Default for VideoListColWidths {
    fn default() -> Self {
        Self {
            codec: 64.0,
            res: 84.0,
            dur: 66.0,
            size: 70.0,
            bitrate: 78.0,
            status: 106.0,
            actions: 84.0,
        }
    }
}

impl VideoListColWidths {
    pub(super) fn clamped(self) -> Self {
        Self {
            codec: self.codec.clamp(48.0, 180.0),
            res: self.res.clamp(64.0, 220.0),
            dur: self.dur.clamp(44.0, 180.0),
            size: self.size.clamp(52.0, 180.0),
            bitrate: self.bitrate.clamp(56.0, 200.0),
            status: self.status.clamp(76.0, 280.0),
            actions: self.actions.clamp(68.0, 180.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum MetricBarKind {
    Size,
    Bitrate,
    Duration,
    Off,
}


/// Filtering, search, sorting, and cached row-index metrics for the active tab.
pub(in crate::ui) struct FilterState {
    pub(in crate::ui) search_mode: SearchMode,
    pub(in crate::ui) search_query: String,
    pub(in crate::ui) search_input: Entity<InputState>,
    pub(in crate::ui) text_rules: Vec<TextFilterRule>,
    pub(in crate::ui) text_include_match: TextIncludeMatch,
    pub(in crate::ui) text_rule_seq: u64,
    pub(in crate::ui) text_rule_draft_action: TextRuleAction,
    pub(in crate::ui) text_rule_draft_target: TextRuleTarget,
    pub(in crate::ui) text_rule_draft_mode: TextRuleMode,
    pub(in crate::ui) text_rule_input: Entity<InputState>,
    pub(in crate::ui) text_rule_errors: HashMap<u64, String>,
    pub(in crate::ui) filters_drawer_open: bool,
    pub(in crate::ui) filter_focus_handle: FocusHandle,
    pub(in crate::ui) active_filter_input: Option<CustomFilterField>,
    pub(in crate::ui) size_input_text: String,
    pub(in crate::ui) size_unit_gb: bool,
    pub(in crate::ui) bitrate_input_text: String,
    pub(in crate::ui) res_input_text: String,
    pub(in crate::ui) dur_input_text: String,
    pub(in crate::ui) dur_unit: &'static str,
    pub(in crate::ui) codec_filter: CodecFilter,
    pub(in crate::ui) selected_codecs: HashSet<&'static str>,
    pub(in crate::ui) status_filter: &'static str,
    pub(in crate::ui) size_min_mb: f64,
    pub(in crate::ui) size_lt: bool,
    pub(in crate::ui) bitrate_mbps: f64,
    pub(in crate::ui) bitrate_lt: bool,
    pub(in crate::ui) res_height: u32,
    pub(in crate::ui) res_lt: bool,
    pub(in crate::ui) dur_secs: u32,
    pub(in crate::ui) dur_lt: bool,
    pub(in crate::ui) explore_filter: ExploreFilter,
    pub(in crate::ui) explore_smart_filter: ExploreSmartFilter,
    pub(in crate::ui) explore_codec_bucket: Option<String>,
    pub(in crate::ui) sort_by: SortBy,
    pub(in crate::ui) last_filter_ms: f64,
    pub(in crate::ui) cached_filtered_indices: Vec<usize>,
    pub(in crate::ui) cached_active_count: usize,
    pub(in crate::ui) cached_ready_count: usize,
    pub(in crate::ui) cached_waiting_ids: Arc<Vec<String>>,
    pub(in crate::ui) cached_modern_count: usize,
    pub(in crate::ui) cached_explore_counts: (usize, usize, usize, usize, usize),
    pub(in crate::ui) cached_codec_counts: (usize, usize, usize, usize),
    pub(in crate::ui) cached_status_counts: (usize, usize, usize, usize, usize, usize),
    pub(in crate::ui) cached_total_bytes: u64,
    pub(in crate::ui) cached_max_bytes: u64,
    pub(in crate::ui) cached_max_bitrate: f64,
    pub(in crate::ui) cached_max_duration: f64,
}

/// Transcode view layout, encode setup controls, queue coordination, and batch-resolve modals.
pub(in crate::ui) struct TranscodeState {
    pub(in crate::ui) active_progress: Option<JobProgressEvent>,
    pub(in crate::ui) active_progresses: HashMap<String, JobProgressEvent>,
    pub(in crate::ui) encode_run_order: HashMap<String, u64>,
    pub(in crate::ui) next_encode_run_seq: u64,
    pub(in crate::ui) running_encodes_popover_open: bool,
    pub(in crate::ui) dismissed_paused_banner_tabs: HashSet<String>,
    pub(in crate::ui) dismissed_pending_probes_banner_tabs: HashSet<String>,
    pub(in crate::ui) dismissed_drive_offline_banner_tabs: HashSet<String>,
    pub(in crate::ui) view_display_mode: ViewDisplayMode,
    pub(in crate::ui) show_row_num_col: bool,
    pub(in crate::ui) show_preview_col: bool,
    pub(in crate::ui) show_codec_col: bool,
    pub(in crate::ui) show_res_col: bool,
    pub(in crate::ui) show_dur_col: bool,
    pub(in crate::ui) show_size_col: bool,
    pub(in crate::ui) show_bitrate_col: bool,
    pub(in crate::ui) show_status_col: bool,
    pub(in crate::ui) video_col_widths: VideoListColWidths,
    pub(in crate::ui) video_resizing_col: Option<(&'static str, f32, f32)>,
    pub(in crate::ui) columns_menu_open: bool,
    pub(in crate::ui) metric_bar_kind: MetricBarKind,
    pub(in crate::ui) metric_bar_menu_open: bool,
    pub(in crate::ui) gallery_card_size: GalleryCardSize,
    pub(in crate::ui) gallery_viewport_width: f32,
    pub(in crate::ui) scroll_handle: UniformListScrollHandle,
    pub(in crate::ui) gallery_scroll_handle: UniformListScrollHandle,
    pub(in crate::ui) crf_slider: Entity<MediaSlider>,
    pub(in crate::ui) fgs_slider: Entity<MediaSlider>,
    pub(in crate::ui) job_edit_crf_slider: Entity<MediaSlider>,
    pub(in crate::ui) job_edit_fgs_slider: Entity<MediaSlider>,
    pub(in crate::ui) tab_setup_sync: super::tab_setup_sync::TabSetupSync,
    pub(in crate::ui) syncing_setup_controls: bool,
    pub(in crate::ui) setup_inputs_queue_id: String,
    pub(in crate::ui) tune_menu_open: bool,
    pub(in crate::ui) aq_menu_open: bool,
    pub(in crate::ui) custom_flags_menu_open: bool,
    pub(in crate::ui) setup_advanced_open: bool,
    pub(in crate::ui) setup_command_open: bool,
    pub(in crate::ui) setup_help_open: HashSet<&'static str>,
    pub(in crate::ui) enc_actions_menu_open: bool,
    pub(in crate::ui) confirm_delete_preset_id: Option<String>,
    pub(in crate::ui) custom_flags_input: Entity<InputState>,
    pub(in crate::ui) output_tmpl_input: Entity<InputState>,
    pub(in crate::ui) regex_find_input: Entity<InputState>,
    pub(in crate::ui) regex_replace_input: Entity<InputState>,
    pub(in crate::ui) stats_view_active: bool,
    pub(in crate::ui) stats_top_by_bitrate: bool,
    pub(in crate::ui) queue_view_active: bool,
    pub(in crate::ui) queue_checked_ids: HashSet<String>,
    pub(in crate::ui) queue_checked_anchor: Option<String>,
    pub(in crate::ui) preflight_report: Option<QueuePreflightReport>,
    pub(in crate::ui) preflight_in_flight: bool,
    pub(in crate::ui) video_reviews_in_flight: HashSet<String>,
    pub(in crate::ui) queue_launch_in_flight: bool,
    pub(in crate::ui) file_verifications: std::collections::HashMap<
        uuid::Uuid, (String, Option<crate::queue_ops::OutputRemovalProgress>),
    >,
    pub(in crate::ui) preparing_removal: bool,
    pub(in crate::ui) applying_waiting: bool,
    pub(in crate::ui) job_edit_id: Option<String>,
    pub(in crate::ui) job_edit_dest_input: Entity<InputState>,
    pub(in crate::ui) job_edit_custom_flags_input: Entity<InputState>,
    pub(in crate::ui) job_edit_recipe: EncodeRecipe,
    pub(in crate::ui) job_edit_compat_overrides: CompatOverrides,
    pub(in crate::ui) job_edit_file_name: String,
    pub(in crate::ui) job_edit_status_label: String,
    pub(in crate::ui) job_edit_orig_dest: String,
    pub(in crate::ui) job_edit_can_apply: bool,
    pub(in crate::ui) job_edit_can_requeue: bool,
    pub(in crate::ui) job_edit_requeue_block_reason: Option<String>,
    pub(in crate::ui) job_edit_is_listed: bool,
    pub(in crate::ui) job_edit_source_path: String,
    pub(in crate::ui) job_edit_source_rel_path: String,
    pub(in crate::ui) job_edit_auto_dest: bool,
    pub(in crate::ui) job_edit_confirm_dup_requeue: bool,
    pub(in crate::ui) job_edit_preset_name_input: Entity<InputState>,
    pub(in crate::ui) job_edit_preset_editor_open: bool,
    pub(in crate::ui) job_edit_preset_overwrite_id: Option<String>,
    pub(in crate::ui) job_edit_confirm_delete_preset_id: Option<String>,
    pub(in crate::ui) job_edit_custom_flags_menu_open: bool,
    pub(in crate::ui) job_edit_collapsed_sections: HashSet<&'static str>,
    pub(in crate::ui) job_edit_help: Option<(&'static str, &'static str, FocusHandle)>,
    pub(in crate::ui) job_edit_help_focus: [FocusHandle; crate::ui::palette::RECIPE_HELP_FOCUS_COUNT],
    pub(in crate::ui) job_edit_scroll_handle: ScrollHandle,
    pub(in crate::ui) batch_resolve_scroll_handle: ScrollHandle,
    pub(in crate::ui) batch_review_scroll_handle: ScrollHandle,
    pub(in crate::ui) modal_scroll_focus_pending: bool,
    pub(in crate::ui) batch_compat_fixing: bool,
    pub(in crate::ui) detail_job_id: Option<String>,
    pub(in crate::ui) copy_review: Option<crate::ui::job_details::CopyReviewPanel>,
    pub(in crate::ui) detail_job_record: Option<JobRecord>,
    pub(in crate::ui) pending_cleanup_consent: Option<PendingCleanupConsent>,
    pub(in crate::ui) skip_confirm_replace_original_session: bool,
    pub(in crate::ui) skip_confirm_replace_larger_session: bool,
    pub(in crate::ui) replace_larger_modal: Option<ReplaceLargerModalState>,
    pub(in crate::ui) batch_review_modal: Option<BatchReviewModalState>,
    pub(in crate::ui) batch_review_in_flight: bool,
    pub(in crate::ui) replace_in_flight_sources: HashSet<String>,
    pub(in crate::ui) probe_reload_in_flight_job_ids: HashSet<String>,
    pub(in crate::ui) batch_resolve_open: bool,
    pub(in crate::ui) batch_resolve_confirm_perm_delete: bool,
    pub(in crate::ui) batch_resolve_job_ids: Vec<String>,
    pub(in crate::ui) batch_resolve_dest_input: Entity<InputState>,
    pub(in crate::ui) batch_resolve_candidates: Vec<crate::models::CleanupCandidate>,
    pub(in crate::ui) batch_resolve_loading: bool,
    pub(in crate::ui) batch_resolve_error: Option<String>,
    pub(in crate::ui) batch_resolve_gen: u64,
}

/// Inline libmpv/frame preview playback, comparison state, storyboards, and poster thumbnail cache.
pub(in crate::ui) struct PreviewState {
    pub(in crate::ui) mpv_initializing: bool,
    pub(in crate::ui) mpv_status: MpvStatus,
    pub(in crate::ui) mpv_player: Option<MpvPlayer>,
    pub(in crate::ui) preview_job_id: Option<String>,
    pub(in crate::ui) preview_playing: bool,
    pub(in crate::ui) preview_muted: bool,
    pub(in crate::ui) preview_time_secs: f64,
    pub(in crate::ui) preview_duration_secs: f64,
    pub(in crate::ui) preview_render_image: Option<Arc<RenderImage>>,
    pub(in crate::ui) preview_frame_path: Option<std::path::PathBuf>,
    pub(in crate::ui) preview_frame_loading: bool,
    pub(in crate::ui) preview_frame_error: Option<String>,
    pub(in crate::ui) preview_playback_gen: u64,
    pub(in crate::ui) preview_seek_gen: u64,
    pub(in crate::ui) preview_seek_slider: Entity<MediaSlider>,
    pub(in crate::ui) compare_seek_slider: Entity<MediaSlider>,
    pub(in crate::ui) inline_compare_seek_slider: Entity<MediaSlider>,
    pub(in crate::ui) preview_compare_open: bool,
    pub(in crate::ui) preview_popup_open: bool,
    pub(in crate::ui) storyboard_frames: Option<(String, Vec<(f64, std::path::PathBuf)>)>,
    pub(in crate::ui) storyboard_loading: bool,
    pub(in crate::ui) storyboard_error: Option<String>,
    pub(in crate::ui) compare_state: PreviewCompareState,
    pub(in crate::ui) inline_compare: InlinePreviewCompareState,
    pub(in crate::ui) poster_cache_paths: HashMap<String, std::path::PathBuf>,
    pub(in crate::ui) poster_inflight_keys: HashSet<String>,
    pub(in crate::ui) poster_retry_after: HashMap<String, std::time::Instant>,
    pub(in crate::ui) poster_error_by_source: HashMap<String, String>,
    pub(in crate::ui) poster_last_visible_range: std::ops::Range<usize>,
    pub(in crate::ui) poster_scroll_debounce_gen: u64,
    pub(in crate::ui) poster_tab_preload_gen: u64,
    pub(in crate::ui) poster_bg_loading_active: bool,
    pub(in crate::ui) poster_prewarm_active_qid: Option<String>,
    pub(in crate::ui) poster_warmed_tabs: HashSet<String>,
    pub(in crate::ui) poster_warm_total: usize,
    pub(in crate::ui) poster_warm_done: usize,
    pub(in crate::ui) poster_retry_wake_at: Option<std::time::Instant>,
    pub(in crate::ui) poster_retry_wake_gen: u64,
    pub(in crate::ui) preview_frame_task: Option<Task<()>>,
    pub(in crate::ui) preview_seek_task: Option<Task<()>>,
    pub(in crate::ui) preview_playback_task: Option<Task<()>>,
    pub(in crate::ui) storyboard_task: Option<Task<()>>,
}

/// The review queue is fetched on entry/Refresh, never synchronously during a render.
#[derive(Default)]
pub(in crate::ui) struct OcrReviewState {
    pub(in crate::ui) items: Arc<Vec<crate::intelligence::OcrDetectionRecord>>,
    pub(in crate::ui) eligible_count: usize,
    pub(in crate::ui) page: usize,
    pub(in crate::ui) busy: bool,
    pub(in crate::ui) can_stop: bool,
    pub(in crate::ui) stop: bool,
    pub(in crate::ui) progress: Option<String>,
    pub(in crate::ui) error: Option<String>,
}

/// Settings tab UI state, appearance sliders, AI engine status, cache overview, and background task policy.
pub(in crate::ui) struct SettingsState {
    pub(in crate::ui) settings_open: bool,
    pub(in crate::ui) settings_tab_mounted: bool,
    pub(in crate::ui) settings_view: Entity<super::settings_view::SettingsView>,
    pub(in crate::ui) ui_settings: AppUiSettings,
    pub(in crate::ui) optional_tools: OptionalToolsInfo,
    pub(in crate::ui) tools_modal_open: bool,
    pub(in crate::ui) tools_advanced_open: bool,
    pub(in crate::ui) ffmpeg_banner_dismissed: bool,
    pub(in crate::ui) prev_cpu_times: Option<media_shack_core::platform::SystemCpuTimes>,
    pub(in crate::ui) cpu_usage_pct: Option<f32>,
    pub(in crate::ui) cpu_poll_running: bool,
    pub(in crate::ui) update_checking: bool,
    pub(in crate::ui) update_badge_text: String,
    pub(in crate::ui) settings_banner: Option<String>,
    pub(in crate::ui) settings_banner_is_error: bool,
    pub(in crate::ui) titlebar_alpha_slider: Entity<MediaSlider>,
    pub(in crate::ui) bg_alpha_slider: Entity<MediaSlider>,
    pub(in crate::ui) llm_endpoint_input: Entity<InputState>,
    pub(in crate::ui) llm_model_input: Entity<InputState>,
    pub(in crate::ui) llm_api_key_input: Entity<InputState>,
    pub(in crate::ui) ocr_alias_from_input: Entity<InputState>,
    pub(in crate::ui) ocr_alias_to_input: Entity<InputState>,
    pub(in crate::ui) ocr_engine: Option<crate::intelligence::OcrEngineStatus>,
    pub(in crate::ui) ocr_review: OcrReviewState,
    pub(in crate::ui) vision_engine: Option<crate::intelligence::VisionEngineStatus>,
    pub(in crate::ui) face_engine: Option<crate::intelligence::FaceEngineStatus>,
    pub(in crate::ui) ocr_downloading: bool,
    pub(in crate::ui) ocr_download_error: Option<String>,
    pub(in crate::ui) resource_downloading: Option<String>,
    pub(in crate::ui) resource_download_error: Option<String>,
    pub(in crate::ui) cache_overview: Option<crate::cache::CacheOverview>,
    pub(in crate::ui) cache_busy: bool,
    pub(in crate::ui) bg_task_policy: media_shack_core::tasks::BackgroundTaskPolicy,
    pub(in crate::ui) bg_tasks_popover_open: bool,
    pub(in crate::ui) bg_last_run_at: HashMap<&'static str, i64>,
}

impl SettingsState {
    pub(in crate::ui) fn set_banner(&mut self, msg: impl Into<String>) {
        self.settings_banner = Some(msg.into());
        self.settings_banner_is_error = false;
    }

    pub(in crate::ui) fn set_error_banner(&mut self, msg: impl Into<String>) {
        self.settings_banner = Some(msg.into());
        self.settings_banner_is_error = true;
    }
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct AppMessageEntry {
    pub(in crate::ui) id: u64,
    pub(in crate::ui) message: String,
    pub(in crate::ui) is_error: bool,
    pub(in crate::ui) timestamp_label: String,
    pub(in crate::ui) read: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum MessageCenterFilter {
    All,
    Errors,
}

/// Command palette, tab/video rename modals, delete source modal, and preset/profile save-name modal state.
pub(in crate::ui) struct PaletteState {
    // Phase 1–4 feature parity state
    pub(in crate::ui) palette_open: bool,
    pub(in crate::ui) palette_view: Entity<CommandPaletteView>,
    pub(in crate::ui) rename_tab_id: Option<String>,
    pub(in crate::ui) rename_tab_input: Entity<InputState>,
    pub(in crate::ui) rename_video_job_id: Option<String>,
    pub(in crate::ui) rename_video_orig_name: String,
    pub(in crate::ui) rename_video_input: Entity<InputState>,
    pub(in crate::ui) rename_video_busy: bool,
    pub(in crate::ui) delete_source_modal: Option<DeleteSourceModalState>,
    pub(in crate::ui) delete_output_modal: Option<DeleteOutputModalState>,
    pub(in crate::ui) dequeue_jobs_modal: Option<DequeueJobsModalState>,
    pub(in crate::ui) save_name_kind: Option<SaveNameKind>,
    pub(in crate::ui) save_name_input: Entity<InputState>,
}
