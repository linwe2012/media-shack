use crate::ui::components::motion::{Entrance, Motion};
use gpui_kit::component::Sizable;
use super::helpers::*;
use super::state::*;
use super::MediaShackApp;
use crate::models::{JobStatus, TabType};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::Size as ComponentSize;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Instant;

pub(in crate::ui) struct ForwardPending {
    source: String,
    count: usize,
    mode: TabType,
    stopping: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ColFilterColumn {
    File,
    Codec,
    Resolution,
    Duration,
    Size,
    Bitrate,
    Status,
}

thread_local! {
    static OPEN_COL_FILTER: RefCell<Option<ColFilterColumn>> = const { RefCell::new(None) };
}

fn video_list_rep_rank(row: &crate::db::JobRowSummary) -> (u8, bool, i64, i64, &str) {
    let bucket = match row.status {
        JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing | JobStatus::Probing => 0,
        JobStatus::Ready | JobStatus::Queued => 1,
        JobStatus::NeedsAttention
        | JobStatus::Failed
        | JobStatus::Interrupted
        | JobStatus::BelowSavingsTarget => 2,
        JobStatus::Completed => 3,
        JobStatus::Canceled => 4,
        JobStatus::Listed => 5,
    };
    (bucket, !row.is_replaced, row.position, row.created_at, row.id.as_str())
}

pub(in crate::ui) fn dedupe_video_list_row_indices(rows: &[crate::db::JobRowSummary]) -> Vec<usize> {
    let mut best_by_source: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::with_capacity(rows.len());
    let mut unique_row_indices: Vec<usize> = Vec::with_capacity(rows.len());
    for (ix, j) in rows.iter().enumerate() {
        let src = j.source_path.trim();
        if src.is_empty() {
            unique_row_indices.push(ix);
        } else if let Some(slot) = best_by_source.get(src).copied() {
            let prev_ix = unique_row_indices[slot];
            if video_list_rep_rank(j) < video_list_rep_rank(&rows[prev_ix]) {
                unique_row_indices[slot] = ix;
            }
        } else {
            best_by_source.insert(src, unique_row_indices.len());
            unique_row_indices.push(ix);
        }
    }
    unique_row_indices
}

pub(in crate::ui) fn prune_selection_to_visible(
    selected_ids: &mut HashSet<String>,
    anchor: &mut Option<String>,
    visible_ids: &HashSet<&str>,
) -> bool {
    if selected_ids.is_empty() {
        return false;
    }
    let prev_len = selected_ids.len();
    selected_ids.retain(|id| visible_ids.contains(id.as_str()));
    let pruned = selected_ids.len() != prev_len;
    if pruned && anchor.as_deref().is_some_and(|a| !selected_ids.contains(a)) {
        *anchor = None;
    }
    pruned
}

impl MediaShackApp {
    pub(in crate::ui) fn apply_persisted_ui_filters_value(&mut self, val: &serde_json::Value) {
        {
            if let Some(obj) = val.get("gpui").and_then(|v| v.as_object()) {
                if let Some(q) = obj.get("search_query").and_then(|v| v.as_str()) {
                    self.filter.search_query = q.to_string();
                }
                if let Some(m) = obj.get("search_mode").and_then(|v| v.as_str()) {
                    self.filter.search_mode = match m {
                        "path" => SearchMode::Path,
                        "regex" => SearchMode::Regex,
                        _ => SearchMode::Name,
                    };
                }
                if let Some(c) = obj.get("codec_filter").and_then(|v| v.as_str()) {
                    self.filter.codec_filter = match c {
                        "h264" => CodecFilter::H264,
                        "hevc" => CodecFilter::Hevc,
                        "av1" => CodecFilter::Av1,
                        "prores" => CodecFilter::ProRes,
                        "non_modern" => CodecFilter::NonModern,
                        "modern_only" => CodecFilter::ModernOnly,
                        _ => CodecFilter::All,
                    };
                }
                if let Some(arr) = obj.get("selected_codecs").and_then(|v| v.as_array()) {
                    self.filter.selected_codecs.clear();
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            let static_name: Option<&'static str> = match s {
                                "H.264" => Some("H.264"),
                                "AV1" => Some("AV1"),
                                "HEVC" => Some("HEVC"),
                                "VP9" => Some("VP9"),
                                "MPEG-4" => Some("MPEG-4"),
                                "ProRes" => Some("ProRes"),
                                "Other" => Some("Other"),
                                _ => None,
                            };
                            if let Some(name) = static_name {
                                self.filter.selected_codecs.insert(name);
                            }
                        }
                    }
                }
                if let Some(st) = obj.get("status_filter").and_then(|v| v.as_str()) {
                    self.filter.status_filter = match st {
                        "listed" => "listed",
                        "ready" => "ready",
                        "completed" => "completed",
                        "needs_attention" => "needs_attention",
                        "failed" => "failed",
                        _ => "all",
                    };
                }
                if let Some(ef) = obj.get("explore_filter").and_then(|v| v.as_str()) {
                    self.filter.explore_filter = match ef {
                        "unreviewed" => ExploreFilter::Unreviewed,
                        "compress" => ExploreFilter::Compress,
                        "protected" => ExploreFilter::Protected,
                        "repair" => ExploreFilter::Repair,
                        _ => ExploreFilter::All,
                    };
                }
                if let Some(sb) = obj.get("sort_by").and_then(|v| v.as_str()) {
                    self.filter.sort_by = match sb {
                        "size_desc" => SortBy::SizeDesc,
                        "size_asc" => SortBy::SizeAsc,
                        "bitrate_desc" => SortBy::BitrateDesc,
                        "bitrate_asc" => SortBy::BitrateAsc,
                        "duration_desc" => SortBy::DurationDesc,
                        "duration_asc" => SortBy::DurationAsc,
                        "name_asc" => SortBy::NameAsc,
                        "name_desc" => SortBy::NameDesc,
                        "codec_asc" => SortBy::CodecAsc,
                        "codec_desc" => SortBy::CodecDesc,
                        "res_desc" => SortBy::ResDesc,
                        "res_asc" => SortBy::ResAsc,
                        _ => SortBy::Order,
                    };
                }
                if let Some(open) = obj.get("filters_drawer_open").and_then(|v| v.as_bool()) {
                    self.filter.filters_drawer_open = open;
                }
                if let Some(vm) = obj.get("view_display_mode").and_then(|v| v.as_str()) {
                    self.transcode.view_display_mode = if vm == "gallery" {
                        ViewDisplayMode::Gallery
                    } else {
                        ViewDisplayMode::List
                    };
                }
                if let Some(mb) = obj.get("metric_bar_kind").and_then(|v| v.as_str()) {
                    self.transcode.metric_bar_kind = match mb {
                        "bitrate" => MetricBarKind::Bitrate,
                        "duration" => MetricBarKind::Duration,
                        "off" => MetricBarKind::Off,
                        _ => MetricBarKind::Size,
                    };
                }
                if let Some(gs) = obj.get("gallery_card_size").and_then(|v| v.as_str()) {
                    self.transcode.gallery_card_size = GalleryCardSize::from_str(gs);
                }
                if let Some(v) = obj.get("queue_view_active").and_then(|v| v.as_bool()) {
                    self.transcode.queue_view_active = v;
                }
                if let Some(v) = obj.get("stats_view_active").and_then(|v| v.as_bool()) {
                    self.transcode.stats_view_active = v;
                }
                if let Some(v) = obj.get("show_row_num_col").and_then(|v| v.as_bool()) {
                    self.transcode.show_row_num_col = v;
                }
                if let Some(v) = obj.get("show_preview_col").and_then(|v| v.as_bool()) {
                    self.transcode.show_preview_col = v;
                }
                if let Some(v) = obj.get("show_codec_col").and_then(|v| v.as_bool()) {
                    self.transcode.show_codec_col = v;
                }
                if let Some(v) = obj.get("show_res_col").and_then(|v| v.as_bool()) {
                    self.transcode.show_res_col = v;
                }
                if let Some(v) = obj.get("show_dur_col").and_then(|v| v.as_bool()) {
                    self.transcode.show_dur_col = v;
                }
                if let Some(v) = obj.get("show_size_col").and_then(|v| v.as_bool()) {
                    self.transcode.show_size_col = v;
                }
                if let Some(v) = obj.get("show_bitrate_col").and_then(|v| v.as_bool()) {
                    self.transcode.show_bitrate_col = v;
                }
                if let Some(v) = obj.get("show_status_col").and_then(|v| v.as_bool()) {
                    self.transcode.show_status_col = v;
                }
                if let Some(mb) = obj.get("size_min_mb").and_then(|v| v.as_f64()) {
                    self.filter.size_min_mb = mb;
                    if mb >= 1024.0 {
                        self.filter.size_unit_gb = true;
                        self.filter.size_input_text = format!("{:.1}", mb / 1024.0)
                            .trim_end_matches(".0")
                            .to_string();
                    } else if mb > 0.0 {
                        self.filter.size_unit_gb = false;
                        self.filter.size_input_text = format!("{:.0}", mb);
                    }
                }
                if let Some(lt) = obj.get("size_lt").and_then(|v| v.as_bool()) {
                    self.filter.size_lt = lt;
                }
                if let Some(br) = obj.get("bitrate_mbps").and_then(|v| v.as_f64()) {
                    self.filter.bitrate_mbps = br;
                    if br > 0.0 {
                        self.filter.bitrate_input_text =
                            format!("{:.1}", br).trim_end_matches(".0").to_string();
                    }
                }
                if let Some(lt) = obj.get("bitrate_lt").and_then(|v| v.as_bool()) {
                    self.filter.bitrate_lt = lt;
                }
                if let Some(rh) = obj.get("res_height").and_then(|v| v.as_u64()) {
                    self.filter.res_height = rh as u32;
                    if rh > 0 {
                        self.filter.res_input_text = rh.to_string();
                    }
                }
                if let Some(lt) = obj.get("res_lt").and_then(|v| v.as_bool()) {
                    self.filter.res_lt = lt;
                }
                if let Some(ds) = obj.get("dur_secs").and_then(|v| v.as_u64()) {
                    self.filter.dur_secs = ds as u32;
                    if ds >= 3600 {
                        self.filter.dur_unit = "h";
                        self.filter.dur_input_text = format!("{}", ds / 3600);
                    } else if ds >= 60 {
                        self.filter.dur_unit = "m";
                        self.filter.dur_input_text = format!("{}", ds / 60);
                    } else if ds > 0 {
                        self.filter.dur_unit = "s";
                        self.filter.dur_input_text = ds.to_string();
                    }
                }
                if let Some(lt) = obj.get("dur_lt").and_then(|v| v.as_bool()) {
                    self.filter.dur_lt = lt;
                }
                if let Some(m) = obj.get("text_include_match").and_then(|v| v.as_str()) {
                    self.filter.text_include_match = if m == "any" {
                        TextIncludeMatch::Any
                    } else {
                        TextIncludeMatch::All
                    };
                }
                if let Some(arr) = obj.get("text_rules").and_then(|v| v.as_array()) {
                    self.filter.text_rules.clear();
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
                        let id = self.filter.text_rule_seq;
                        self.filter.text_rule_seq = self.filter.text_rule_seq.wrapping_add(1);
                        self.filter.text_rules.push(TextFilterRule {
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

    pub(in crate::ui) fn persist_ui_filters(&mut self) {
        let mode_str = match self.filter.search_mode {
            SearchMode::Name => "name",
            SearchMode::Path => "path",
            SearchMode::Regex => "regex",
        };
        let rules_json: Vec<serde_json::Value> = self
            .filter.text_rules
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
        let inc_match_str = match self.filter.text_include_match {
            TextIncludeMatch::All => "all",
            TextIncludeMatch::Any => "any",
        };
        let codec_str = match self.filter.codec_filter {
            CodecFilter::All => "all",
            CodecFilter::H264 => "h264",
            CodecFilter::Hevc => "hevc",
            CodecFilter::Av1 => "av1",
            CodecFilter::ProRes => "prores",
            CodecFilter::NonModern => "non_modern",
            CodecFilter::ModernOnly => "modern_only",
        };
        let mut selected_codecs: Vec<&'static str> = self.filter.selected_codecs.iter().copied().collect();
        selected_codecs.sort_unstable();
        let explore_str = match self.filter.explore_filter {
            ExploreFilter::All => "all",
            ExploreFilter::Unreviewed => "unreviewed",
            ExploreFilter::Compress => "compress",
            ExploreFilter::Protected => "protected",
            ExploreFilter::Repair => "repair",
        };
        let sort_str = match self.filter.sort_by {
            SortBy::Order => "order",
            SortBy::SizeDesc => "size_desc",
            SortBy::SizeAsc => "size_asc",
            SortBy::BitrateDesc => "bitrate_desc",
            SortBy::BitrateAsc => "bitrate_asc",
            SortBy::DurationDesc => "duration_desc",
            SortBy::DurationAsc => "duration_asc",
            SortBy::NameAsc => "name_asc",
            SortBy::NameDesc => "name_desc",
            SortBy::CodecAsc => "codec_asc",
            SortBy::CodecDesc => "codec_desc",
            SortBy::ResDesc => "res_desc",
            SortBy::ResAsc => "res_asc",
        };
        let view_mode_str = match self.transcode.view_display_mode {
            ViewDisplayMode::List => "list",
            ViewDisplayMode::Gallery => "gallery",
        };
        let metric_bar_str = match self.transcode.metric_bar_kind {
            MetricBarKind::Size => "size",
            MetricBarKind::Bitrate => "bitrate",
            MetricBarKind::Duration => "duration",
            MetricBarKind::Off => "off",
        };
        let id = self.active_queue_id();
        if id.is_empty() || id != self.table_views.owner {
            return;
        }
        self.table_views.saved.insert(id, serde_json::json!({
                "gpui_video_cols_v1": self.transcode.video_col_widths,
                "gpui_queue_cols_v4": self.queue_ui.col_widths,
                "gpui_queue_visible_cols_v1": self.queue_ui.visible_cols,
                "search_query": self.filter.search_query,
                "search_mode": mode_str,
                "codec_filter": codec_str,
                "selected_codecs": selected_codecs,
                "status_filter": self.filter.status_filter,
                "explore_filter": explore_str,
                "sort_by": sort_str,
                "filters_drawer_open": self.filter.filters_drawer_open,
                "view_display_mode": view_mode_str,
                "metric_bar_kind": metric_bar_str,
                "gallery_card_size": self.transcode.gallery_card_size.as_str(),
                "queue_view_active": self.transcode.queue_view_active,
                "stats_view_active": self.transcode.stats_view_active,
                "show_row_num_col": self.transcode.show_row_num_col,
                "show_preview_col": self.transcode.show_preview_col,
                "show_codec_col": self.transcode.show_codec_col,
                "show_res_col": self.transcode.show_res_col,
                "show_dur_col": self.transcode.show_dur_col,
                "show_size_col": self.transcode.show_size_col,
                "show_bitrate_col": self.transcode.show_bitrate_col,
                "show_status_col": self.transcode.show_status_col,
                "size_min_mb": self.filter.size_min_mb,
                "size_lt": self.filter.size_lt,
                "bitrate_mbps": self.filter.bitrate_mbps,
                "bitrate_lt": self.filter.bitrate_lt,
                "res_height": self.filter.res_height,
                "res_lt": self.filter.res_lt,
                "dur_secs": self.filter.dur_secs,
                "dur_lt": self.filter.dur_lt,
                "text_rules": rules_json,
                "text_include_match": inc_match_str,
            }));
        if let Err(err) = self.backend.save_ui_filters(
            "gpui",
            serde_json::json!({"tabs": self.table_views.saved}),
        ) {
            self.set_error(format!("Failed to save UI filters: {err}"));
        }
    }

    pub(in crate::ui) fn text_rule_placeholder(&self) -> &'static str {
        let exc = self.filter.text_rule_draft_action == TextRuleAction::Exclude;
        if self.filter.text_rule_draft_mode == TextRuleMode::Regex {
            if exc {
                "Exclude regex pattern (e.g. sample|trailer)…"
            } else {
                "Include regex pattern (e.g. sample|trailer)…"
            }
        } else {
            match (exc, self.filter.text_rule_draft_target) {
                (true, TextRuleTarget::Path) => "Exclude folder or path text (e.g. /Archive/)…",
                (false, TextRuleTarget::Path) => "Include folder or path text (e.g. /Archive/)…",
                (true, TextRuleTarget::Name) => "Exclude text in file name (e.g. 1080p, sample)…",
                (false, TextRuleTarget::Name) => "Include text in file name (e.g. 1080p, sample)…",
                (true, TextRuleTarget::Any) => "Exclude path or text in video (Enter to add)…",
                (false, TextRuleTarget::Any) => "Include path or text in video (Enter to add)…",
            }
        }
    }

    pub(in crate::ui) fn sync_text_rule_placeholder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let ph = self.text_rule_placeholder();
        self.filter.text_rule_input.update(cx, |s, cx| {
            s.set_placeholder(ph, window, cx);
        });
    }

    pub(in crate::ui) fn add_text_filter_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.filter.text_rule_input.read(cx).value().to_string();
        let val = raw.trim().to_string();
        if val.is_empty() {
            return;
        }
        let val_lower = val.to_ascii_lowercase();
        let dup = self.filter.text_rules.iter().any(|r| {
            r.action == self.filter.text_rule_draft_action
                && r.target == self.filter.text_rule_draft_target
                && r.mode == self.filter.text_rule_draft_mode
                && r.value.to_ascii_lowercase() == val_lower
        });
        if !dup {
            let id = self.filter.text_rule_seq;
            self.filter.text_rule_seq = self.filter.text_rule_seq.wrapping_add(1);
            self.filter.text_rules.push(TextFilterRule {
                id,
                action: self.filter.text_rule_draft_action,
                target: self.filter.text_rule_draft_target,
                mode: self.filter.text_rule_draft_mode,
                value: val,
            });
        }
        self.filter.text_rule_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
        });
        self.persist_ui_filters();
        self.rebuild_filtered_cache();
        cx.notify();
    }

    /// Recomputes filtered + sorted indices over the active tab's in-memory `Vec<JobRowSummary>`
    /// so `render()` and `uniform_list` are strictly O(visible_rows).
    pub(in crate::ui) fn rebuild_filtered_cache(&mut self) {
        let prev_filtered_len = self.filter.cached_filtered_indices.len();
        // A metadata refresh can select a different tab before its view is
        // attached. Never prune or persist the old tab's selection as the new one.
        if self.meta.as_ref().is_some_and(|m| m.active_queue_id != self.table_views.owner) {
            return;
        }
        let started = Instant::now();
        self.filter.cached_filtered_indices.clear();
        self.filter.cached_active_count = 0;
        self.filter.cached_ready_count = 0;
        self.filter.cached_waiting_ids = Default::default();
        self.filter.cached_explore_counts = (0, 0, 0, 0, 0);
        self.filter.cached_total_bytes = 0;
        self.filter.cached_max_bytes = 1;
        self.filter.cached_max_bitrate = 1.0;
        self.filter.cached_max_duration = 1.0;
        self.selected_job_index = None;
        self.filter.text_rule_errors.clear();

        let Some(meta) = self.meta.as_ref() else {
            self.filter.last_filter_ms = 0.0;
            return;
        };
        let active_tab = meta
            .queues
            .iter()
            .find(|q| q.id == meta.active_queue_id)
            .or_else(|| meta.queues.first());
        let Some(tab) = active_tab else {
            self.filter.last_filter_ms = 0.0;
            return;
        };
        let Some(rows) = self.tab_rows_cache.get(&tab.id) else {
            self.filter.cached_active_count = meta
                .tab_job_summaries
                .get(&tab.id)
                .map(|s| s.total_count)
                .unwrap_or(0);
            self.filter.last_filter_ms = 0.0;
            return;
        };

        let active_mode = tab.tab_type;
        let sel_id = self.selected_job_id.as_deref();

        let mut compiled_include_rules: Vec<(
            TextRuleTarget,
            crate::queue_ops::CompiledSearchPattern,
        )> = Vec::new();
        let mut compiled_exclude_rules: Vec<(
            TextRuleTarget,
            crate::queue_ops::CompiledSearchPattern,
        )> = Vec::new();
        for rule in &self.filter.text_rules {
            match crate::queue_ops::CompiledSearchPattern::compile(
                &rule.value,
                rule.mode == TextRuleMode::Regex,
            ) {
                Ok(pat) => match rule.action {
                    TextRuleAction::Include => compiled_include_rules.push((rule.target, pat)),
                    TextRuleAction::Exclude => compiled_exclude_rules.push((rule.target, pat)),
                },
                Err(err) => {
                    self.filter.text_rule_errors.insert(rule.id, err);
                }
            }
        }
        let has_text_rules =
            !compiled_include_rules.is_empty() || !compiled_exclude_rules.is_empty();
        let include_any = self.filter.text_include_match == TextIncludeMatch::Any;
        let mut indices = Vec::with_capacity(rows.len());
        let mut ready_count = 0usize;
        let mut waiting_ids = Vec::new();
        let mut modern_count = 0usize;
        let (mut c_all, mut c_unrev, mut c_comp, mut c_prot, mut c_rep) = (0, 0, 0, 0, 0);
        let (mut cc_h264, mut cc_av1, mut cc_hevc, mut cc_prores) = (0, 0, 0, 0);
        let (mut st_listed, mut st_sel, mut st_ready, mut st_done, mut st_attn, mut st_fail) =
            (0, 0, 0, 0, 0, 0);
        let mut total_bytes = 0u64;
        let mut max_bytes = 1u64;
        let mut max_bitrate = 1.0f64;
        let mut max_duration = 1.0f64;

        // Deduplicate Video List by original source path so multiple queue variants (or an older
        // duplicate row) never render twice in the Video List; Queue Page still shows every variant.
        for (ix, j) in rows.iter().enumerate() {
            if sel_id == Some(j.id.as_str()) {
                self.selected_job_index = Some(ix);
            }
            if j.status.accepts_waiting_settings() {
                waiting_ids.push(j.id.clone());
            }
            if matches!(j.status, JobStatus::Ready | JobStatus::Queued) {
                ready_count += 1;
            }
        }
        let unique_row_indices = dedupe_video_list_row_indices(rows);
        let unique_count = unique_row_indices.len();

        for ix in unique_row_indices {
            let j = &rows[ix];
            if matches!(j.status, JobStatus::Ready | JobStatus::Queued) {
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
                let exp_ok = match self.filter.explore_filter {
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
                let codec_ok = if !self.filter.selected_codecs.is_empty() {
                    let canon = match c {
                        "H264" | "AVC1" => "H.264",
                        "HEVC" | "H265" => "HEVC",
                        "AV1" => "AV1",
                        "PRORES" => "ProRes",
                        _ => "",
                    };
                    self.filter.selected_codecs.contains(canon)
                } else {
                    match self.filter.codec_filter {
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

                let status_ok = match self.filter.status_filter {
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

                if self.filter.size_min_mb > 0.0 {
                    let thresh_bytes = (self.filter.size_min_mb * 1_048_576.0).round() as u64;
                    let ok = if self.filter.size_lt {
                        j.input_bytes < thresh_bytes
                    } else {
                        j.input_bytes >= thresh_bytes
                    };
                    if !ok {
                        continue;
                    }
                }

                if self.filter.bitrate_mbps > 0.0 {
                    let mbps = j.bitrate_mbps().unwrap_or(0.0);
                    let t = self.filter.bitrate_mbps;
                    let ok = if self.filter.bitrate_lt {
                        mbps > 0.0 && mbps < t
                    } else {
                        mbps >= t
                    };
                    if !ok {
                        continue;
                    }
                }

                if self.filter.res_height > 0 {
                    let h = j.video_height.unwrap_or(0);
                    let ok = if self.filter.res_lt {
                        h > 0 && h < self.filter.res_height
                    } else {
                        h >= self.filter.res_height
                    };
                    if !ok {
                        continue;
                    }
                }

                if self.filter.dur_secs > 0 {
                    let d = j.duration_secs.unwrap_or(0.0);
                    let t = self.filter.dur_secs as f64;
                    let ok = if self.filter.dur_lt {
                        d > 0.0 && d < t
                    } else {
                        d >= t
                    };
                    if !ok {
                        continue;
                    }
                }
            }

            if !self.filter.search_query.trim().is_empty() {
                let target_str = match self.filter.search_mode {
                    SearchMode::Name => j.filename_ref(),
                    SearchMode::Path | SearchMode::Regex => j.source_rel_path.as_str(),
                };
                if !crate::queue_ops::matches_search_pattern(
                    target_str,
                    &self.filter.search_query,
                    self.filter.search_mode == SearchMode::Regex,
                ) {
                    continue;
                }
            }
            if active_mode != TabType::Explore && has_text_rules {
                let matches_rule = |target: TextRuleTarget,
                                    pat: &crate::queue_ops::CompiledSearchPattern|
                 -> bool {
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

        match self.filter.sort_by {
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
            SortBy::NameAsc => indices
                .sort_unstable_by(|&a, &b| rows[a].filename_ref().cmp(rows[b].filename_ref())),
            SortBy::NameDesc => indices
                .sort_unstable_by(|&a, &b| rows[b].filename_ref().cmp(rows[a].filename_ref())),
            SortBy::CodecAsc => {
                indices.sort_unstable_by(|&a, &b| rows[a].video_codec.cmp(&rows[b].video_codec))
            }
            SortBy::CodecDesc => {
                indices.sort_unstable_by(|&a, &b| rows[b].video_codec.cmp(&rows[a].video_codec))
            }
            SortBy::ResDesc => indices.sort_unstable_by(|&a, &b| {
                let pa = u64::from(rows[a].video_width.unwrap_or(0))
                    * u64::from(rows[a].video_height.unwrap_or(0));
                let pb = u64::from(rows[b].video_width.unwrap_or(0))
                    * u64::from(rows[b].video_height.unwrap_or(0));
                pb.cmp(&pa)
            }),
            SortBy::ResAsc => indices.sort_unstable_by(|&a, &b| {
                let pa = u64::from(rows[a].video_width.unwrap_or(0))
                    * u64::from(rows[a].video_height.unwrap_or(0));
                let pb = u64::from(rows[b].video_width.unwrap_or(0))
                    * u64::from(rows[b].video_height.unwrap_or(0));
                pa.cmp(&pb)
            }),
        }

        let pruned_selection = {
            let visible_ids: HashSet<&str> =
                indices.iter().map(|&ix| rows[ix].id.as_str()).collect();
            prune_selection_to_visible(
                &mut self.selected_ids,
                &mut self.last_checked_anchor,
                &visible_ids,
            )
        };
        if pruned_selection {
            st_sel = self.selected_ids.len();
        }

        self.filter.cached_filtered_indices = indices;
        if self.filter.cached_filtered_indices.len() != prev_filtered_len {
            self.preview.poster_last_visible_range = 0..0;
        }
        self.filter.cached_active_count = unique_count;
        self.filter.cached_ready_count = ready_count;
        self.filter.cached_waiting_ids = std::sync::Arc::new(waiting_ids);
        self.filter.cached_modern_count = modern_count;
        self.filter.cached_explore_counts = (c_all, c_unrev, c_comp, c_prot, c_rep);
        self.filter.cached_codec_counts = (cc_h264, cc_av1, cc_hevc, cc_prores);
        self.filter.cached_status_counts = (st_listed, st_sel, st_ready, st_done, st_attn, st_fail);
        self.filter.cached_total_bytes = total_bytes;
        self.filter.cached_max_bytes = max_bytes;
        self.filter.cached_max_bitrate = max_bitrate;
        self.filter.cached_max_duration = max_duration;
        self.filter.last_filter_ms = started.elapsed().as_secs_f64() * 1000.0;
        if pruned_selection {
            self.persist_selected_ids();
        }
    }

    pub(in crate::ui) fn apply_custom_filter_input(&mut self, field: CustomFilterField) {
        match field {
            CustomFilterField::Size => {
                let val = self.filter.size_input_text.trim().parse::<f64>().unwrap_or(0.0);
                self.filter.size_min_mb = if val > 0.0 {
                    if self.filter.size_unit_gb {
                        val * 1024.0
                    } else {
                        val
                    }
                } else {
                    0.0
                };
            }
            CustomFilterField::Bitrate => {
                let val = self.filter.bitrate_input_text.trim().parse::<f64>().unwrap_or(0.0);
                self.filter.bitrate_mbps = if val > 0.0 { val } else { 0.0 };
            }
            CustomFilterField::Resolution => {
                let val = self.filter.res_input_text.trim().parse::<u32>().unwrap_or(0);
                self.filter.res_height = val;
            }
            CustomFilterField::Duration => {
                let val = self.filter.dur_input_text.trim().parse::<f64>().unwrap_or(0.0);
                let mult = match self.filter.dur_unit {
                    "h" => 3600.0,
                    "s" => 1.0,
                    _ => 60.0,
                };
                self.filter.dur_secs = if val > 0.0 {
                    (val * mult).round() as u32
                } else {
                    0
                };
            }
        }
        self.persist_ui_filters();
    }

    pub(in crate::ui) fn handle_filter_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.handle_context_menu_key(ev, window, cx) { return; }
        let key = ev.keystroke.key.as_str();
        if key == "escape" && self.message_center_open {
            self.message_center_open = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape" && self.transcode.job_edit_id.is_some() {
            if let Some((_, _, focus)) = self.transcode.job_edit_help.take() {
                window.focus(&focus, cx);
            } else {
                self.transcode.job_edit_id = None;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.forwarding.is_some() {
            if key == "escape" {
                self.stop_forward(cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.forward_targets.is_some() || self.playground_ui.picker_open {
            if key == "escape" {
                self.forward_targets = None;
                self.playground_ui.picker_open = false;
                cx.stop_propagation();
                cx.notify();
            }
            // Let the picker search field handle text, never dispatch table
            // shortcuts behind these two modal surfaces.
            return;
        }
        if self.palette.palette_open {
            let queue_view_active = self.transcode.queue_view_active;
            match key {
                "escape" => {
                    self.palette.palette_open = false;
                    cx.notify();
                }
                "down" => {
                    self.palette
                        .palette_view
                        .update(cx, |v, cx| v.move_selection(1, queue_view_active, cx));
                }
                "up" => {
                    self.palette
                        .palette_view
                        .update(cx, |v, cx| v.move_selection(-1, queue_view_active, cx));
                }
                "enter" => {
                    let action = self
                        .palette
                        .palette_view
                        .read(cx)
                        .selected_action(queue_view_active);
                    if let Some(act) = action {
                        self.palette.palette_open = false;
                        (act.run)(self, window, cx);
                    }
                }
                _ => {}
            }
            return;
        }
        // When text fields have focus, keep native caret/selection behavior.
        if (self.filter.filter_focus_handle.is_focused(window)
            || (self.transcode.job_edit_id.is_some()
                && self.transcode.job_edit_help_focus.iter().any(|f| f.is_focused(window))))
            && ev.keystroke.modifiers == Modifiers::default()
            && matches!(key, "pagedown" | "pageup" | "home" | "end")
            && !self.preview.preview_popup_open
            && !self.preview.preview_compare_open
            && !self.settings.tools_modal_open
            && !self.tasks_modal_open
            && !self.confirm_quit_open
        {
            let handle = if self.transcode.batch_resolve_open {
                Some(&self.transcode.batch_resolve_scroll_handle)
            } else if self.transcode.job_edit_id.is_some() {
                Some(&self.transcode.job_edit_scroll_handle)
            } else if self.transcode.batch_review_modal.is_some() {
                Some(&self.transcode.batch_review_scroll_handle)
            } else {
                None
            };
            if let Some(handle) = handle {
                let page = (handle.bounds().size.height - px(24.)).max(px(1.));
                let bottom = -handle.max_offset().y;
                let y = match key {
                    "pagedown" => handle.offset().y - page,
                    "pageup" => handle.offset().y + page,
                    "end" => bottom,
                    _ => px(0.),
                };
                handle.set_offset(point(px(0.), y.clamp(bottom, px(0.))));
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // Space, arrows and Delete belong to the active dialog controls,
        // never to the queue behind them.
        if self.transcode.job_edit_id.is_some() { return; }
        let Some(field) = self.filter.active_filter_input else {
            match key {
                "escape" => {
                    let mut changed = false;
                    if self.settings.tools_modal_open {
                        self.settings.tools_modal_open = false;
                        changed = true;
                    }
                    if self.preview.preview_popup_open {
                        self.close_preview_popup_modal(cx);
                        changed = true;
                    }
                    if self.preview.preview_compare_open {
                        self.close_preview_compare_modal(cx);
                        changed = true;
                    }
                    if self.tasks_modal_open {
                        self.tasks_modal_open = false;
                        changed = true;
                    }
                    if self.palette.rename_tab_id.take().is_some() {
                        changed = true;
                    }
                    if !self.palette.rename_video_busy
                        && self.palette.rename_video_job_id.take().is_some()
                    {
                        changed = true;
                    }
                    if self
                        .palette
                        .delete_source_modal
                        .as_ref()
                        .is_some_and(|m| !m.busy)
                    {
                        self.palette.delete_source_modal = None;
                        changed = true;
                    }
                    if self
                        .palette
                        .delete_output_modal
                        .as_ref()
                        .is_some_and(|m| !m.busy)
                    {
                        self.palette.delete_output_modal = None;
                        changed = true;
                    }
                    if self
                        .palette
                        .dequeue_jobs_modal
                        .as_ref()
                        .is_some_and(|m| !m.busy)
                    {
                        self.palette.dequeue_jobs_modal = None;
                        changed = true;
                    }
                    if self.palette.save_name_kind.take().is_some() {
                        changed = true;
                    }
                    if self.transcode.pending_cleanup_consent.take().is_some() {
                        changed = true;
                    }
                    if self.close_copy_review(cx) {
                        return;
                    }
                    if self.transcode.replace_larger_modal.take().is_some() {
                        changed = true;
                    }
                    if self.transcode.batch_resolve_open {
                        self.transcode.batch_resolve_open = false;
                        changed = true;
                    }
                    if self.transcode.enc_actions_menu_open {
                        self.transcode.enc_actions_menu_open = false;
                        changed = true;
                    }
                    if self.transcode.metric_bar_menu_open {
                        self.transcode.metric_bar_menu_open = false;
                        changed = true;
                    }
                    if self.transcode.tune_menu_open {
                        self.transcode.tune_menu_open = false;
                        changed = true;
                    }
                    if self.transcode.aq_menu_open {
                        self.transcode.aq_menu_open = false;
                        changed = true;
                    }
                    if self.transcode.custom_flags_menu_open {
                        self.transcode.custom_flags_menu_open = false;
                        changed = true;
                    }
                    if self.queue_ui.open_menu_job_id.take().is_some() {
                        changed = true;
                    }
                    if self.queue_ui.priority_menu_open {
                        self.queue_ui.priority_menu_open = false;
                        changed = true;
                    }
                    if self.filter.filters_drawer_open {
                        self.filter.filters_drawer_open = false;
                        changed = true;
                    }
                    if self.lineage_popover_open {
                        self.lineage_popover_open = false;
                        changed = true;
                    }
                    if self.transcode.running_encodes_popover_open {
                        self.transcode.running_encodes_popover_open = false;
                        changed = true;
                    }
                    if self.settings.bg_tasks_popover_open {
                        self.settings.bg_tasks_popover_open = false;
                        changed = true;
                    }
                    if self.settings.settings_open {
                        self.settings.settings_open = false;
                        changed = true;
                    }
                    if self.library_view_active {
                        self.library_view_active = false;
                        changed = true;
                    }
                    if self.close_col_filter() {
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }
                "up" | "down"
                    if !self.settings.settings_open && !self.filter.cached_filtered_indices.is_empty() =>
                {
                    if let Some(rows) = self.active_rows().cloned() {
                        let cur_pos = self.selected_job_id.as_deref().and_then(|sid| {
                            self.filter.cached_filtered_indices
                                .iter()
                                .position(|&ix| rows.get(ix).map(|r| r.id.as_str()) == Some(sid))
                        });
                        let len = self.filter.cached_filtered_indices.len();
                        let next_pos = match (cur_pos, key) {
                            (Some(p), "down") => (p + 1).min(len - 1),
                            (Some(p), "up") => p.saturating_sub(1),
                            (None, "down") => 0,
                            (None, "up") => len - 1,
                            _ => 0,
                        };
                        if let Some(&job_ix) = self.filter.cached_filtered_indices.get(next_pos) {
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
                "space" if !self.settings.settings_open => {
                    if let Some(id) = self.selected_job_id.clone() {
                        self.toggle_filtered_job_selection(&id, false);
                        cx.notify();
                    }
                }
                "f2"
                    if !self.settings.settings_open
                        && !self.library_view_active
                        && self.palette.rename_video_job_id.is_none()
                        && self.palette.delete_source_modal.is_none()
                        && self.palette.delete_output_modal.is_none()
                        && self.palette.dequeue_jobs_modal.is_none()
                        && self.palette.rename_tab_id.is_none()
                        && self.palette.save_name_kind.is_none() =>
                {
                    if let Some(id) = self.selected_job_id.clone() {
                        self.open_rename_video_modal(id, window, cx);
                    }
                }
                "backspace" | "delete"
                    if (key == "delete"
                        || ev.keystroke.modifiers.platform
                        || ev.keystroke.modifiers.control)
                        && !self.settings.settings_open
                        && !self.library_view_active
                        && self.palette.rename_video_job_id.is_none()
                        && self.palette.delete_source_modal.is_none()
                        && self.palette.delete_output_modal.is_none()
                        && self.palette.dequeue_jobs_modal.is_none()
                        && self.palette.rename_tab_id.is_none()
                        && self.palette.save_name_kind.is_none() =>
                {
                    let ids: Vec<String> = if !self.selected_ids.is_empty() {
                        self.selected_ids.iter().cloned().collect()
                    } else if let Some(id) = self.selected_job_id.clone() {
                        vec![id]
                    } else {
                        Vec::new()
                    };
                    if !ids.is_empty() {
                        self.open_delete_source_modal(ids, cx);
                    }
                }
                _ => {}
            }
            return;
        };
        match key {
            "escape" | "enter" => {
                self.filter.active_filter_input = None;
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
                self.filter.active_filter_input = Some(next);
                cx.notify();
            }
            "backspace" => {
                let buf = match field {
                    CustomFilterField::Size => &mut self.filter.size_input_text,
                    CustomFilterField::Bitrate => &mut self.filter.bitrate_input_text,
                    CustomFilterField::Resolution => &mut self.filter.res_input_text,
                    CustomFilterField::Duration => &mut self.filter.dur_input_text,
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
                        if chars.next().is_none() {
                            Some(c)
                        } else {
                            None
                        }
                    });
                if let Some(c) = ch {
                    let allow_dot = field != CustomFilterField::Resolution;
                    let buf = match field {
                        CustomFilterField::Size => &mut self.filter.size_input_text,
                        CustomFilterField::Bitrate => &mut self.filter.bitrate_input_text,
                        CustomFilterField::Resolution => &mut self.filter.res_input_text,
                        CustomFilterField::Duration => &mut self.filter.dur_input_text,
                    };
                    if buf.len() < 8
                        && (c.is_ascii_digit() || (allow_dot && c == '.' && !buf.contains('.')))
                    {
                        buf.push(c);
                        self.apply_custom_filter_input(field);
                        self.rebuild_filtered_cache();
                        cx.notify();
                    }
                }
            }
        }
    }

    pub(in crate::ui) fn reset_all_filters(&mut self) {
        self.filter.codec_filter = CodecFilter::All;
        self.filter.selected_codecs.clear();
        self.filter.status_filter = "all";
        self.filter.size_min_mb = 0.0;
        self.filter.size_lt = false;
        self.filter.size_input_text.clear();
        self.filter.bitrate_mbps = 0.0;
        self.filter.bitrate_lt = false;
        self.filter.bitrate_input_text.clear();
        self.filter.res_height = 0;
        self.filter.res_lt = false;
        self.filter.res_input_text.clear();
        self.filter.dur_secs = 0;
        self.filter.dur_lt = false;
        self.filter.dur_input_text.clear();
        self.filter.text_rules.clear();
        self.filter.text_rule_errors.clear();
        self.filter.text_include_match = TextIncludeMatch::All;
        self.filter.active_filter_input = None;
        self.persist_ui_filters();
    }

    pub(in crate::ui) fn active_filter_count(&self) -> usize {
        let mut n = self.filter.text_rules.len();
        if self.filter.codec_filter != CodecFilter::All || !self.filter.selected_codecs.is_empty() {
            n += 1;
        }
        if self.filter.status_filter != "all" {
            n += 1;
        }
        if self.filter.size_min_mb > 0.0 {
            n += 1;
        }
        if self.filter.bitrate_mbps > 0.0 {
            n += 1;
        }
        if self.filter.res_height > 0 {
            n += 1;
        }
        if self.filter.dur_secs > 0 {
            n += 1;
        }
        n
    }

    pub(in crate::ui) fn render_filters_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (cc_h264, cc_av1, cc_hevc, cc_prores) = self.filter.cached_codec_counts;
        let (st_listed, st_sel, st_ready, st_done, st_attn, st_fail) = self.filter.cached_status_counts;
        let match_count = self.filter.cached_filtered_indices.len();
        let match_bytes = self.filter.cached_total_bytes;

        let best_savings_on = self.filter.codec_filter == CodecFilter::NonModern
            && self.filter.selected_codecs.is_empty()
            && !self.filter.size_lt
            && (self.filter.size_min_mb - 1024.0).abs() < 0.01;
        let excl_modern_on =
            self.filter.codec_filter == CodecFilter::NonModern && self.filter.selected_codecs.is_empty();
        let br20_on = !self.filter.bitrate_lt && (self.filter.bitrate_mbps - 20.0).abs() < 0.01;
        let modern_only_on =
            self.filter.codec_filter == CodecFilter::ModernOnly && self.filter.selected_codecs.is_empty();

        let codec_chips = [
            ("H.264", cc_h264),
            ("AV1", cc_av1),
            ("HEVC", cc_hevc),
            ("ProRes", cc_prores),
        ];
        let status_pills = [
            ("all", "All", self.filter.cached_active_count),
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
        let res_presets: [(u32, &str); 4] =
            [(0, "Any"), (720, "720p"), (1080, "1080p"), (2160, "4K")];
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
                                        this.filter.filters_drawer_open = false;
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
                                    this.filter.selected_codecs.clear();
                                    this.filter.codec_filter = CodecFilter::NonModern;
                                    this.filter.size_lt = false;
                                    this.filter.size_min_mb = 1024.0;
                                    this.filter.size_unit_gb = true;
                                    this.filter.size_input_text = "1".to_string();
                                }
                                this.persist_ui_filters();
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
                                this.filter.selected_codecs.clear();
                                this.filter.codec_filter = if excl_modern_on {
                                    CodecFilter::All
                                } else {
                                    CodecFilter::NonModern
                                };
                                this.persist_ui_filters();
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
                                this.filter.bitrate_lt = false;
                                this.filter.bitrate_mbps = if br20_on { 0.0 } else { 20.0 };
                                this.filter.bitrate_input_text = if br20_on {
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
                                this.filter.selected_codecs.clear();
                                this.filter.codec_filter = if modern_only_on {
                                    CodecFilter::All
                                } else {
                                    CodecFilter::ModernOnly
                                };
                                this.persist_ui_filters();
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
                    .filter.text_rules
                    .iter()
                    .filter(|r| r.action == TextRuleAction::Include)
                    .count();
                let draft_is_exc = self.filter.text_rule_draft_action == TextRuleAction::Exclude;
                let draft_is_regex = self.filter.text_rule_draft_mode == TextRuleMode::Regex;
                let target_lbl = match self.filter.text_rule_draft_target {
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
                                    .child(lucide_icon(
                                        IconName::FolderOpen,
                                        12.5,
                                        Palette::muted(),
                                    ))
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
                                            .text_color(
                                                if self.filter.text_include_match == TextIncludeMatch::All
                                                {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )
                                            .font_weight(
                                                if self.filter.text_include_match == TextIncludeMatch::All
                                                {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                },
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.filter.text_include_match = TextIncludeMatch::All;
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
                                            .text_color(
                                                if self.filter.text_include_match == TextIncludeMatch::Any
                                                {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )
                                            .font_weight(
                                                if self.filter.text_include_match == TextIncludeMatch::Any
                                                {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                },
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.filter.text_include_match = TextIncludeMatch::Any;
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
                                                this.filter.text_rule_draft_action =
                                                    match this.filter.text_rule_draft_action {
                                                        TextRuleAction::Include => {
                                                            TextRuleAction::Exclude
                                                        }
                                                        TextRuleAction::Exclude => {
                                                            TextRuleAction::Include
                                                        }
                                                    };
                                                this.sync_text_rule_placeholder(window, cx);
                                                cx.notify();
                                            }))
                                            .child(if draft_is_exc {
                                                "− Exclude"
                                            } else {
                                                "+ Include"
                                            }),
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
                                                this.filter.text_rule_draft_target = match this
                                                    .filter.text_rule_draft_target
                                                {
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
                                                Input::new(&self.filter.text_rule_input)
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
                                                this.filter.text_rule_draft_mode =
                                                    match this.filter.text_rule_draft_mode {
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
                    .when(!self.filter.text_rules.is_empty(), |el| {
                        el.child(div().flex().flex_wrap().gap(px(6.0)).children(
                            self.filter.text_rules.iter().map(|rule| {
                                let rid = rule.id;
                                let is_exc = rule.action == TextRuleAction::Exclude;
                                let has_err = self.filter.text_rule_errors.contains_key(&rid);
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
                                                if let Some(r) =
                                                    this.filter.text_rules.iter_mut().find(|r| r.id == rid)
                                                {
                                                    r.action = match r.action {
                                                        TextRuleAction::Include => {
                                                            TextRuleAction::Exclude
                                                        }
                                                        TextRuleAction::Exclude => {
                                                            TextRuleAction::Include
                                                        }
                                                    };
                                                    this.persist_ui_filters();
                                                    this.rebuild_filtered_cache();
                                                    cx.notify();
                                                }
                                            }))
                                            .child(if is_exc {
                                                "− Exclude"
                                            } else {
                                                "+ Include"
                                            }),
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
                                                this.filter.text_rules.retain(|r| r.id != rid);
                                                this.persist_ui_filters();
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(
                                                IconName::X,
                                                10.5,
                                                Palette::muted(),
                                            )),
                                    )
                            }),
                        ))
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
                                            .child(lucide_icon(
                                                IconName::Film,
                                                12.0,
                                                Palette::muted(),
                                            ))
                                            .child("Encodings in Queue"),
                                    )
                                    .child(
                                        div()
                                            .id("fr-codec-any")
                                            .cursor_pointer()
                                            .text_color(
                                                if self.filter.selected_codecs.is_empty()
                                                    && self.filter.codec_filter == CodecFilter::All
                                                {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                },
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.filter.selected_codecs.clear();
                                                this.filter.codec_filter = CodecFilter::All;
                                                this.persist_ui_filters();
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
                                                this.filter.selected_codecs.clear();
                                                this.filter.codec_filter = CodecFilter::NonModern;
                                                this.persist_ui_filters();
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child("Non-HEVC/AV1"),
                                    ),
                            )
                            .child(div().flex().flex_wrap().gap(px(6.0)).children(
                                codec_chips.into_iter().map(|(name, cnt)| {
                                    let on = self.filter.selected_codecs.contains(name);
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
                                            this.filter.codec_filter = CodecFilter::All;
                                            if this.filter.selected_codecs.contains(name) {
                                                this.filter.selected_codecs.remove(name);
                                            } else {
                                                this.filter.selected_codecs.insert(name);
                                            }
                                            this.persist_ui_filters();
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
                                }),
                            )),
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
                                div().flex().flex_wrap().gap(px(5.0)).children(
                                    status_pills
                                        .into_iter()
                                        .filter(|(k, _, cnt)| {
                                            *k == "all" || *cnt > 0 || self.filter.status_filter == *k
                                        })
                                        .map(|(k, lbl, cnt)| {
                                            let on = self.filter.status_filter == k;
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
                                                    this.filter.status_filter = k;
                                                    this.persist_ui_filters();
                                                    this.rebuild_filtered_cache();
                                                    cx.notify();
                                                }))
                                                .child(lbl)
                                                .child(div().text_color(Palette::muted()).child(
                                                    format!("({})", format_compact_count(cnt)),
                                                ))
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
                        let focused = self.filter.active_filter_input == Some(CustomFilterField::Size);
                        let val_disp = if self.filter.size_input_text.is_empty() {
                            if focused {
                                "|".to_string()
                            } else {
                                "Custom…".to_string()
                            }
                        } else if focused {
                            format!("{}|", self.filter.size_input_text)
                        } else {
                            self.filter.size_input_text.clone()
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
                                    .border_color(if focused {
                                        Palette::accent()
                                    } else {
                                        Palette::border()
                                    })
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
                                                this.filter.size_lt = !this.filter.size_lt;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.filter.size_lt { "<" } else { "≥" }),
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
                                            .text_color(
                                                if self.filter.size_input_text.is_empty() && !focused {
                                                    Palette::muted()
                                                } else {
                                                    Palette::text()
                                                },
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.filter.active_filter_input =
                                                    Some(CustomFilterField::Size);
                                                window.focus(&this.filter.filter_focus_handle, cx);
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
                                                this.filter.size_unit_gb = !this.filter.size_unit_gb;
                                                this.apply_custom_filter_input(
                                                    CustomFilterField::Size,
                                                );
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.filter.size_unit_gb { "GB" } else { "MB" }),
                                    ),
                            )
                            .child(div().flex().flex_wrap().gap(px(4.0)).children(
                                size_presets.into_iter().enumerate().map(
                                    |(i, (mb, lbl, is_gb, txt))| {
                                        let on = (self.filter.size_min_mb - mb).abs() < 0.01;
                                        div()
                                            .id(SharedString::from(format!("fr-sz-{i}")))
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if on {
                                                Palette::accent_soft()
                                            } else {
                                                Palette::surface_elevated()
                                            })
                                            .text_color(if on {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.filter.size_min_mb = mb;
                                                this.filter.size_unit_gb = is_gb;
                                                this.filter.size_input_text = txt.to_string();
                                                this.filter.active_filter_input = None;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    },
                                ),
                            ))
                    })
                    // Column 2: Bitrate
                    .child({
                        let focused = self.filter.active_filter_input == Some(CustomFilterField::Bitrate);
                        let val_disp = if self.filter.bitrate_input_text.is_empty() {
                            if focused {
                                "|".to_string()
                            } else {
                                "Custom…".to_string()
                            }
                        } else if focused {
                            format!("{}|", self.filter.bitrate_input_text)
                        } else {
                            self.filter.bitrate_input_text.clone()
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
                                    .border_color(if focused {
                                        Palette::accent()
                                    } else {
                                        Palette::border()
                                    })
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
                                                this.filter.bitrate_lt = !this.filter.bitrate_lt;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.filter.bitrate_lt { "<" } else { "≥" }),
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
                                            .text_color(
                                                if self.filter.bitrate_input_text.is_empty() && !focused {
                                                    Palette::muted()
                                                } else {
                                                    Palette::text()
                                                },
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.filter.active_filter_input =
                                                    Some(CustomFilterField::Bitrate);
                                                window.focus(&this.filter.filter_focus_handle, cx);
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
                                div().flex().flex_wrap().gap(px(4.0)).children(
                                    br_presets.into_iter().enumerate().map(
                                        |(i, (mbps, lbl, txt))| {
                                            let on = (self.filter.bitrate_mbps - mbps).abs() < 0.01;
                                            div()
                                                .id(SharedString::from(format!("fr-br-{i}")))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .text_xs()
                                                .bg(if on {
                                                    Palette::accent_soft()
                                                } else {
                                                    Palette::surface_elevated()
                                                })
                                                .text_color(if on {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.filter.bitrate_mbps = mbps;
                                                    this.filter.bitrate_input_text = txt.to_string();
                                                    this.filter.active_filter_input = None;
                                                    this.rebuild_filtered_cache();
                                                    cx.notify();
                                                }))
                                                .child(lbl)
                                        },
                                    ),
                                ),
                            )
                    })
                    // Column 3: Resolution
                    .child({
                        let focused =
                            self.filter.active_filter_input == Some(CustomFilterField::Resolution);
                        let val_disp = if self.filter.res_input_text.is_empty() {
                            if focused {
                                "|".to_string()
                            } else {
                                "Custom…".to_string()
                            }
                        } else if focused {
                            format!("{}|", self.filter.res_input_text)
                        } else {
                            self.filter.res_input_text.clone()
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
                                    .border_color(if focused {
                                        Palette::accent()
                                    } else {
                                        Palette::border()
                                    })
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
                                                this.filter.res_lt = !this.filter.res_lt;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.filter.res_lt { "<" } else { "≥" }),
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
                                            .text_color(
                                                if self.filter.res_input_text.is_empty() && !focused {
                                                    Palette::muted()
                                                } else {
                                                    Palette::text()
                                                },
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.filter.active_filter_input =
                                                    Some(CustomFilterField::Resolution);
                                                window.focus(&this.filter.filter_focus_handle, cx);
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
                            .child(div().flex().flex_wrap().gap(px(4.0)).children(
                                res_presets.into_iter().map(|(h, lbl)| {
                                    let on = self.filter.res_height == h;
                                    div()
                                        .id(SharedString::from(format!("fr-res-{h}")))
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if on {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface_elevated()
                                        })
                                        .text_color(if on {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.filter.res_height = h;
                                            this.filter.res_input_text =
                                                if h > 0 { h.to_string() } else { String::new() };
                                            this.filter.active_filter_input = None;
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                }),
                            ))
                    })
                    // Column 4: Duration
                    .child({
                        let focused = self.filter.active_filter_input == Some(CustomFilterField::Duration);
                        let val_disp = if self.filter.dur_input_text.is_empty() {
                            if focused {
                                "|".to_string()
                            } else {
                                "Custom…".to_string()
                            }
                        } else if focused {
                            format!("{}|", self.filter.dur_input_text)
                        } else {
                            self.filter.dur_input_text.clone()
                        };
                        let dur_unit_lbl = match self.filter.dur_unit {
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
                                    .border_color(if focused {
                                        Palette::accent()
                                    } else {
                                        Palette::border()
                                    })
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
                                                this.filter.dur_lt = !this.filter.dur_lt;
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(if self.filter.dur_lt { "<" } else { "≥" }),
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
                                            .text_color(
                                                if self.filter.dur_input_text.is_empty() && !focused {
                                                    Palette::muted()
                                                } else {
                                                    Palette::text()
                                                },
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.filter.active_filter_input =
                                                    Some(CustomFilterField::Duration);
                                                window.focus(&this.filter.filter_focus_handle, cx);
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
                                                this.filter.dur_unit = match this.filter.dur_unit {
                                                    "m" => "s",
                                                    "s" => "h",
                                                    _ => "m",
                                                };
                                                this.apply_custom_filter_input(
                                                    CustomFilterField::Duration,
                                                );
                                                this.rebuild_filtered_cache();
                                                cx.notify();
                                            }))
                                            .child(dur_unit_lbl),
                                    ),
                            )
                            .child(div().flex().flex_wrap().gap(px(4.0)).children(
                                dur_presets.into_iter().map(|(secs, lbl)| {
                                    let on = self.filter.dur_secs == secs;
                                    div()
                                        .id(SharedString::from(format!("fr-dur-{secs}")))
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if on {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface_elevated()
                                        })
                                        .text_color(if on {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.filter.dur_secs = secs;
                                            if secs == 0 {
                                                this.filter.dur_input_text.clear();
                                            } else if secs >= 3600 {
                                                this.filter.dur_unit = "h";
                                                this.filter.dur_input_text = format!("{}", secs / 3600);
                                            } else {
                                                this.filter.dur_unit = "m";
                                                this.filter.dur_input_text = format!("{}", secs / 60);
                                            }
                                            this.filter.active_filter_input = None;
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                }),
                            ))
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
                            .child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded_full()
                                    .bg(Palette::accent()),
                            )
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
                                            for &ix in &this.filter.cached_filtered_indices {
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
                                            for &ix in &this.filter.cached_filtered_indices {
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
                                            for &ix in &this.filter.cached_filtered_indices {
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

    pub(in crate::ui) fn render_explore_filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (c_all, c_unrev, c_comp, c_prot, c_rep) = self.filter.cached_explore_counts;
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
                        let active = self.filter.explore_filter == f;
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
                                this.filter.explore_filter = f;
                                this.persist_ui_filters();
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
                                    .tooltip(shell_tooltip("List view"))
                                    .bg(
                                        if !self.transcode.stats_view_active
                                            && self.transcode.view_display_mode == ViewDisplayMode::List
                                        {
                                            Palette::seg_active()
                                        } else {
                                            rgba(0x00000000)
                                        },
                                    )
                                    .when(
                                        self.transcode.stats_view_active
                                            || self.transcode.view_display_mode != ViewDisplayMode::List,
                                        |el| el.hover(|s| s.bg(Palette::hover_bg())),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transcode.stats_view_active = false;
                                        this.transcode.view_display_mode = ViewDisplayMode::List;
                                        this.transcode.metric_bar_menu_open = false;
                                        this.transcode.columns_menu_open = false;
                                        this.persist_ui_filters();
                                        this.ensure_posters_warmed_for_active_tab(cx);
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::List,
                                        13.0,
                                        if !self.transcode.stats_view_active
                                            && self.transcode.view_display_mode == ViewDisplayMode::List
                                        {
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
                                    .tooltip(shell_tooltip("Gallery view"))
                                    .bg(
                                        if !self.transcode.stats_view_active
                                            && self.transcode.view_display_mode == ViewDisplayMode::Gallery
                                        {
                                            Palette::seg_active()
                                        } else {
                                            rgba(0x00000000)
                                        },
                                    )
                                    .when(
                                        self.transcode.stats_view_active
                                            || self.transcode.view_display_mode != ViewDisplayMode::Gallery,
                                        |el| el.hover(|s| s.bg(Palette::hover_bg())),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transcode.stats_view_active = false;
                                        this.transcode.view_display_mode = ViewDisplayMode::Gallery;
                                        this.transcode.metric_bar_menu_open = false;
                                        this.transcode.columns_menu_open = false;
                                        this.persist_ui_filters();
                                        this.ensure_posters_warmed_for_active_tab(cx);
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::LayoutGrid,
                                        13.0,
                                        if !self.transcode.stats_view_active
                                            && self.transcode.view_display_mode == ViewDisplayMode::Gallery
                                        {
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
                                    .tooltip(shell_tooltip("Graph & Stats"))
                                    .text_xs()
                                    .font_weight(if self.transcode.stats_view_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .bg(if self.transcode.stats_view_active {
                                        Palette::seg_active()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if self.transcode.stats_view_active {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(!self.transcode.stats_view_active, |el| {
                                        el.hover(|s| {
                                            s.bg(Palette::hover_bg()).text_color(Palette::text())
                                        })
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transcode.stats_view_active = true;
                                        this.transcode.metric_bar_menu_open = false;
                                        this.transcode.columns_menu_open = false;
                                        this.persist_ui_filters();
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::ChartColumn,
                                        12.0,
                                        if self.transcode.stats_view_active {
                                            Palette::text()
                                        } else {
                                            Palette::muted()
                                        },
                                    ))
                                    .child("Stats & Graphs"),
                            ),
                    )
                    .when(
                        !self.transcode.stats_view_active && self.transcode.view_display_mode == ViewDisplayMode::List,
                        |el| el.child(self.render_columns_picker("exp", cx)),
                    )
                    .when(
                        !self.transcode.stats_view_active
                            && self.transcode.view_display_mode == ViewDisplayMode::Gallery,
                        |el| el.child(self.render_metric_bar_dropdown("exp", cx)),
                    )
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
                                this.filter.sort_by = if this.filter.sort_by == SortBy::BitrateDesc {
                                    SortBy::SizeDesc
                                } else {
                                    SortBy::BitrateDesc
                                };
                                this.persist_ui_filters();
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child(if self.filter.sort_by == SortBy::BitrateDesc {
                                "Sort: Highest Bitrate First"
                            } else {
                                "Sort: Largest First (Reclaim Max GB)"
                            }),
                    ),
            )
    }

    pub(in crate::ui) fn forward_selected(&mut self) {
        // Snapshot the visible order at invocation. An unrelated checked row
        // must not leak into a single-row Forward command or a late popup.
        let Some(rows) = self.active_rows() else {
            return;
        };
        let ids: Vec<_> = self
            .filter
            .cached_filtered_indices
            .iter()
            .filter_map(|&ix| rows.get(ix))
            .filter(|row| self.selected_ids.contains(&row.id))
            .map(|row| row.id.clone())
            .collect();
        if !ids.is_empty() && ids.len() == self.selected_ids.len() {
            self.forward_targets = Some(ids);
        } else {
            self.set_error("The selection changed. Choose videos in this tab again.");
        }
    }

    pub(in crate::ui) fn open_in_transcode(
        &mut self,
        queue_id: &str,
        ids: &[String],
        cx: &mut Context<Self>,
    ) {
        let selected: std::collections::HashSet<_> = ids.iter().cloned().collect();
        let Some(rows) = self.active_rows() else { return };
        if self.active_queue_id() != queue_id || selected.is_empty()
            || rows.iter().filter(|row| selected.contains(&row.id)).count() != selected.len()
        {
            self.set_error("The selection changed. Choose videos in this tab again.");
            cx.notify();
            return;
        }
        self.selected_job_index = rows.iter().position(|row| row.id == ids[0]);
        self.selected_ids = selected;
        self.selected_job_id = Some(ids[0].clone());
        self.persist_selected_ids();
        self.transcode.queue_view_active = false;
        self.transcode.stats_view_active = false;
        self.switch_active_tab_mode(TabType::Encode, cx);
        cx.notify();
    }

    pub(super) fn forward_to_new_tab(
        &mut self,
        source: String,
        mode: TabType,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.forwarding.is_some() { return; }
        if source != self.active_queue_id() || ids.is_empty() {
            self.set_error("That selection changed. Choose the videos again.");
            cx.notify();
            return;
        }
        self.forwarding = Some(ForwardPending {
            source: source.clone(), count: ids.len(), mode, stopping: false,
        });
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let owner = source.clone();
            let result = cx.background_executor().spawn(async move {
                backend.forward_resources_to_tab(&source, None, mode, &ids)
            }).await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |app, cx| {
                    let stopping = app.forwarding.take().is_some_and(|f| f.stopping);
                    match result {
                        Ok(dest) => {
                            if let Some(meta) = app.meta.as_mut() {
                                if !meta.queues.iter().any(|q| q.id == dest.id) {
                                    meta.queues.push(dest.clone());
                                }
                            }
                            if app.active_queue_id() == owner {
                                app.select_resource_tab(&dest.id, window, cx);
                            }
                            if app.active_queue_id() == dest.id {
                                app.ensure_tab_rows_loaded(&dest.id, true, cx);
                            }
                            if stopping {
                                app.set_status("Forward finished before it could stop.");
                            }
                        }
                        Err(e) if stopping && e.contains("Forward stopped") => app.set_status(e),
                        Err(e) => app.set_error(e),
                    }
                    cx.notify();
                });
            });
        }).detach();
    }

    fn stop_forward(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.forwarding.as_mut() else { return };
        if run.mode == TabType::Edit || run.stopping { return; }
        if self.backend.cancel_tab_forward(&run.source) {
            run.stopping = true;
            cx.notify();
        }
    }

    pub(super) fn render_forward_pending(
        &self,
        pending: &ForwardPending,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div().id("forward-pending").absolute().inset_0().bg(rgba(0x00000099))
            .flex().items_center().justify_center().occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex().items_center().p(px(16.)).gap(px(12.)).rounded(px(12.))
                .bg(Palette::surface()).text_sm().text_color(Palette::text())
                .child(format!("Forwarding {} selected…", pending.count))
                .when(pending.mode != TabType::Edit, |el| {
                    el.child(modal_btn_when(
                        "forward-stop",
                        if pending.stopping { "Stopping…" } else { "Stop" },
                        false,
                        pending.stopping.then_some("Waiting for the current file to finish."),
                        cx.listener(|app, _, _, cx| app.stop_forward(cx)),
                    ))
                }))
    }

    pub(in crate::ui) fn render_forward_modal(
        &self,
        ids: &[String],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let from_qid = self.active_queue_id();
        let count = ids.len();
        let targets = [
            (TabType::Encode, "Open in Transcode", IconName::Zap, true),
            (TabType::Playground, "Open in Playground", IconName::FlaskConical, true),
            (TabType::Encode, "New Transcode Tab", IconName::Zap, false),
            (TabType::Edit, "New Edit Tab", IconName::Scissors, false),
            (TabType::Explore, "New Explore Tab", IconName::Search, false),
            (TabType::Organize, "New Organize Tab", IconName::FolderOpen, false),
            (TabType::Repair, "New Repair Tab", IconName::Wrench, false),
        ];
        div().id("forward-modal-backdrop").absolute().inset_0().bg(rgba(0x00000099))
            .flex().items_center().justify_center().occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.forward_targets = None;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(div().id("forward-modal").debug_selector(|| "forward-modal".into()).w(px(484.)).max_w(relative(0.92))
                .flex().flex_col().p(px(16.)).gap(px(12.)).rounded(px(12.))
                .bg(Palette::surface()).border_1().border_color(Palette::border_strong()).shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(Palette::text())
                    .child(format!("Forward {count} selected item{}", if count == 1 { "" } else { "s" })))
                .child(div().text_xs().text_color(Palette::muted())
                    .child("Open in Transcode or Playground keeps the selection in this tab."))
                .child(div().flex().flex_wrap().gap(px(8.)).children(targets.into_iter().map(|(mode, label, icon, in_place)| {
                    let qid = from_qid.clone();
                    div().id(SharedString::from(format!("fwd-{label}"))).debug_selector(|| format!("fwd-{label}")).flex().items_center().gap(px(5.))
                        .px(px(9.)).py(px(6.)).rounded(px(7.)).cursor_pointer().bg(Palette::surface_elevated())
                        .hover(|s| s.bg(Palette::hover_bg())).text_xs().text_color(Palette::text())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let Some(ids) = this.forward_targets.take() else { return; };
                            if this.active_queue_id() != qid {
                                this.set_error("That selection belongs to a different tab.");
                            } else if in_place && mode == TabType::Encode {
                                this.open_in_transcode(&qid, &ids, cx);
                            } else if mode == TabType::Playground {
                                this.playground_open_job_ids(&ids, cx);
                            } else {
                                this.forward_to_new_tab(qid.clone(), mode, ids, window, cx);
                            }
                            cx.notify();
                        }))
                        .child(lucide_icon(icon, 12., Palette::accent_text())).child(label)
                })))
                .child(div().flex().justify_end().child(modal_btn("forward-cancel", "Cancel", false,
                    cx.listener(|this, _, _, cx| {
                        this.forward_targets = None;
                        cx.notify();
                    })))))
    }

    pub(in crate::ui) fn open_col_filter(&self) -> Option<ColFilterColumn> {
        OPEN_COL_FILTER.with(|cell| *cell.borrow())
    }

    pub(in crate::ui) fn toggle_col_filter(&mut self, col: ColFilterColumn) {
        OPEN_COL_FILTER.with(|cell| {
            let mut cur = cell.borrow_mut();
            if *cur == Some(col) {
                *cur = None;
            } else {
                *cur = Some(col);
            }
        });
    }

    pub(in crate::ui) fn close_col_filter(&mut self) -> bool {
        OPEN_COL_FILTER.with(|cell| cell.borrow_mut().take().is_some())
    }

    pub(in crate::ui) fn is_col_filter_active(&self, col: ColFilterColumn) -> bool {
        match col {
            ColFilterColumn::File => {
                !self.filter.search_query.trim().is_empty() || !self.filter.text_rules.is_empty()
            }
            ColFilterColumn::Codec => {
                self.filter.codec_filter != CodecFilter::All
                    || !self.filter.selected_codecs.is_empty()
            }
            ColFilterColumn::Resolution => self.filter.res_height > 0,
            ColFilterColumn::Duration => self.filter.dur_secs > 0,
            ColFilterColumn::Size => self.filter.size_min_mb > 0.0,
            ColFilterColumn::Bitrate => self.filter.bitrate_mbps > 0.0,
            ColFilterColumn::Status => self.filter.status_filter != "all",
        }
    }

    pub(in crate::ui) fn render_col_filter_popover(
        &self,
        col: ColFilterColumn,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = match col {
            ColFilterColumn::File => "FILTER FILE & PATH",
            ColFilterColumn::Codec => "FILTER CODEC",
            ColFilterColumn::Resolution => "FILTER RESOLUTION",
            ColFilterColumn::Duration => "FILTER DURATION",
            ColFilterColumn::Size => "FILTER FILE SIZE",
            ColFilterColumn::Bitrate => "FILTER BITRATE",
            ColFilterColumn::Status => "FILTER STATUS",
        };
        let is_active = self.is_col_filter_active(col);

        let mut menu = dropdown_menu_surface(256.0)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pr(px(4.0))
                    .child(dropdown_menu_header(title))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(is_active, |d| {
                                d.child(
                                    div()
                                        .id("col-flt-clear")
                                        .cursor_pointer()
                                        .text_size(px(10.5))
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            match col {
                                                ColFilterColumn::File => {
                                                    this.filter.search_query.clear();
                                                    this.filter.text_rules.clear();
                                                    this.filter.text_rule_errors.clear();
                                                }
                                                ColFilterColumn::Codec => {
                                                    this.filter.codec_filter = CodecFilter::All;
                                                    this.filter.selected_codecs.clear();
                                                }
                                                ColFilterColumn::Resolution => {
                                                    this.filter.res_height = 0;
                                                    this.filter.res_lt = false;
                                                    this.filter.res_input_text.clear();
                                                }
                                                ColFilterColumn::Duration => {
                                                    this.filter.dur_secs = 0;
                                                    this.filter.dur_lt = false;
                                                    this.filter.dur_input_text.clear();
                                                }
                                                ColFilterColumn::Size => {
                                                    this.filter.size_min_mb = 0.0;
                                                    this.filter.size_lt = false;
                                                    this.filter.size_input_text.clear();
                                                }
                                                ColFilterColumn::Bitrate => {
                                                    this.filter.bitrate_mbps = 0.0;
                                                    this.filter.bitrate_lt = false;
                                                    this.filter.bitrate_input_text.clear();
                                                }
                                                ColFilterColumn::Status => {
                                                    this.filter.status_filter = "all";
                                                }
                                            }
                                            this.persist_ui_filters();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }))
                                        .child("Clear"),
                                )
                            })
                            .child(
                                div()
                                    .id("col-flt-close")
                                    .cursor_pointer()
                                    .p(px(2.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_col_filter();
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(IconName::X, 11.0, Palette::muted())),
                            ),
                    ),
            );

        match col {
            ColFilterColumn::File => {
                let modes = [
                    (SearchMode::Name, "Name"),
                    (SearchMode::Path, "Path"),
                    (SearchMode::Regex, "Regex"),
                ];
                menu = menu
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(4.0))
                            .children(modes.into_iter().map(|(m, lbl)| {
                                choice_pill(
                                    SharedString::from(format!("col-flt-sm-{lbl}")),
                                    lbl,
                                    self.filter.search_mode == m,
                                    cx.listener(move |this, _, _, cx| {
                                        this.filter.search_mode = m;
                                        this.persist_ui_filters();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }),
                                )
                            })),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(3.0))
                            .text_size(px(10.5))
                            .text_color(Palette::muted())
                            .child(format!(
                                "{} active path/text rule(s)",
                                self.filter.text_rules.len()
                            )),
                    )
                    .child(
                        dropdown_menu_item("col-flt-open-rules", false)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_col_filter();
                                this.filter.filters_drawer_open = true;
                                cx.notify();
                            }))
                            .child("Open Path & Text Rules…")
                            .child(lucide_icon(
                                IconName::SlidersHorizontal,
                                11.0,
                                Palette::accent_text(),
                            )),
                    );
            }
            ColFilterColumn::Codec => {
                let (cc_h264, cc_av1, cc_hevc, cc_prores) = self.filter.cached_codec_counts;
                let presets = [
                    (CodecFilter::All, "Any"),
                    (CodecFilter::NonModern, "Non-HEVC/AV1"),
                    (CodecFilter::ModernOnly, "HEVC/AV1 Only"),
                ];
                menu = menu
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(4.0))
                            .children(presets.into_iter().map(|(cf, lbl)| {
                                let on = self.filter.selected_codecs.is_empty()
                                    && self.filter.codec_filter == cf;
                                choice_pill(
                                    SharedString::from(format!("col-flt-cp-{cf:?}")),
                                    lbl,
                                    on,
                                    cx.listener(move |this, _, _, cx| {
                                        this.filter.selected_codecs.clear();
                                        this.filter.codec_filter = cf;
                                        this.persist_ui_filters();
                                        this.rebuild_filtered_cache();
                                        cx.notify();
                                    }),
                                )
                            })),
                    )
                    .children(
                        [
                            ("H.264", cc_h264),
                            ("HEVC", cc_hevc),
                            ("AV1", cc_av1),
                            ("ProRes", cc_prores),
                        ]
                        .into_iter()
                        .map(|(name, cnt)| {
                            let on = self.filter.selected_codecs.contains(name);
                            dropdown_menu_item(
                                SharedString::from(format!("col-flt-cc-{name}")),
                                on,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filter.codec_filter = CodecFilter::All;
                                if this.filter.selected_codecs.contains(name) {
                                    this.filter.selected_codecs.remove(name);
                                } else {
                                    this.filter.selected_codecs.insert(name);
                                }
                                this.persist_ui_filters();
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(checkbox(
                                        SharedString::from(format!("col-flt-cc-cb-{name}")),
                                        on,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.filter.codec_filter = CodecFilter::All;
                                            if this.filter.selected_codecs.contains(name) {
                                                this.filter.selected_codecs.remove(name);
                                            } else {
                                                this.filter.selected_codecs.insert(name);
                                            }
                                            this.persist_ui_filters();
                                            this.rebuild_filtered_cache();
                                            cx.notify();
                                        }),
                                    ))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_color(Palette::muted())
                                    .child(format_compact_count(cnt)),
                            )
                        }),
                    );
            }
            ColFilterColumn::Resolution => {
                let presets = [
                    (0u32, "Any"),
                    (480, "480p"),
                    (720, "720p"),
                    (1080, "1080p"),
                    (1440, "1440p"),
                    (2160, "4K (2160p)"),
                ];
                menu = menu
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(4.0))
                            .child(choice_pill(
                                "col-flt-res-ge",
                                "≥ At least",
                                !self.filter.res_lt,
                                cx.listener(|this, _, _, cx| {
                                    this.filter.res_lt = false;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "col-flt-res-lt",
                                "< Below",
                                self.filter.res_lt,
                                cx.listener(|this, _, _, cx| {
                                    this.filter.res_lt = true;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }),
                            )),
                    )
                    .children(presets.into_iter().map(|(h, lbl)| {
                        let on = self.filter.res_height == h;
                        dropdown_menu_item(SharedString::from(format!("col-flt-res-{h}")), on)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filter.res_height = h;
                                this.filter.res_input_text = if h > 0 {
                                    h.to_string()
                                } else {
                                    String::new()
                                };
                                this.persist_ui_filters();
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child(lbl)
                            .when(on, |d| {
                                d.child(lucide_icon(
                                    IconName::Check,
                                    11.0,
                                    Palette::accent_text(),
                                ))
                            })
                    }));
            }
            ColFilterColumn::Duration => {
                let presets = [
                    (0u32, "Any"),
                    (60, "1m"),
                    (300, "5m"),
                    (900, "15m"),
                    (3600, "1h"),
                ];
                menu = menu
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(4.0))
                            .child(choice_pill(
                                "col-flt-dur-ge",
                                "≥ At least",
                                !self.filter.dur_lt,
                                cx.listener(|this, _, _, cx| {
                                    this.filter.dur_lt = false;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "col-flt-dur-lt",
                                "< Shorter than",
                                self.filter.dur_lt,
                                cx.listener(|this, _, _, cx| {
                                    this.filter.dur_lt = true;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }),
                            )),
                    )
                    .children(presets.into_iter().map(|(secs, lbl)| {
                        let on = self.filter.dur_secs == secs;
                        dropdown_menu_item(SharedString::from(format!("col-flt-dur-{secs}")), on)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filter.dur_secs = secs;
                                if secs == 0 {
                                    this.filter.dur_input_text.clear();
                                } else if secs >= 3600 {
                                    this.filter.dur_unit = "h";
                                    this.filter.dur_input_text = format!("{}", secs / 3600);
                                } else {
                                    this.filter.dur_unit = "m";
                                    this.filter.dur_input_text = format!("{}", secs / 60);
                                }
                                this.persist_ui_filters();
                                this.rebuild_filtered_cache();
                                cx.notify();
                            }))
                            .child(lbl)
                            .when(on, |d| {
                                d.child(lucide_icon(
                                    IconName::Check,
                                    11.0,
                                    Palette::accent_text(),
                                ))
                            })
                    }));
            }
            ColFilterColumn::Size => {
                let presets: [(f64, &str, bool, &str); 5] = [
                    (0.0, "Any", true, ""),
                    (500.0, "500 MB", false, "500"),
                    (1024.0, "1 GB", true, "1"),
                    (2560.0, "2.5 GB", true, "2.5"),
                    (5120.0, "5 GB", true, "5"),
                ];
                menu = menu
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(4.0))
                            .child(choice_pill(
                                "col-flt-sz-ge",
                                "≥ At least",
                                !self.filter.size_lt,
                                cx.listener(|this, _, _, cx| {
                                    this.filter.size_lt = false;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "col-flt-sz-lt",
                                "< Smaller than",
                                self.filter.size_lt,
                                cx.listener(|this, _, _, cx| {
                                    this.filter.size_lt = true;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }),
                            )),
                    )
                    .children(presets.into_iter().enumerate().map(
                        |(i, (mb, lbl, is_gb, txt))| {
                            let on = (self.filter.size_min_mb - mb).abs() < 0.01;
                            dropdown_menu_item(SharedString::from(format!("col-flt-sz-{i}")), on)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.filter.size_min_mb = mb;
                                    this.filter.size_unit_gb = is_gb;
                                    this.filter.size_input_text = txt.to_string();
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }))
                                .child(lbl)
                                .when(on, |d| {
                                    d.child(lucide_icon(
                                        IconName::Check,
                                        11.0,
                                        Palette::accent_text(),
                                    ))
                                })
                        },
                    ));
            }
            ColFilterColumn::Bitrate => {
                let presets: [(f64, &str, &str); 4] = [
                    (0.0, "Any", ""),
                    (10.0, "10 Mbps", "10"),
                    (20.0, "20 Mbps", "20"),
                    (40.0, "40 Mbps", "40"),
                ];
                menu = menu
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(4.0))
                            .child(choice_pill(
                                "col-flt-br-ge",
                                "≥ At least",
                                !self.filter.bitrate_lt,
                                cx.listener(|this, _, _, cx| {
                                    this.filter.bitrate_lt = false;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "col-flt-br-lt",
                                "< Below",
                                self.filter.bitrate_lt,
                                cx.listener(|this, _, _, cx| {
                                    this.filter.bitrate_lt = true;
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }),
                            )),
                    )
                    .children(presets.into_iter().enumerate().map(
                        |(i, (mbps, lbl, txt))| {
                            let on = (self.filter.bitrate_mbps - mbps).abs() < 0.01;
                            dropdown_menu_item(SharedString::from(format!("col-flt-br-{i}")), on)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.filter.bitrate_mbps = mbps;
                                    this.filter.bitrate_input_text = txt.to_string();
                                    this.persist_ui_filters();
                                    this.rebuild_filtered_cache();
                                    cx.notify();
                                }))
                                .child(lbl)
                                .when(on, |d| {
                                    d.child(lucide_icon(
                                        IconName::Check,
                                        11.0,
                                        Palette::accent_text(),
                                    ))
                                })
                        },
                    ));
            }
            ColFilterColumn::Status => {
                let (st_listed, st_sel, st_ready, st_done, st_attn, st_fail) =
                    self.filter.cached_status_counts;
                let items = [
                    ("all", "All", self.filter.cached_active_count),
                    ("listed", "Ready", st_listed),
                    ("selected", "Selected", st_sel),
                    ("ready", "In Queue", st_ready),
                    ("completed", "Completed", st_done),
                    ("needs_attention", "Needs Attention", st_attn),
                    ("failed", "Failed / Interrupted", st_fail),
                ];
                menu = menu.children(items.into_iter().map(|(k, lbl, cnt)| {
                    let on = self.filter.status_filter == k;
                    dropdown_menu_item(SharedString::from(format!("col-flt-st-{k}")), on)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.filter.status_filter = k;
                            this.persist_ui_filters();
                            this.rebuild_filtered_cache();
                            cx.notify();
                        }))
                        .child(lbl)
                        .child(
                            div()
                                .text_color(Palette::muted())
                                .child(format_compact_count(cnt)),
                        )
                }));
            }
        }

        menu.enter("ms-column-filter-menu", Motion::Menu).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::prune_selection_to_visible;
    use std::collections::HashSet;

    #[test]
    fn prune_selection_removes_filtered_out_items_and_keeps_visible() {
        let mut selected: HashSet<String> = ["a", "b", "c"].into_iter().map(String::from).collect();
        let mut anchor = Some("b".to_string());
        let visible: HashSet<&str> = ["b", "d"].into_iter().collect();

        assert!(prune_selection_to_visible(&mut selected, &mut anchor, &visible));
        assert_eq!(selected.len(), 1);
        assert!(selected.contains("b"));
        assert_eq!(anchor.as_deref(), Some("b"));
    }

    #[test]
    fn prune_selection_clears_anchor_when_anchor_is_filtered_out() {
        let mut selected: HashSet<String> = ["a", "b"].into_iter().map(String::from).collect();
        let mut anchor = Some("a".to_string());
        let visible: HashSet<&str> = ["b"].into_iter().collect();

        assert!(prune_selection_to_visible(&mut selected, &mut anchor, &visible));
        assert_eq!(selected.len(), 1);
        assert!(selected.contains("b"));
        assert_eq!(anchor, None);
    }

    #[test]
    fn prune_selection_returns_false_when_all_selected_remain_visible() {
        let mut selected: HashSet<String> = ["a", "b"].into_iter().map(String::from).collect();
        let mut anchor = Some("a".to_string());
        let visible: HashSet<&str> = ["a", "b", "c"].into_iter().collect();

        assert!(!prune_selection_to_visible(&mut selected, &mut anchor, &visible));
        assert_eq!(selected.len(), 2);
        assert_eq!(anchor.as_deref(), Some("a"));
    }

    #[test]
    fn pruned_items_stay_deselected_when_filters_are_later_cleared() {
        let mut selected: HashSet<String> = ["a", "b"].into_iter().map(String::from).collect();
        let mut anchor = Some("a".to_string());
        let filtered_visible: HashSet<&str> = ["b"].into_iter().collect();
        assert!(prune_selection_to_visible(&mut selected, &mut anchor, &filtered_visible));

        let unfiltered_visible: HashSet<&str> = ["a", "b", "c"].into_iter().collect();
        assert!(!prune_selection_to_visible(&mut selected, &mut anchor, &unfiltered_visible));
        assert!(!selected.contains("a"));
        assert!(selected.contains("b"));
    }

    #[test]
    fn video_list_dedup_keeps_one_row_per_source_preferring_active_and_queued() {
        use super::dedupe_video_list_row_indices;
        use crate::db::JobRowSummary;
        use crate::models::JobStatus;

        let make_row = |id: &str, src: &str, status: JobStatus, pos: i64| JobRowSummary {
            id: id.to_string(),
            queue_id: "q1".to_string(),
            position: pos,
            source_path: src.to_string(),
            source_rel_path: src.to_string(),
            status,
            is_queued: status != JobStatus::Listed,
            is_replaced: false,
            needs_probe: false,
            input_bytes: 1000,
            output_bytes: None,
            video_codec: "H264".to_string(),
            video_width: Some(1920),
            video_height: Some(1080),
            duration_secs: Some(10.0),
            bitrate_bps: Some(1_000_000),
            created_at: pos,
        };

        let rows = vec![
            make_row("listed-a", "/v/a.mp4", JobStatus::Listed, 0),
            make_row("enc-a", "/v/a.mp4", JobStatus::Encoding, 1),
            make_row("comp-b", "/v/b.mp4", JobStatus::Completed, 2),
            make_row("ready-b", "/v/b.mp4", JobStatus::Ready, 3),
            make_row("unique-c", "/v/c.mp4", JobStatus::Listed, 4),
        ];

        let kept = dedupe_video_list_row_indices(&rows);
        let ids: Vec<&str> = kept.iter().map(|&ix| rows[ix].id.as_str()).collect();
        assert_eq!(ids, vec!["enc-a", "ready-b", "unique-c"]);
    }
}
