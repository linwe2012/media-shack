//! Resource tabs own presentation state. Input subscriptions and media/cache
//! services stay on the app, and row/index data are never copied into a tab.
use super::{state::*, JobRowSummary, MediaShackApp, UiMetaSnapshot};
use crate::ui::queue_view::{QueuePageColWidths, QueuePageVisibleCols, TelemetryChartMetric};
use gpui_kit::component::input::InputState;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::mem;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct TableViews {
    pub(super) owner: String,
    pub(super) saved: serde_json::Map<String, serde_json::Value>,
    parked: HashMap<String, TableView>,
}

impl FilterState {
    pub(super) fn initial(
        search_input: Entity<InputState>,
        text_rule_input: Entity<InputState>,
        filter_focus_handle: FocusHandle,
    ) -> Self {
        Self {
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
            filter_focus_handle,
            active_filter_input: None,
            size_input_text: String::new(),
            size_unit_gb: true,
            bitrate_input_text: String::new(),
            res_input_text: String::new(),
            dur_input_text: String::new(),
            dur_unit: "m",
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
            explore_filter: ExploreFilter::All,
            explore_smart_filter: ExploreSmartFilter::None,
            explore_codec_bucket: None,
            sort_by: SortBy::Order,
            last_filter_ms: 0.0,
            cached_filtered_indices: Vec::new(),
            cached_active_count: 0,
            cached_ready_count: 0,
            cached_waiting_ids: Arc::new(Vec::new()),
            cached_modern_count: 0,
            cached_explore_counts: (0, 0, 0, 0, 0),
            cached_codec_counts: (0, 0, 0, 0),
            cached_status_counts: (0, 0, 0, 0, 0, 0),
            cached_total_bytes: 0,
            cached_max_bytes: 1,
            cached_max_bitrate: 1.0,
            cached_max_duration: 1.0,
        }
    }
}

struct TableView {
    filter: FilterState,
    draft: String,
    selected_job_id: Option<String>,
    anchor: Option<String>,
    queue_checks: HashSet<String>,
    queue_anchor: Option<String>,
    display: ViewDisplayMode,
    columns: [bool; 8],
    video_widths: VideoListColWidths,
    metric: MetricBarKind,
    gallery_size: GalleryCardSize,
    queue: bool,
    stats: bool,
    list: UniformListScrollHandle,
    gallery: UniformListScrollHandle,
    queue_v: ScrollHandle,
    queue_h: ScrollHandle,
    offset: Option<(ListOffset, Option<String>)>,
    logs: HashSet<String>,
    queue_visible: QueuePageVisibleCols,
    queue_widths: QueuePageColWidths,
    include_decided: bool,
    telemetry_expanded: bool,
    telemetry_details: bool,
    telemetry_metric: TelemetryChartMetric,
    telemetry_job: Option<String>,
}

impl MediaShackApp {
    /// Background imports, removals and reprobes may finish after a navigation
    /// write has settled. A snapshot read *before* loading the rows is never
    /// authority to change the visible tab, its setup, or its checked items.
    pub(super) fn finish_table_write(
        &mut self,
        id: &str,
        generation: Option<u64>,
        mut result: UiMetaSnapshot,
        rows: Vec<JobRowSummary>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(current) = self.meta.as_mut() else { return false };
        if !current.queues.iter().any(|tab| tab.id == id) {
            return false; // closed while the operation was running
        }
        let active = current.active_queue_id == id && self.table_views.owner == id;
        if self.tab_rows_load_gen.get(id).copied() != generation
            || result.jobs_revision < current.jobs_revision
        {
            // A newer read may itself predate this mutation. Request the
            // post-commit state instead of installing either stale row set.
            self.ensure_tab_rows_loaded(id, true, cx);
            return false;
        }
        if let Some(summary) = result.tab_job_summaries.remove(id) {
            current.tab_job_summaries.insert(id.to_owned(), summary);
        } else {
            current.tab_job_summaries.remove(id);
        }
        if let Some(info) = result.tab_meta.remove(id) {
            current.tab_meta.insert(id.to_owned(), info);
        } else {
            current.tab_meta.remove(id);
        }
        // Invalidate an older in-flight read and any concurrent writer that
        // started from this generation. Never prune a different tab’s rows.
        self.tab_rows_load_gen
            .insert(id.to_owned(), generation.unwrap_or_default().wrapping_add(1));
        if self.loading_tab_id.as_deref() == Some(id) {
            self.loading_tab_id = None;
        }
        self.invalidate_replaced_posters(id, &rows);
        self.tab_rows_cache.insert(id.to_owned(), Arc::new(rows));
        if active {
            self.last_from_cache = false;
            self.rebuild_filtered_cache();
            self.ensure_posters_warmed_for_active_tab(cx);
        }
        active
    }

    pub(in crate::ui) fn active_table_is_attached(&self) -> bool {
        self.meta
            .as_ref()
            .is_some_and(|m| m.active_queue_id == self.table_views.owner)
    }

    pub(super) fn load_table_preferences(&mut self, legacy: Option<&serde_json::Value>) {
        self.table_views.owner = self.active_queue_id();
        let Some(root) = legacy else { return };
        if let Some(tabs) = root.pointer("/gpui/tabs").and_then(|v| v.as_object()) {
            self.table_views.saved = tabs.clone();
            self.restore_table_preferences();
        } else {
            // The previous single view belongs to the tab that opens on migration,
            // not to every current and future tab.
            self.apply_persisted_ui_filters_value(root);
            self.load_table_columns(root);
            if [
                "gpui",
                "gpui_video_cols_v1",
                "gpui_queue_cols_v3",
                "gpui_queue_cols_v4",
                "gpui_queue_visible_cols_v1",
            ]
            .iter()
            .any(|key| root.get(*key).is_some())
            {
                self.persist_ui_filters();
            }
        }
    }

    fn load_table_columns(&mut self, v: &serde_json::Value) {
        self.transcode.video_col_widths = v
            .get("gpui_video_cols_v1")
            .cloned()
            .and_then(|v| serde_json::from_value::<VideoListColWidths>(v).ok())
            .map(VideoListColWidths::clamped)
            .unwrap_or_default();
        self.load_queue_columns(v);
    }

    fn restore_table_preferences(&mut self) {
        if let Some(v) = self.table_views.saved.get(&self.table_views.owner).cloned() {
            self.load_table_columns(&v);
            self.apply_persisted_ui_filters_value(&serde_json::json!({"gpui": v}));
        }
    }

    pub(super) fn forget_table(&mut self, id: &str) {
        self.table_views.parked.remove(id);
        self.table_views.saved.remove(id);
        self.tab_rows_load_gen.remove(id);
        self.queue_ui.forget_tab(id);
        // Do not persist the just-closed tab via persist_ui_filters().
        if let Err(err) = self
            .backend
            .save_ui_filters("gpui", serde_json::json!({"tabs": self.table_views.saved}))
        {
            self.set_error(format!("Failed to save UI filters: {err}"));
        }
    }

    fn take_table(&mut self, cx: &mut Context<Self>) -> TableView {
        let blank = FilterState::initial(
            self.filter.search_input.clone(),
            self.filter.text_rule_input.clone(),
            self.filter.filter_focus_handle.clone(),
        );
        let mut filter = mem::replace(&mut self.filter, blank);
        filter.cached_filtered_indices = Vec::new();
        filter.cached_waiting_ids = Default::default();
        filter.active_filter_input = None;
        let t = &mut self.transcode;
        let q = &mut self.queue_ui;
        let offset = q.pending_tab_scroll.get_mut().take().or_else(|| {
            if q.virtual_list_state.item_count() == 0 {
                return None;
            }
            let offset = q.virtual_list_state.logical_scroll_top();
            let anchor = q
                .virtual_list_row_job_ids
                .get_mut()
                .get(offset.item_ix)
                .cloned();
            Some((offset, anchor))
        });
        q.virtual_list_state = ListState::new(0, ListAlignment::Top, px(480.0));
        q.virtual_list_keys.get_mut().clear();
        q.virtual_list_indices.get_mut().clear();
        q.virtual_list_row_job_ids.get_mut().clear();
        TableView {
            draft: filter.text_rule_input.read(cx).value().to_string(),
            filter,
            selected_job_id: self.selected_job_id.take(),
            anchor: self.last_checked_anchor.take(),
            queue_checks: mem::take(&mut t.queue_checked_ids),
            queue_anchor: t.queue_checked_anchor.take(),
            display: mem::replace(&mut t.view_display_mode, ViewDisplayMode::List),
            columns: [
                mem::replace(&mut t.show_row_num_col, true),
                mem::replace(&mut t.show_preview_col, true),
                mem::replace(&mut t.show_codec_col, true),
                mem::replace(&mut t.show_res_col, true),
                mem::replace(&mut t.show_dur_col, true),
                mem::replace(&mut t.show_size_col, true),
                mem::replace(&mut t.show_bitrate_col, true),
                mem::replace(&mut t.show_status_col, true),
            ],
            video_widths: mem::take(&mut t.video_col_widths),
            metric: mem::replace(&mut t.metric_bar_kind, MetricBarKind::Size),
            gallery_size: mem::replace(&mut t.gallery_card_size, GalleryCardSize::Medium),
            queue: mem::take(&mut t.queue_view_active),
            stats: mem::take(&mut t.stats_view_active),
            list: mem::replace(&mut t.scroll_handle, UniformListScrollHandle::new()),
            gallery: mem::replace(&mut t.gallery_scroll_handle, UniformListScrollHandle::new()),
            queue_v: mem::replace(&mut q.scroll_handle, ScrollHandle::new()),
            queue_h: mem::replace(&mut q.h_scroll_handle, ScrollHandle::new()),
            offset,
            logs: mem::take(&mut q.open_log_job_ids),
            queue_visible: mem::take(&mut q.visible_cols),
            queue_widths: mem::take(&mut q.col_widths),
            include_decided: mem::replace(&mut q.multi_codec_include_decided, true),
            telemetry_details: mem::take(&mut q.telemetry_details_expanded),
            telemetry_expanded: mem::take(&mut q.telemetry_expanded),
            telemetry_metric: mem::replace(&mut q.telemetry_metric, TelemetryChartMetric::Speed),
            telemetry_job: q.telemetry_selected_job_id.take(),
        }
    }

    pub(super) fn switch_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.active_queue_id();
        if id == self.table_views.owner {
            return;
        }
        if !self.table_views.owner.is_empty()
            && self
                .meta
                .as_ref()
                .is_some_and(|m| m.queues.iter().any(|t| t.id == self.table_views.owner))
        {
            self.persist_ui_filters();
        }
        let owner = mem::replace(&mut self.table_views.owner, id.clone());
        let old = self.take_table(cx);
        if self
            .meta
            .as_ref()
            .is_some_and(|m| m.queues.iter().any(|t| t.id == owner))
        {
            self.table_views.parked.insert(owner, old);
        }
        let draft = if let Some(state) = self.table_views.parked.remove(&id) {
            self.filter = state.filter;
            self.selected_job_id = state.selected_job_id;
            self.last_checked_anchor = state.anchor;
            let t = &mut self.transcode;
            t.queue_checked_ids = state.queue_checks;
            t.queue_checked_anchor = state.queue_anchor;
            t.view_display_mode = state.display;
            [
                t.show_row_num_col,
                t.show_preview_col,
                t.show_codec_col,
                t.show_res_col,
                t.show_dur_col,
                t.show_size_col,
                t.show_bitrate_col,
                t.show_status_col,
            ] = state.columns;
            t.video_col_widths = state.video_widths;
            t.metric_bar_kind = state.metric;
            t.gallery_card_size = state.gallery_size;
            t.queue_view_active = state.queue;
            t.stats_view_active = state.stats;
            t.scroll_handle = state.list;
            t.gallery_scroll_handle = state.gallery;
            let q = &mut self.queue_ui;
            q.scroll_handle = state.queue_v;
            q.h_scroll_handle = state.queue_h;
            *q.pending_tab_scroll.get_mut() = state.offset;
            q.open_log_job_ids = state.logs;
            q.visible_cols = state.queue_visible;
            q.col_widths = state.queue_widths;
            q.multi_codec_include_decided = state.include_decided;
            q.telemetry_details_expanded = state.telemetry_details;
            q.telemetry_expanded = state.telemetry_expanded;
            q.telemetry_metric = state.telemetry_metric;
            q.telemetry_selected_job_id = state.telemetry_job;
            state.draft
        } else {
            self.restore_table_preferences();
            String::new()
        };
        // Clear transient overlays and drag ownership. A late mouse-up from the
        // old table must not commit a resize in the new tab.
        self.close_col_filter();
        self.context_menu = None;
        self.transcode.video_resizing_col = None;
        self.transcode.columns_menu_open = false;
        self.transcode.metric_bar_menu_open = false;
        self.queue_ui.resizing_col = None;
        self.queue_ui.cols_menu_open = false;
        self.queue_ui.more_menu_open = false;
        self.queue_ui.highlight_gen = self.queue_ui.highlight_gen.wrapping_add(1);
        self.queue_ui.highlighted_job_id = None;
        let query = self.filter.search_query.clone();
        self.filter
            .search_input
            .update(cx, |s, cx| s.set_value(query, window, cx));
        self.filter
            .text_rule_input
            .update(cx, |s, cx| s.set_value(draft, window, cx));
        self.sync_text_rule_placeholder(window, cx);
        self.selected_ids = self
            .navigation
            .checked(&id)
            .cloned()
            .unwrap_or_else(|| self.backend.load_checked_jobs(&id));
        self.rebuild_filtered_cache();
        self.prune_queue_selection_to_visible();
    }
}
