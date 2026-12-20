mod grouped_view;
mod helpers;
pub(in crate::ui) mod row_menu;
mod table_rows;
mod telemetry;
mod toolbar;

use self::helpers::{
    is_queued_job_record, job_file_name, parse_actionable_subfilter_key, parse_filter_key,
};
use crate::models::{CleanupOutcome, JobProgressEvent, JobRecord, JobStatus, SpeedSample};
use crate::ui::app_shell::filters::prune_selection_to_visible;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::theme::Palette;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::cell::RefCell;
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct QueueRowDrag {
    pub tab: String,
    pub job_id: String,
    pub label: String,
}

pub(super) struct QueueRowDragPreview(String);

impl Render for QueueRowDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(px(6.0))
            .px(px(8.0))
            .py(px(4.0))
            .bg(Palette::surface_elevated())
            .border_1()
            .border_color(Palette::accent())
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(Palette::text())
            .shadow_md()
            .child(self.0.clone())
    }
}

impl QueueRowDrag {
    pub(super) fn preview(
        drag: &Self,
        _: Point<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Entity<QueueRowDragPreview> {
        cx.new(|_| QueueRowDragPreview(drag.label.clone()))
    }
}

/// Computes the next full queue ordering when moving `source_id` before or after
/// `target_id` within `waiting_ids`, keeping all non-waiting jobs pinned in place.
/// Returns `None` if either ID is invalid or the ordering would not change.
pub(super) fn reorder_waiting_queue_ids(
    ordered: &[String],
    waiting_ids: &[String],
    source_id: &str,
    target_id: &str,
    place_before: bool,
) -> Option<Vec<String>> {
    if source_id == target_id || waiting_ids.len() < 2 {
        return None;
    }
    let waiting_set: HashSet<&str> = waiting_ids.iter().map(String::as_str).collect();
    if !waiting_set.contains(source_id) || !waiting_set.contains(target_id) {
        return None;
    }
    if !ordered.iter().any(|id| id == source_id) || !ordered.iter().any(|id| id == target_id) {
        return None;
    }
    let mut new_waiting: Vec<String> = waiting_ids
        .iter()
        .filter(|id| id.as_str() != source_id)
        .cloned()
        .collect();
    let target_idx = new_waiting.iter().position(|id| id == target_id)?;
    let insert_idx = if place_before {
        target_idx
    } else {
        target_idx + 1
    };
    new_waiting.insert(insert_idx, source_id.to_string());
    if new_waiting.as_slice() == waiting_ids {
        return None;
    }
    let mut next_waiting = new_waiting.into_iter();
    let mut next_ordered = Vec::with_capacity(ordered.len());
    for id in ordered {
        if waiting_set.contains(id.as_str()) {
            next_ordered.push(next_waiting.next().unwrap_or_else(|| id.clone()));
        } else {
            next_ordered.push(id.clone());
        }
    }
    Some(next_ordered)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TelemetryChartMetric {
    Speed,
    Ratio,
    Compare,
}

fn default_video_col_w() -> f32 {
    220.0
}

fn default_bitrate_col_w() -> f32 {
    136.0
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct QueuePageColWidths {
    pub rank: f32,
    #[serde(default = "default_video_col_w")]
    pub video: f32,
    pub recipe: f32,
    pub source: f32,
    pub compression: f32,
    #[serde(default = "default_bitrate_col_w")]
    pub bitrate: f32,
    pub status: f32,
    pub actions: f32,
}

impl Default for QueuePageColWidths {
    fn default() -> Self {
        Self {
            rank: 34.0,
            video: default_video_col_w(),
            recipe: 132.0,
            source: 68.0,
            compression: 148.0,
            bitrate: default_bitrate_col_w(),
            status: 118.0,
            actions: 242.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct QueuePageVisibleCols {
    pub rank: bool,
    pub recipe: bool,
    pub source: bool,
    pub compression: bool,
    #[serde(default = "default_true")]
    pub bitrate: bool,
    pub status: bool,
}

impl Default for QueuePageVisibleCols {
    fn default() -> Self {
        Self {
            rank: true,
            recipe: true,
            source: true,
            compression: true,
            bitrate: true,
            status: true,
        }
    }
}

impl QueuePageColWidths {
    pub fn min_table_width(&self, vis: QueuePageVisibleCols) -> f32 {
        let mut w = 26.0 + self.video + self.actions + 40.0;
        if vis.rank {
            w += self.rank + 6.0;
        }
        if vis.recipe {
            w += self.recipe + 6.0;
        }
        if vis.source {
            w += self.source + 6.0;
        }
        if vis.compression {
            w += self.compression + 6.0;
        }
        if vis.bitrate {
            w += self.bitrate + 6.0;
        }
        if vis.status {
            w += self.status + 6.0;
        }
        w
    }
}

pub(super) struct QueuePageState {
    pub filter_by_tab: HashMap<String, &'static str>,
    pub group_by_filename_by_tab: HashMap<String, bool>,
    pub missing_source_job_ids_by_queue: HashMap<String, HashSet<String>>,
    pub collapsed_source_groups_by_tab: HashMap<String, HashSet<String>>,
    pub actionable_subfilter_by_tab: HashMap<String, &'static str>,
    pub same_video_filter_by_tab: HashMap<String, String>,
    pub multi_codec_include_decided: bool,
    pub queued_jobs_cache: HashMap<String, Arc<Vec<JobRecord>>>,
    pub loading_queue_id: Option<String>,
    queue_load_gen: HashMap<String, u64>,
    pub live_speed_job_id: Option<String>,
    pub live_speed_history: Vec<SpeedSample>,
    pub telemetry_details_expanded: bool,
    pub telemetry_selected_job_id: Option<String>,
    pub telemetry_expanded: bool,
    pub telemetry_metric: TelemetryChartMetric,
    pub open_menu_job_id: Option<String>,
    pub open_log_job_ids: HashSet<String>,
    pub priority_menu_open: bool,
    pub cols_menu_open: bool,
    pub more_menu_open: bool,
    pub highlighted_job_id: Option<String>,
    pub highlight_gen: u64,
    pub col_widths: QueuePageColWidths,
    pub visible_cols: QueuePageVisibleCols,
    pub resizing_col: Option<(&'static str, f32, f32)>,
    pub scroll_handle: ScrollHandle,
    pub h_scroll_handle: ScrollHandle,
    pub virtual_list_state: ListState,
    pub pending_tab_scroll: RefCell<Option<(ListOffset, Option<String>)>>,
    pub virtual_list_keys: RefCell<Vec<u64>>,
    pub virtual_list_indices: RefCell<HashMap<String, usize>>,
    pub virtual_list_row_job_ids: RefCell<Vec<String>>,
    /// `(target_job_id, place_before, zone_tag)` while dragging a waiting queue row.
    pub drag_drop_target: Option<(String, bool, &'static str)>,
}

impl QueuePageState {
    pub(super) fn forget_tab(&mut self, id: &str) {
        self.queue_load_gen.remove(id);
        self.filter_by_tab.remove(id);
        self.group_by_filename_by_tab.remove(id);
        self.missing_source_job_ids_by_queue.remove(id);
        self.collapsed_source_groups_by_tab.remove(id);
        self.actionable_subfilter_by_tab.remove(id);
        self.same_video_filter_by_tab.remove(id);
        self.queued_jobs_cache.remove(id);
        self.drag_drop_target = None;
        if self.loading_queue_id.as_deref() == Some(id) {
            self.loading_queue_id = None;
        }
    }
}

impl Default for QueuePageState {
    fn default() -> Self {
        Self {
            filter_by_tab: HashMap::new(),
            group_by_filename_by_tab: HashMap::new(),
            missing_source_job_ids_by_queue: HashMap::new(),
            collapsed_source_groups_by_tab: HashMap::new(),
            actionable_subfilter_by_tab: HashMap::new(),
            same_video_filter_by_tab: HashMap::new(),
            multi_codec_include_decided: true,
            queued_jobs_cache: HashMap::new(),
            loading_queue_id: None,
            queue_load_gen: HashMap::new(),
            live_speed_job_id: None,
            live_speed_history: Vec::new(),
            telemetry_details_expanded: false,
            telemetry_selected_job_id: None,
            telemetry_expanded: false,
            telemetry_metric: TelemetryChartMetric::Speed,
            open_menu_job_id: None,
            open_log_job_ids: HashSet::new(),
            priority_menu_open: false,
            cols_menu_open: false,
            more_menu_open: false,
            highlighted_job_id: None,
            highlight_gen: 0,
            col_widths: QueuePageColWidths::default(),
            visible_cols: QueuePageVisibleCols::default(),
            resizing_col: None,
            scroll_handle: ScrollHandle::new(),
            h_scroll_handle: ScrollHandle::new(),
            virtual_list_state: ListState::new(0, ListAlignment::Top, px(480.0)),
            pending_tab_scroll: RefCell::new(None),
            virtual_list_keys: RefCell::new(Vec::new()),
            virtual_list_indices: RefCell::new(HashMap::new()),
            virtual_list_row_job_ids: RefCell::new(Vec::new()),
            drag_drop_target: None,
        }
    }
}


impl MediaShackApp {
    /// Scrolls the virtualized queue list directly to `job_id`'s row item so
    /// variable-height expanded groups and flat rows are both reliably revealed
    /// in a single draw pass.
    pub(in crate::ui) fn reveal_queue_job(&self, job_id: &str) -> Option<usize> {
        let target_ix = self.queue_ui.virtual_list_indices.borrow().get(job_id).copied()?;
        if target_ix >= self.queue_ui.virtual_list_state.item_count() {
            return None;
        }
        self.queue_ui.virtual_list_state.scroll_to(ListOffset {
            item_ix: target_ix,
            offset_in_item: px(0.0),
        });
        Some(target_ix)
    }

    pub(in crate::ui) fn active_queue_page_filter(&self) -> &'static str {
        let qid = self.active_queue_id();
        self.queue_ui
            .filter_by_tab
            .get(&qid)
            .copied()
            .unwrap_or("all")
    }

    pub(in crate::ui) fn set_active_queue_page_filter(&mut self, filter: &'static str) {
        let qid = self.active_queue_id();
        if !qid.is_empty() {
            self.queue_ui.filter_by_tab.insert(qid, filter);
            self.persist_queue_page_prefs();
        }
        self.prune_queue_selection_to_visible();
    }

    pub(in crate::ui) fn active_actionable_subfilter(&self) -> &'static str {
        let qid = self.active_queue_id();
        self.queue_ui
            .actionable_subfilter_by_tab
            .get(&qid)
            .copied()
            .unwrap_or("undecided")
    }

    pub(in crate::ui) fn set_active_actionable_subfilter(&mut self, subfilter: &'static str) {
        let qid = self.active_queue_id();
        if !qid.is_empty() {
            self.queue_ui
                .actionable_subfilter_by_tab
                .insert(qid, parse_actionable_subfilter_key(subfilter));
            self.persist_queue_page_prefs();
        }
        self.prune_queue_selection_to_visible();
    }

    pub(in crate::ui) fn prune_queue_selection_to_visible(&mut self) {
        if !self.active_table_is_attached() {
            return;
        }
        if self.transcode.queue_checked_ids.is_empty() {
            return;
        }
        let qid = self.active_queue_id();
        if qid.is_empty() {
            return;
        }
        let Some(jobs) = self.queue_ui.queued_jobs_cache.get(&qid).cloned() else {
            return;
        };
        let all_queued: Vec<&JobRecord> = jobs.iter().filter(|j| is_queued_job_record(j)).collect();
        let active_same_video = self
            .queue_ui
            .same_video_filter_by_tab
            .get(&qid)
            .filter(|sp| all_queued.iter().any(|j| j.source_path.trim() == sp.as_str()))
            .cloned();
        let scoped_queued: Vec<&JobRecord> = if let Some(ref sp) = active_same_video {
            all_queued
                .iter()
                .copied()
                .filter(|j| j.source_path.trim() == sp.as_str())
                .collect()
        } else {
            all_queued.clone()
        };
        let replaced_source_paths: HashSet<&str> = all_queued
            .iter()
            .filter(|j| {
                j.status == JobStatus::Completed
                    && (j.cleanup_outcome == CleanupOutcome::Trashed
                        || j.output_mode == crate::models::OutputMode::ReplaceOriginal
                        || j.destination_path == j.source_path)
            })
            .map(|j| j.source_path.trim())
            .filter(|sp| !sp.is_empty())
            .collect();
        let active_filter = self.active_queue_page_filter();
        let actionable_subfilter = self.active_actionable_subfilter();
        let is_busy_status = |s: JobStatus| {
            matches!(
                s,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            )
        };
        let visible_ids: HashSet<&str> = scoped_queued
            .iter()
            .filter(|j| !is_busy_status(j.status))
            .filter(|j| match active_filter {
                "active" => matches!(
                    j.status,
                    JobStatus::Ready
                        | JobStatus::Queued
                        | JobStatus::Probing
                        | JobStatus::Encoding
                        | JobStatus::Verifying
                        | JobStatus::Publishing
                ),
                "completed" => j.status == JobStatus::Completed,
                "actionable" => {
                    if actionable_subfilter == "multi_codec" {
                        false
                    } else {
                        let sp = j.source_path.trim();
                        if !sp.is_empty() && replaced_source_paths.contains(sp) {
                            false
                        } else {
                            (j.status == JobStatus::Completed
                                && j.cleanup_outcome != CleanupOutcome::Trashed
                                && !j.destination_path.is_empty()
                                && j.destination_path != j.source_path)
                                || (j.status == JobStatus::NeedsAttention
                                    && j.error_stage.as_deref() == Some("confirm_replace"))
                        }
                    }
                }
                "failed" => matches!(
                    j.status,
                    JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::BelowSavingsTarget
                        | JobStatus::NeedsAttention
                        | JobStatus::Canceled
                ),
                _ => true,
            })
            .map(|j| j.id.as_str())
            .collect();
        prune_selection_to_visible(
            &mut self.transcode.queue_checked_ids,
            &mut self.transcode.queue_checked_anchor,
            &visible_ids,
        );
    }

    pub(in crate::ui) fn load_persisted_queue_page_prefs(&mut self) {
        if let Ok(val) = self.backend.get_ui_filters() {
            if let Some(obj) = val.get("gpui_queue_filters").and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        self.queue_ui
                            .filter_by_tab
                            .insert(k.clone(), parse_filter_key(s));
                        if s == "multi_codec" || s == "undecided" {
                            self.queue_ui
                                .actionable_subfilter_by_tab
                                .insert(k.clone(), parse_actionable_subfilter_key(s));
                        }
                    }
                }
            }
            if let Some(obj) = val
                .get("gpui_queue_actionable_subfilters")
                .and_then(|v| v.as_object())
            {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        self.queue_ui
                            .actionable_subfilter_by_tab
                            .insert(k.clone(), parse_actionable_subfilter_key(s));
                    }
                }
            }
            if let Some(obj) = val
                .get("gpui_queue_group_by_filename")
                .and_then(|v| v.as_object())
            {
                for (k, v) in obj {
                    if let Some(enabled) = v.as_bool() {
                        self.queue_ui
                            .group_by_filename_by_tab
                            .insert(k.clone(), enabled);
                    }
                }
            }
        }
    }

    pub(in crate::ui) fn load_queue_columns(&mut self, val: &serde_json::Value) {
        let cols_val = val
            .get("gpui_queue_cols_v4")
            .or_else(|| val.get("gpui_queue_cols_v3"));
        if let Some(cols_val) = cols_val {
            if let Ok(parsed) = serde_json::from_value::<QueuePageColWidths>(cols_val.clone()) {
                let is_legacy_v3 = val.get("gpui_queue_cols_v4").is_none();
                self.queue_ui.col_widths = QueuePageColWidths {
                    rank: parsed.rank.clamp(28.0, 100.0),
                    video: parsed.video.clamp(120.0, 700.0),
                    recipe: parsed.recipe.clamp(96.0, 420.0),
                    source: parsed.source.clamp(56.0, 180.0),
                    compression: parsed.compression.clamp(112.0, 380.0),
                    bitrate: parsed.bitrate.clamp(104.0, 320.0),
                    status: if is_legacy_v3 {
                        parsed.status.max(118.0)
                    } else {
                        parsed.status
                    }
                    .clamp(96.0, 280.0),
                    actions: if is_legacy_v3 {
                        parsed.actions.max(242.0)
                    } else {
                        parsed.actions
                    }
                    .clamp(150.0, 440.0),
                };
            }
        }
        if let Some(vis_val) = val.get("gpui_queue_visible_cols_v1") {
            if let Ok(parsed) = serde_json::from_value::<QueuePageVisibleCols>(vis_val.clone())
            {
                self.queue_ui.visible_cols = parsed;
            }
        }
    }

    pub(in crate::ui) fn persist_queue_page_prefs(&mut self) {
        let map: serde_json::Map<String, serde_json::Value> = self
            .queue_ui
            .filter_by_tab
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String((*v).to_string())))
            .collect();
        let _ = self
            .backend
            .save_ui_filters("gpui_queue_filters", serde_json::Value::Object(map));
        let sub_map: serde_json::Map<String, serde_json::Value> = self
            .queue_ui
            .actionable_subfilter_by_tab
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String((*v).to_string())))
            .collect();
        let _ = self.backend.save_ui_filters(
            "gpui_queue_actionable_subfilters",
            serde_json::Value::Object(sub_map),
        );
        let group_map: serde_json::Map<String, serde_json::Value> = self
            .queue_ui
            .group_by_filename_by_tab
            .iter()
            .map(|(k, enabled)| (k.clone(), serde_json::Value::Bool(*enabled)))
            .collect();
        let _ = self.backend.save_ui_filters(
            "gpui_queue_group_by_filename",
            serde_json::Value::Object(group_map),
        );
        self.persist_ui_filters();
    }

    pub(in crate::ui) fn sync_live_speed_history_from_meta(&mut self) {
        let Some(meta) = self.meta.as_ref() else {
            return;
        };
        if let Some(ref ap) = meta.active_progress {
            if self.queue_ui.live_speed_job_id.as_deref() != Some(ap.job_id.as_str())
                || meta.active_speed_history.len() >= self.queue_ui.live_speed_history.len()
            {
                self.queue_ui.live_speed_job_id = Some(ap.job_id.clone());
                self.queue_ui.live_speed_history = meta.active_speed_history.clone();
            }
        } else {
            self.queue_ui.live_speed_job_id = None;
            self.queue_ui.live_speed_history.clear();
        }
    }

    pub(in crate::ui) fn record_live_speed_point(&mut self, ev: &JobProgressEvent) {
        if self.queue_ui.live_speed_job_id.as_deref() != Some(ev.job_id.as_str()) {
            self.queue_ui.live_speed_job_id = Some(ev.job_id.clone());
            self.queue_ui.live_speed_history.clear();
        }
        if let Some(speed) = ev.speed {
            if speed > 0.0 {
                self.queue_ui.live_speed_history.push(SpeedSample {
                    elapsed_secs: ev.elapsed_secs,
                    out_time_secs: ev.out_time_secs,
                    speed,
                    fps: ev.fps,
                    bytes_written: ev.bytes_written,
                    est_final_ratio: ev.est_final_ratio,
                });
                if self.queue_ui.live_speed_history.len() > 240 {
                    let len = self.queue_ui.live_speed_history.len();
                    let mut decimated = Vec::with_capacity(122);
                    for (i, sample) in self.queue_ui.live_speed_history.iter().enumerate() {
                        if i % 2 == 0 || i + 1 == len {
                            decimated.push(sample.clone());
                        }
                    }
                    self.queue_ui.live_speed_history = decimated;
                }
            }
        }
    }

    pub(in crate::ui) fn ensure_queue_jobs_loaded(
        &mut self,
        queue_id: &str,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if queue_id.is_empty() {
            return;
        }
        if !force && self.queue_ui.queued_jobs_cache.contains_key(queue_id) {
            return;
        }
        if !force && self.queue_ui.loading_queue_id.as_deref() == Some(queue_id) {
            return;
        }
        let qid = queue_id.to_string();
        let generation = self.queue_ui.queue_load_gen.entry(qid.clone()).or_default();
        *generation = generation.wrapping_add(1);
        let generation = *generation;
        if self.active_queue_id() == queue_id {
            self.queue_ui.loading_queue_id = Some(qid.clone());
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let qid_bg = qid.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend.load_tab_queued_jobs(&qid_bg) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.queue_ui.queue_load_gen.get(&qid).copied() != Some(generation) {
                    return;
                }
                if app.queue_ui.loading_queue_id.as_deref() == Some(qid.as_str()) {
                    app.queue_ui.loading_queue_id = None;
                }
                match res {
                    Ok(jobs) => {
                        app.queue_ui.queued_jobs_cache.insert(qid.clone(), Arc::new(jobs));
                        if qid == app.active_queue_id() {
                            app.prune_queue_selection_to_visible();
                        }
                    }
                    Err(error) => app.set_error(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn reload_active_queue_data(&mut self, cx: &mut Context<Self>) {
        let qid = self.active_queue_id();
        self.reload_meta_only(cx);
        if !qid.is_empty() {
            self.ensure_tab_rows_loaded(&qid, true, cx);
            self.ensure_queue_jobs_loaded(&qid, true, cx);
        }
    }

    pub(in crate::ui) fn retry_job_with_saved_preset(
        &mut self,
        job_id: &str,
        preset_id: &str,
        preset_kind: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        match self
            .backend
            .retry_job_with_preset(job_id, preset_id, preset_kind)
        {
            Ok(_) => {
                self.transcode.queue_checked_ids.remove(job_id);
                self.reload_active_queue_data(cx);
            }
            Err(e) => self.set_error(e),
        }
        cx.notify();
    }

    pub(in crate::ui) fn handle_queue_row_overflow_action(
        &mut self,
        job: &JobRecord,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(rest) = action.strip_prefix("retry-preset:") {
            let mut parts = rest.splitn(2, ':');
            let kind = parts.next();
            let pid = parts.next().unwrap_or("");
            if !pid.is_empty() {
                self.retry_job_with_saved_preset(&job.id, pid, kind, cx);
            }
            return;
        }
        match action {
            "inspect" => {
                self.selected_job_id = Some(job.id.clone());
                if let Some(rows) = self.active_rows() {
                    self.selected_job_index = rows.iter().position(|r| r.id == job.id);
                }
                self.sidebar_tab = crate::ui::app_shell::SidebarTab::JobDetails;
                self.sidebar_open = true;
                self.ensure_detail_job_loaded(&job.id, cx);
                self.sync_inline_preview_for_selected(cx);
            }
            "suspend-encode" => match self.backend.suspend_job_encode(&job.id) {
                Ok(_) => self.reload_meta_only(cx),
                Err(e) => self.set_error(e),
            },
            "resume-encode" => match self.backend.resume_job_encode(&job.id) {
                Ok(_) => self.reload_meta_only(cx),
                Err(e) => self.set_error(e),
            },
            "stop" => {
                if let Err(e) = self.backend.cancel_job_file(&job.id) {
                    self.set_error(e);
                } else {
                    self.reload_active_queue_data(cx);
                }
            }
            "resolve" => {
                self.open_batch_resolve_modal(vec![job.id.clone()], cx);
                return;
            }
            "retry" => match self.backend.retry_jobs(std::slice::from_ref(&job.id)) {
                Ok(_) => {
                    self.transcode.queue_checked_ids.remove(&job.id);
                    self.reload_active_queue_data(cx);
                }
                Err(e) => self.set_error(e),
            },
            "retry-tolerant" => {
                match self
                    .backend
                    .retry_jobs_tolerant(std::slice::from_ref(&job.id))
                {
                    Ok(_) => {
                        self.transcode.queue_checked_ids.remove(&job.id);
                        self.set_status(
                            "Retrying with tolerant decode (skipping corrupt input frames).",
                        );
                        self.reload_active_queue_data(cx);
                    }
                    Err(e) => self.set_error(e),
                }
            }
            "reveal-source" => {
                if let Err(e) = self.backend.reveal_output(&job.source_path) {
                    self.set_error(e);
                }
            }
            "reveal-output" => {
                if let Err(e) = self.backend.reveal_output(&job.destination_path) {
                    self.set_error(e);
                }
            }
            "reveal-staged" => {
                if let Err(e) = self.backend.reveal_staged_file(&job.id) {
                    self.set_error(e);
                }
            }
            "copy-filename" => {
                let fname = job_file_name(job).to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(fname));
                self.set_status("Copied file name.");
            }
            "copy-source-path" => {
                cx.write_to_clipboard(ClipboardItem::new_string(job.source_path.clone()));
                self.set_status("Copied source path.");
            }
            "copy-output-path" => {
                cx.write_to_clipboard(ClipboardItem::new_string(job.destination_path.clone()));
                self.set_status("Copied output path.");
            }
            "requeue" => {
                let qid = self.active_queue_id();
                if !qid.is_empty() {
                    self.transcode.queue_checked_ids.remove(&job.id);
                    self.run_enqueue_with_consent(&qid, std::slice::from_ref(&job.id), None, cx);
                }
            }
            "replace-orig" => {
                let dest_name = std::path::Path::new(&job.destination_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&job.destination_path)
                    .to_string();
                let out_bytes = job.output_bytes.or(job.staged_bytes).unwrap_or(0);
                self.request_replace_original_for_job(
                    job.id.clone(),
                    job_file_name(job).to_string(),
                    dest_name,
                    job.input_bytes,
                    out_bytes,
                    false,
                    cx,
                );
            }
            "compare" => {
                self.open_preview_compare_for_job(&job.id, cx);
            }
            "delete-output" => {
                let title = if job.status == JobStatus::Completed {
                    "Delete Encoded Output?".to_string()
                } else {
                    "Delete Partial Output?".to_string()
                };
                self.open_delete_output_modal(vec![job.id.clone()], title, false, cx);
                return;
            }
            "delete-output-perm-remove" => {
                let title = if job.status == JobStatus::Completed {
                    "Delete Output Permanently & Remove?".to_string()
                } else {
                    "Delete Partial Output Permanently & Remove?".to_string()
                };
                self.open_delete_output_modal(vec![job.id.clone()], title, true, cx);
                return;
            }
            "rename-source" => {
                self.open_rename_video_modal(job.id.clone(), window, cx);
                return;
            }
            "delete-source" => {
                let is_self_replaced = job.cleanup_outcome == CleanupOutcome::Trashed
                    || job.output_mode == crate::models::OutputMode::ReplaceOriginal
                    || (!job.destination_path.is_empty()
                        && job.destination_path == job.source_path);
                if is_self_replaced || self.find_replaced_sibling_for_job(job).is_some() {
                    self.set_status(
                        "Source video was already replaced and cannot be deleted from here.",
                    );
                    cx.notify();
                    return;
                }
                self.open_delete_source_modal(vec![job.id.clone()], cx);
                return;
            }
            "remove" => {
                self.open_dequeue_jobs_modal(vec![job.id.clone()], cx);
                return;
            }
            _ => {}
        }
        cx.notify();
    }

    pub(in crate::ui) fn reorder_waiting_queue_job(
        &mut self,
        job_id: &str,
        waiting_ids: &[String],
        move_up: bool,
        cx: &mut Context<Self>,
    ) {
        let qid = self.active_queue_id();
        let Some(pos) = waiting_ids.iter().position(|id| id == job_id) else {
            return;
        };
        let neighbor_id = if move_up {
            if pos == 0 {
                return;
            }
            &waiting_ids[pos - 1]
        } else {
            if pos + 1 >= waiting_ids.len() {
                return;
            }
            &waiting_ids[pos + 1]
        };
        let Some(rows) = self.active_rows() else {
            return;
        };
        let mut ordered: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
        let (Some(a), Some(b)) = (
            ordered.iter().position(|id| id == job_id),
            ordered.iter().position(|id| id == neighbor_id),
        ) else {
            return;
        };
        ordered.swap(a, b);
        if let Err(e) = self.backend.reorder_jobs(&qid, &ordered) {
            self.set_error(e);
        } else {
            self.reload_active_queue_data(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn update_queue_drag_target(
        &mut self,
        drag_tab: &str,
        drag_job_id: &str,
        row_tab: &str,
        target_job_id: &str,
        _zone: &'static str,
        inside: bool,
        place_before: bool,
        cx: &mut Context<Self>,
    ) {
        if self.queue_ui.drag_drop_target.is_some() {
            self.queue_ui.drag_drop_target = None;
        }
        if inside && drag_tab == row_tab && drag_job_id != target_job_id {
            let qid = self.active_queue_id();
            if let Some(rows) = self.active_rows() {
                let ordered: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
                let waiting_ids: Vec<String> = rows
                    .iter()
                    .filter(|r| matches!(r.status, JobStatus::Ready | JobStatus::Queued))
                    .map(|r| r.id.clone())
                    .collect();
                if let Some(next) = reorder_waiting_queue_ids(
                    &ordered,
                    &waiting_ids,
                    drag_job_id,
                    target_job_id,
                    place_before,
                ) {
                    if let Err(e) = self.backend.reorder_jobs(&qid, &next) {
                        self.set_error(e);
                    } else {
                        self.reload_active_queue_data(cx);
                    }
                    cx.notify();
                }
            }
        }
    }

    pub(in crate::ui) fn drop_queue_drag_target(
        &mut self,
        drag_tab: &str,
        drag_job_id: &str,
        row_tab: &str,
        target_job_id: &str,
        waiting_ids: &[String],
        cx: &mut Context<Self>,
    ) {
        self.queue_ui.drag_drop_target = None;
        if drag_tab != row_tab || drag_job_id == target_job_id {
            cx.notify();
            return;
        }
        let _ = waiting_ids;
        cx.notify();
    }

    pub(in crate::ui) fn move_waiting_queue_job(
        &mut self,
        source_id: &str,
        target_id: &str,
        waiting_ids: &[String],
        place_before: bool,
        cx: &mut Context<Self>,
    ) {
        self.queue_ui.drag_drop_target = None;
        let qid = self.active_queue_id();
        let Some(rows) = self.active_rows() else {
            return;
        };
        let ordered: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
        let Some(next) =
            reorder_waiting_queue_ids(&ordered, waiting_ids, source_id, target_id, place_before)
        else {
            cx.notify();
            return;
        };
        if let Err(e) = self.backend.reorder_jobs(&qid, &next) {
            self.set_error(e);
        } else {
            self.reload_active_queue_data(cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::helpers::{
        fmt_ratio, is_noticeably_larger_job, parse_actionable_subfilter_key, parse_filter_key,
        sort_queue_for_execution,
    };
    use super::{QueuePageColWidths, QueuePageVisibleCols};
    use crate::models::{JobProgressEvent, JobRecord, JobStatus};

    #[test]
    fn fmt_ratio_formats_smaller_and_larger_deltas() {
        assert_eq!(fmt_ratio(1_000, 500), "2.00:1 · 50% smaller");
        assert_eq!(fmt_ratio(1_000, 1_200), "0.83:1 · +20% larger");
        assert_eq!(fmt_ratio(1_000, 0), "—");
    }

    #[test]
    fn queue_col_widths_give_actions_and_status_non_overlapping_room() {
        let defs = QueuePageColWidths::default();
        assert!(defs.actions >= 220.0);
        assert!(defs.status >= 110.0);
        let full_w = defs.min_table_width(QueuePageVisibleCols::default());
        let compact_w = defs.min_table_width(QueuePageVisibleCols {
            rank: false,
            source: false,
            ..QueuePageVisibleCols::default()
        });
        assert!(compact_w < full_w);
    }

    #[test]
    fn noticeably_larger_detects_live_and_finished_growth() {
        let mut job = JobRecord {
            id: "j1".to_string(),
            queue_id: "q1".to_string(),
            batch_id: "b1".to_string(),
            position: 0,
            source_path: "/tmp/a.mp4".to_string(),
            source_rel_path: "a.mp4".to_string(),
            source_root: None,
            source_fingerprint: None,
            destination_path: "/tmp/a.mkv".to_string(),
            dest_volume_id: None,
            output_mode: crate::models::OutputMode::TemplateFolder,
            replace_behavior: crate::models::ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: crate::models::EncodeRecipe::archive_balanced_default(),
            compat_overrides: crate::models::CompatOverrides::default(),
            status: JobStatus::Encoding,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: 1_000_000,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: crate::models::CleanupPolicy::KeepOriginals,
            cleanup_outcome: crate::models::CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: false,
            min_savings_pct: 10.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        };
        let live_larger = JobProgressEvent {
            job_id: "j1".to_string(),
            queue_id: "q1".to_string(),
            status: JobStatus::Encoding,
            out_time_secs: 5.0,
            duration_secs: Some(20.0),
            speed: Some(1.0),
            fps: None,
            bytes_written: 450_000,
            eta_secs: Some(15.0),
            est_final_ratio: Some(0.56),
            elapsed_secs: 5.0,
        };
        assert!(is_noticeably_larger_job(&job, Some(&live_larger)));

        let live_smaller = JobProgressEvent {
            est_final_ratio: Some(2.1),
            ..live_larger
        };
        assert!(!is_noticeably_larger_job(&job, Some(&live_smaller)));

        job.status = JobStatus::BelowSavingsTarget;
        assert!(is_noticeably_larger_job(&job, None));
    }

    #[test]
    fn parse_filter_key_normalizes_unknown_values() {
        assert_eq!(parse_filter_key("active"), "active");
        assert_eq!(parse_filter_key("completed"), "completed");
        assert_eq!(parse_filter_key("failed"), "failed");
        assert_eq!(parse_filter_key("actionable"), "actionable");
        assert_eq!(parse_filter_key("undecided"), "actionable");
        assert_eq!(parse_filter_key("multi_codec"), "actionable");
        assert_eq!(parse_filter_key("unknown"), "all");
        assert_eq!(parse_actionable_subfilter_key("multi_codec"), "multi_codec");
        assert_eq!(parse_actionable_subfilter_key("undecided"), "undecided");
        assert_eq!(parse_actionable_subfilter_key("unknown"), "undecided");
    }

    #[test]
    fn queue_keeps_interleaved_sources_in_execution_order() {
        let mk = |id: &str, src: &str, pos: i64| -> JobRecord {
            JobRecord {
                id: id.to_string(),
                queue_id: "q1".to_string(),
                batch_id: "b1".to_string(),
                position: pos,
                source_path: src.to_string(),
                source_rel_path: src.to_string(),
                source_root: None,
                source_fingerprint: None,
                destination_path: format!("{src}.{id}.mp4"),
                dest_volume_id: None,
                output_mode: crate::models::OutputMode::TemplateFolder,
                replace_behavior: crate::models::ReplaceBehavior::AutoDeleteOriginal,
                staged_path: None,
                staged_bytes: None,
                recipe: crate::models::EncodeRecipe::archive_balanced_default(),
                compat_overrides: crate::models::CompatOverrides::default(),
                status: JobStatus::Completed,
                status_reason: None,
                probe: None,
                original_probe: None,
                original_source_path: None,
                plan: None,
                input_bytes: 1_000,
                output_bytes: None,
                output_fingerprint: None,
                error_stage: None,
                error_message: None,
                diagnostics: None,
                cleanup_policy: crate::models::CleanupPolicy::KeepOriginals,
                cleanup_outcome: crate::models::CleanupOutcome::None,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: false,
                min_savings_pct: 10.0,
                min_savings_mb: 0.0,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: None,
                created_at: pos,
                updated_at: pos,
                completed_at: None,
            }
        };
        let mut input = vec![
            mk("b1", "/v/b.mp4", 2),
            mk("a1", "/v/a.mp4", 1),
            mk("a2", "/v/a.mp4", 3),
            mk("c1", "/v/c.mp4", 4),
            mk("b2", "/v/b.mp4", 5),
            mk("a3", "/v/a.mp4", 6),
        ];
        sort_queue_for_execution(&mut input);
        let grouped_ids: Vec<String> = super::helpers::group_queue_jobs_by_source(input.clone())
            .into_iter()
            .flat_map(|(_, jobs)| jobs.into_iter().map(|job| job.id))
            .collect();
        assert_eq!(grouped_ids, vec!["a1", "a2", "a3", "b1", "b2", "c1"]);
        let ordered_ids: Vec<String> = input
            .into_iter()
            .map(|j| j.id)
            .collect();
        assert_eq!(ordered_ids, vec!["a1", "b1", "a2", "c1", "b2", "a3"]);
    }

    #[test]
    fn summarize_source_group_picks_best_and_counts_statuses() {
        let mk = |id: &str, status: JobStatus, input_bytes: u64, output_bytes: Option<u64>| {
            JobRecord {
                id: id.to_string(),
                queue_id: "q1".to_string(),
                batch_id: "b1".to_string(),
                position: 0,
                source_path: "/v/compare.mp4".to_string(),
                source_rel_path: "compare.mp4".to_string(),
                source_root: None,
                source_fingerprint: None,
                destination_path: format!("/v/{id}.mkv"),
                dest_volume_id: None,
                output_mode: crate::models::OutputMode::TemplateFolder,
                replace_behavior: crate::models::ReplaceBehavior::AutoDeleteOriginal,
                staged_path: None,
                staged_bytes: None,
                recipe: crate::models::EncodeRecipe::archive_balanced_default(),
                compat_overrides: crate::models::CompatOverrides::default(),
                status,
                status_reason: None,
                probe: None,
                original_probe: None,
                original_source_path: None,
                plan: None,
                input_bytes,
                output_bytes,
                output_fingerprint: None,
                error_stage: None,
                error_message: None,
                diagnostics: None,
                cleanup_policy: crate::models::CleanupPolicy::KeepOriginals,
                cleanup_outcome: crate::models::CleanupOutcome::Pending,
                cleanup_error: None,
                consent_id: None,
                full_decode_verified: false,
                min_savings_enabled: false,
                min_savings_pct: 0.0,
                min_savings_mb: 0.0,
                tool_versions: None,
                current_attempt_id: None,
                encode_elapsed_secs: Some(3.5),
                created_at: 1,
                updated_at: 1,
                completed_at: None,
            }
        };
        let jobs = vec![
            mk("j1", JobStatus::Completed, 147_000, Some(53_000)),
            mk("j2", JobStatus::Completed, 147_000, Some(80_700)),
            mk("j3", JobStatus::Canceled, 147_000, None),
        ];
        let mut checked = std::collections::HashSet::new();
        checked.insert("j1".to_string());
        let summary = super::helpers::summarize_source_group(&jobs, &checked);
        assert_eq!(summary.best_job_id.as_deref(), Some("j1"));
        assert_eq!(summary.best_ratio_label.as_deref(), Some("2.77:1 · −64%"));
        assert_eq!(summary.completed_count, 2);
        assert_eq!(summary.done_count, 2);
        assert_eq!(summary.stopped_count, 1);
        assert_eq!(summary.failed_count, 0);
        assert!(!summary.all_checked);
        assert!(summary.some_checked);
        assert_eq!(summary.selectable_ids.len(), 3);
    }

    #[test]
    fn reorder_waiting_queue_ids_moves_waiting_jobs_with_non_waiting_pinned() {
        let s = |v: &str| v.to_string();
        let ordered = vec![s("enc"), s("w1"), s("done"), s("w2"), s("w3"), s("fail")];
        let waiting = vec![s("w1"), s("w2"), s("w3")];

        // Move w1 after w3
        assert_eq!(
            super::reorder_waiting_queue_ids(&ordered, &waiting, "w1", "w3", false),
            Some(vec![s("enc"), s("w2"), s("done"), s("w3"), s("w1"), s("fail")])
        );

        // Move w3 before w1
        assert_eq!(
            super::reorder_waiting_queue_ids(&ordered, &waiting, "w3", "w1", true),
            Some(vec![s("enc"), s("w3"), s("done"), s("w1"), s("w2"), s("fail")])
        );

        // No-op drops
        assert_eq!(
            super::reorder_waiting_queue_ids(&ordered, &waiting, "w1", "w2", true),
            None
        );
        assert_eq!(
            super::reorder_waiting_queue_ids(&ordered, &waiting, "w2", "w2", false),
            None
        );
        assert_eq!(
            super::reorder_waiting_queue_ids(&ordered, &waiting, "enc", "w2", true),
            None
        );
    }
}
