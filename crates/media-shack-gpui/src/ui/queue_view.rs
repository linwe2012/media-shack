use super::app_shell::{format_bytes_pub, format_duration_pub, MediaShackApp, SidebarTab};
use crate::models::{
    CleanupOutcome, ContainerFormat, JobProgressEvent, JobRecord, JobStatus, PresetFamily,
    ProcessPriority, QueueTab, SpeedSample, VideoCodec,
};
use crate::ui::components::{dropdown_menu_surface, lucide_icon};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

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
        }
    }
}

pub(super) fn is_queued_job_record(j: &JobRecord) -> bool {
    match j.status {
        JobStatus::Queued
        | JobStatus::Probing
        | JobStatus::Ready
        | JobStatus::Encoding
        | JobStatus::Verifying
        | JobStatus::Publishing
        | JobStatus::Completed
        | JobStatus::BelowSavingsTarget
        | JobStatus::Failed
        | JobStatus::Interrupted => true,
        JobStatus::Canceled => j.status_reason.as_deref() != Some("Not selected"),
        JobStatus::NeedsAttention => {
            j.staged_path.is_some()
                || matches!(
                    j.error_stage.as_deref(),
                    Some("encoding" | "verifying" | "publishing" | "confirm_replace")
                )
        }
        JobStatus::Listed => false,
    }
}

fn is_publish_recoverable(j: &JobRecord) -> bool {
    if j.status == JobStatus::Canceled {
        return false;
    }
    j.staged_path.is_some()
        || matches!(
            j.error_stage.as_deref(),
            Some("publishing" | "confirm_replace")
        )
}

fn is_noticeably_larger_job(j: &JobRecord, live_prog: Option<&JobProgressEvent>) -> bool {
    if j.status == JobStatus::BelowSavingsTarget {
        return true;
    }
    let known_out = known_output_bytes(j);
    if known_out > 0 && j.input_bytes > 0 && (known_out as f64) > (j.input_bytes as f64) * 1.05 {
        return true;
    }
    live_prog
        .and_then(|p| p.est_final_ratio)
        .is_some_and(|r| r > 0.0 && r < 0.95)
}

#[derive(Debug, Clone)]
struct SavedPresetChoice {
    id: String,
    kind: &'static str, // "preset" | "profile"
    name: String,
    summary: String,
}

fn recipe_label(recipe: &crate::models::EncodeRecipe) -> String {
    let container = container_label(recipe.container);
    let preset = recipe
        .preset_name
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    if recipe.family == PresetFamily::Remux {
        format!("Remux · {container}")
    } else {
        let mut label = format!(
            "{} CRF {} · {:?} · {} · {container}",
            codec_label(recipe.codec),
            recipe.crf,
            recipe.variant,
            recipe.effort,
        );
        if let Some(mh) = recipe.max_height.filter(|&v| v > 0) {
            label.push_str(&format!(" · ≤{mh}p"));
        }
        if let Some(name) = preset {
            label.push_str(&format!(" · {name}"));
        }
        label
    }
}

fn collect_saved_preset_retry_options(
    meta: Option<&crate::backend::UiMetaSnapshot>,
    current_recipe: &crate::models::EncodeRecipe,
) -> Vec<SavedPresetChoice> {
    let Some(meta) = meta else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in &meta.named_presets {
        if &p.recipe == current_recipe {
            continue;
        }
        out.push(SavedPresetChoice {
            id: p.id.clone(),
            kind: "preset",
            name: p.name.clone(),
            summary: recipe_label(&p.recipe),
        });
    }
    for prof in &meta.profiles {
        if &prof.recipe == current_recipe {
            continue;
        }
        out.push(SavedPresetChoice {
            id: prof.id.clone(),
            kind: "profile",
            name: prof.name.clone(),
            summary: recipe_label(&prof.recipe),
        });
    }
    out
}

fn known_output_bytes(j: &JobRecord) -> u64 {
    j.output_bytes.or(j.staged_bytes).unwrap_or(0)
}

fn error_group_key(j: &JobRecord) -> String {
    let stage = j.error_stage.as_deref().unwrap_or(j.status.as_str());
    let msg = j.error_message.as_deref().unwrap_or("").trim();
    format!("{stage}::{msg}")
}

fn job_file_name(j: &JobRecord) -> &str {
    let p = if !j.source_rel_path.is_empty() {
        j.source_rel_path.as_str()
    } else {
        j.source_path.as_str()
    };
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

fn dest_file_name(j: &JobRecord) -> &str {
    j.destination_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&j.destination_path)
}

fn fmt_ratio(inp: u64, out: u64) -> String {
    if out == 0 || inp == 0 {
        return "—".to_string();
    }
    let ratio = inp as f64 / out as f64;
    let pct = ((1.0 - (out as f64 / inp as f64)) * 100.0).round() as i64;
    let delta = if pct >= 0 {
        format!("{pct}% smaller")
    } else {
        format!("+{}% larger", -pct)
    };
    format!("{ratio:.2}:1 · {delta}")
}

fn fmt_dur(secs: f64) -> String {
    format_duration_pub(Some(secs))
}

fn fmt_encode_time(secs: Option<f64>) -> String {
    match secs {
        Some(s) if s.is_finite() && s >= 0.0 => {
            if s < 60.0 {
                format!("{s:.1}s")
            } else {
                fmt_dur(s)
            }
        }
        _ => String::new(),
    }
}

fn codec_label(c: VideoCodec) -> &'static str {
    match c {
        VideoCodec::Hevc => "HEVC",
        VideoCodec::Av1 => "AV1",
    }
}

fn container_label(c: ContainerFormat) -> &'static str {
    match c {
        ContainerFormat::Mp4 => "MP4",
        ContainerFormat::Mkv => "MKV",
    }
}

fn recipe_summary(j: &JobRecord) -> String {
    let base = recipe_label(&j.recipe);
    if j.recipe.tolerant_decode {
        format!("{base} · Tolerant")
    } else {
        base
    }
}

fn media_summary(j: &JobRecord) -> String {
    let v = j.probe.as_ref().and_then(|p| {
        p.streams
            .iter()
            .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
    });
    let codec = v
        .map(|s| s.codec_name.to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "VIDEO".to_string());
    let res = match (v.and_then(|s| s.width), v.and_then(|s| s.height)) {
        (Some(w), Some(h)) if w > 0 && h > 0 => format!("{w}×{h}"),
        _ => "—".to_string(),
    };
    let dur = j
        .probe
        .as_ref()
        .and_then(|p| p.format.duration_secs)
        .filter(|d| *d > 0.0)
        .map(fmt_dur)
        .unwrap_or_else(|| "—".to_string());
    format!("{codec} · {res} · {dur}")
}

fn status_label_str(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Listed => "Listed",
        JobStatus::Queued => "Queued",
        JobStatus::Probing => "Probing",
        JobStatus::Ready => "Ready",
        JobStatus::Encoding => "Encoding",
        JobStatus::Verifying => "Verifying",
        JobStatus::Publishing => "Publishing",
        JobStatus::Completed => "Done",
        JobStatus::BelowSavingsTarget => "Below Target",
        JobStatus::NeedsAttention => "Needs Attention",
        JobStatus::Failed => "Failed",
        JobStatus::Canceled => "Canceled",
        JobStatus::Interrupted => "Interrupted",
    }
}

fn priority_label(p: ProcessPriority) -> &'static str {
    match p {
        ProcessPriority::Background => "Low CPU (Background)",
        ProcessPriority::BelowNormal => "Quiet CPU (Below Normal)",
        ProcessPriority::Normal => "Normal CPU (Full Speed)",
    }
}

fn priority_short_label(p: ProcessPriority) -> &'static str {
    match p {
        ProcessPriority::Background => "Low CPU",
        ProcessPriority::BelowNormal => "Quiet CPU",
        ProcessPriority::Normal => "Normal CPU",
    }
}

fn parse_filter_key(s: &str) -> &'static str {
    match s {
        "active" => "active",
        "completed" => "completed",
        "actionable" | "undecided" | "multi_codec" => "actionable",
        "failed" => "failed",
        _ => "all",
    }
}

fn parse_actionable_subfilter_key(s: &str) -> &'static str {
    match s {
        "multi_codec" => "multi_codec",
        _ => "undecided",
    }
}

fn sort_queue_for_execution(jobs: &mut [JobRecord]) {
    jobs.sort_by(|a, b| {
        a.position
            .cmp(&b.position)
            .then_with(|| a.created_at.cmp(&b.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn group_queue_jobs_by_source(jobs: Vec<JobRecord>) -> Vec<(String, Vec<JobRecord>)> {
    let mut groups: Vec<(String, Vec<JobRecord>)> = Vec::new();
    let mut group_positions: HashMap<String, usize> = HashMap::new();
    for job in jobs {
        let source = job.source_path.trim();
        let key = if source.is_empty() {
            format!("__job:{}", job.id)
        } else {
            source.to_string()
        };
        let index = if let Some(index) = group_positions.get(&key).copied() {
            index
        } else {
            let index = groups.len();
            groups.push((key.clone(), Vec::new()));
            group_positions.insert(key, index);
            index
        };
        groups[index].1.push(job);
    }
    groups
}

#[derive(Debug, Clone)]
struct SourceGroupSummary {
    best_job_id: Option<String>,
    best_ratio_label: Option<String>,
    best_output_size: Option<String>,
    best_recipe_label: Option<String>,
    best_bitrate_diff: Option<(String, String, bool)>,
    best_is_larger: bool,
    completed_count: usize,
    done_count: usize,
    active_count: usize,
    queued_count: usize,
    stopped_count: usize,
    failed_count: usize,
    selectable_ids: Vec<String>,
    all_checked: bool,
    some_checked: bool,
}

fn fmt_bitrate_mbps(mbps: f64) -> String {
    if mbps >= 10.0 {
        format!("{mbps:.1} Mbps")
    } else if mbps >= 1.0 {
        format!("{mbps:.2} Mbps")
    } else {
        format!("{:.0} kbps", mbps * 1000.0)
    }
}

fn job_input_bitrate_mbps(job: &JobRecord) -> Option<f64> {
    if let Some(br) = job.probe.as_ref().and_then(|p| p.format.bit_rate) {
        if br > 0 {
            return Some(br as f64 / 1_000_000.0);
        }
    }
    if let Some(dur) = job.probe.as_ref().and_then(|p| p.format.duration_secs) {
        if dur > 0.0 && job.input_bytes > 0 {
            return Some((job.input_bytes as f64 * 8.0) / (dur * 1_000_000.0));
        }
    }
    None
}

fn compute_bitrate_diff_parts(
    job: &JobRecord,
    row_prog: Option<&JobProgressEvent>,
) -> (String, String, Rgba, bool) {
    let in_mbps = job_input_bitrate_mbps(job);
    let dur = job
        .probe
        .as_ref()
        .and_then(|p| p.format.duration_secs)
        .filter(|d| *d > 0.0);
    let known_out = known_output_bytes(job);

    let format_pair = |in_b: f64, out_b: f64, live: bool| -> (String, String, bool) {
        let diff = out_b - in_b;
        let pct = ((diff / in_b) * 100.0).round() as i64;
        let is_larger = diff > 0.005;
        let sign = if is_larger {
            "+"
        } else if diff < -0.005 {
            "−"
        } else {
            ""
        };
        let pct_sign = if pct > 0 {
            "+"
        } else if pct < 0 {
            "−"
        } else {
            ""
        };
        let prefix = if live { "~" } else { "" };
        let main = format!(
            "{prefix}{sign}{} ({pct_sign}{}%)",
            fmt_bitrate_mbps(diff.abs()),
            pct.abs()
        );
        let detail = format!("{} → {}", fmt_bitrate_mbps(in_b), fmt_bitrate_mbps(out_b));
        (main, detail, is_larger)
    };

    if job.status == JobStatus::Completed && known_out > 0 {
        if let (Some(in_b), Some(d)) = (in_mbps, dur) {
            let out_b = (known_out as f64 * 8.0) / (d * 1_000_000.0);
            let (main, detail, is_larger) = format_pair(in_b, out_b, false);
            let col = if is_larger { Palette::warn() } else { Palette::ok() };
            return (main, detail, col, is_larger);
        }
    } else if let Some(p) = row_prog {
        if let Some(in_b) = in_mbps {
            let est_out_b = p
                .est_final_ratio
                .filter(|r| *r > 0.0 && r.is_finite())
                .map(|r| in_b / r)
                .or_else(|| {
                    (p.out_time_secs >= 2.0 && p.bytes_written > 0)
                        .then(|| (p.bytes_written as f64 * 8.0) / (p.out_time_secs * 1_000_000.0))
                });
            if let Some(out_b) = est_out_b {
                let (main, detail, is_larger) = format_pair(in_b, out_b, true);
                let col = if is_larger {
                    Palette::warn()
                } else {
                    Palette::accent_text()
                };
                return (main, detail, col, is_larger);
            }
            return (
                "Estimating…".to_string(),
                format!("In {}", fmt_bitrate_mbps(in_b)),
                Palette::accent_text(),
                false,
            );
        }
    } else if known_out > 0 {
        if let (Some(in_b), Some(d)) = (in_mbps, dur) {
            let out_b = (known_out as f64 * 8.0) / (d * 1_000_000.0);
            let (main, detail, is_larger) = format_pair(in_b, out_b, false);
            return (main, detail, Palette::warn(), is_larger);
        }
    }

    let detail = in_mbps
        .map(|b| format!("In {}", fmt_bitrate_mbps(b)))
        .unwrap_or_default();
    ("—".to_string(), detail, Palette::muted(), false)
}

fn summarize_source_group(
    jobs: &[JobRecord],
    checked_ids: &HashSet<String>,
) -> SourceGroupSummary {
    let mut best_job: Option<&JobRecord> = None;
    let mut best_out_bytes = u64::MAX;
    let mut completed_count = 0usize;
    let mut done_count = 0usize;
    let mut active_count = 0usize;
    let mut queued_count = 0usize;
    let mut stopped_count = 0usize;
    let mut failed_count = 0usize;
    let mut selectable_ids = Vec::new();

    for job in jobs {
        let is_busy = matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        if !is_busy {
            selectable_ids.push(job.id.clone());
        }
        match job.status {
            JobStatus::Completed => {
                done_count += 1;
                if !job.destination_path.is_empty() && !job.source_path.starts_with("mock://") {
                    completed_count += 1;
                }
                let out_b = known_output_bytes(job);
                if out_b > 0 && job.input_bytes > 0 && out_b < best_out_bytes {
                    best_out_bytes = out_b;
                    best_job = Some(job);
                }
            }
            JobStatus::Probing
            | JobStatus::Encoding
            | JobStatus::Verifying
            | JobStatus::Publishing => {
                active_count += 1;
            }
            JobStatus::Queued | JobStatus::Ready => {
                queued_count += 1;
            }
            JobStatus::Failed => {
                failed_count += 1;
            }
            _ => {
                stopped_count += 1;
            }
        }
    }

    let checked_selectable = selectable_ids
        .iter()
        .filter(|id| checked_ids.contains(id.as_str()))
        .count();
    let all_checked = !selectable_ids.is_empty() && checked_selectable == selectable_ids.len();
    let some_checked = checked_selectable > 0 && checked_selectable < selectable_ids.len();

    let (
        best_job_id,
        best_ratio_label,
        best_output_size,
        best_recipe_label,
        best_bitrate_diff,
        best_is_larger,
    ) = if let Some(best) = best_job {
        let ratio = best.input_bytes as f64 / best_out_bytes as f64;
        let pct = ((1.0 - (best_out_bytes as f64 / best.input_bytes as f64)) * 100.0).round()
            as i64;
        let pct_txt = if pct >= 0 {
            format!("−{pct}%")
        } else {
            format!("+{}%", -pct)
        };
        let (br_main, br_sub, _, br_larger) = compute_bitrate_diff_parts(best, None);
        let br_diff = (br_main != "—").then_some((br_main, br_sub, br_larger));
        (
            Some(best.id.clone()),
            Some(format!("{ratio:.2}:1 · {pct_txt}")),
            Some(format_bytes_pub(best_out_bytes)),
            Some(recipe_summary(best)),
            br_diff,
            best_out_bytes > best.input_bytes,
        )
    } else {
        (None, None, None, None, None, false)
    };

    SourceGroupSummary {
        best_job_id,
        best_ratio_label,
        best_output_size,
        best_recipe_label,
        best_bitrate_diff,
        best_is_larger,
        completed_count,
        done_count,
        active_count,
        queued_count,
        stopped_count,
        failed_count,
        selectable_ids,
        all_checked,
        some_checked,
    }
}

impl MediaShackApp {
    pub(super) fn active_queue_page_filter(&self) -> &'static str {
        let qid = self.active_queue_id();
        self.queue_ui
            .filter_by_tab
            .get(&qid)
            .copied()
            .unwrap_or("all")
    }

    pub(super) fn set_active_queue_page_filter(&mut self, filter: &'static str) {
        let qid = self.active_queue_id();
        if !qid.is_empty() {
            self.queue_ui.filter_by_tab.insert(qid, filter);
            self.persist_queue_page_prefs();
        }
    }

    pub(super) fn active_actionable_subfilter(&self) -> &'static str {
        let qid = self.active_queue_id();
        self.queue_ui
            .actionable_subfilter_by_tab
            .get(&qid)
            .copied()
            .unwrap_or("undecided")
    }

    pub(super) fn set_active_actionable_subfilter(&mut self, subfilter: &'static str) {
        let qid = self.active_queue_id();
        if !qid.is_empty() {
            self.queue_ui
                .actionable_subfilter_by_tab
                .insert(qid, parse_actionable_subfilter_key(subfilter));
            self.persist_queue_page_prefs();
        }
    }

    pub(super) fn load_persisted_queue_page_prefs(&mut self) {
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
    }

    pub(super) fn persist_queue_page_prefs(&self) {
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
        if let Ok(cols_json) = serde_json::to_value(self.queue_ui.col_widths) {
            let _ = self
                .backend
                .save_ui_filters("gpui_queue_cols_v4", cols_json);
        }
        if let Ok(vis_json) = serde_json::to_value(self.queue_ui.visible_cols) {
            let _ = self
                .backend
                .save_ui_filters("gpui_queue_visible_cols_v1", vis_json);
        }
    }

    pub(super) fn sync_live_speed_history_from_meta(&mut self) {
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

    pub(super) fn record_live_speed_point(&mut self, ev: &JobProgressEvent) {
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

    pub(super) fn ensure_queue_jobs_loaded(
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
        self.queue_ui.loading_queue_id = Some(qid.clone());
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let qid_bg = qid.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend.load_tab_queued_jobs(&qid_bg) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.queue_ui.loading_queue_id.as_deref() == Some(qid.as_str()) {
                    app.queue_ui.loading_queue_id = None;
                }
                if let Ok(jobs) = res {
                    app.queue_ui
                        .queued_jobs_cache
                        .insert(qid.clone(), Arc::new(jobs));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn reload_active_queue_data(&mut self, cx: &mut Context<Self>) {
        let qid = self.active_queue_id();
        self.reload_meta_only(cx);
        if !qid.is_empty() {
            self.ensure_tab_rows_loaded(&qid, true, cx);
            self.ensure_queue_jobs_loaded(&qid, true, cx);
        }
    }

    pub(super) fn render_queue_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let qid = active_tab
            .as_ref()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        let group_by_filename = self
            .queue_ui
            .group_by_filename_by_tab
            .get(&qid)
            .copied()
            .unwrap_or(false);
        let tab_is_paused = active_tab.as_ref().map(|t| t.is_paused).unwrap_or(false);
        let tab_priority = active_tab
            .as_ref()
            .map(|t| t.priority)
            .unwrap_or(ProcessPriority::Background);
        let cur_parallel = self
            .meta
            .as_ref()
            .map(|m| m.parallel_encode_limit.clamp(1, 8))
            .unwrap_or(1);

        let all_queued: Vec<JobRecord> = self
            .queue_ui
            .queued_jobs_cache
            .get(&qid)
            .map(|jobs| {
                let mut v: Vec<JobRecord> = jobs
                    .iter()
                    .filter(|j| is_queued_job_record(j))
                    .cloned()
                    .collect();
                sort_queue_for_execution(&mut v);
                v
            })
            .unwrap_or_default();

        let mut same_source_counts: HashMap<String, usize> = HashMap::new();
        let mut replaced_by_source: HashMap<String, (String, usize)> = HashMap::new();
        for (idx, j) in all_queued.iter().enumerate() {
            let sp = j.source_path.trim();
            if !sp.is_empty() {
                *same_source_counts.entry(sp.to_string()).or_insert(0) += 1;
                if j.status == JobStatus::Completed
                    && (j.cleanup_outcome == CleanupOutcome::Trashed
                        || j.output_mode == crate::models::OutputMode::ReplaceOriginal
                        || j.destination_path == j.source_path)
                {
                    replaced_by_source
                        .entry(sp.to_string())
                        .or_insert_with(|| (j.id.clone(), idx + 1));
                }
            }
        }
        let active_same_video: Option<String> = self
            .queue_ui
            .same_video_filter_by_tab
            .get(&qid)
            .filter(|sp| same_source_counts.contains_key(sp.as_str()))
            .cloned();
        let scoped_queued: Vec<JobRecord> = if let Some(ref sp) = active_same_video {
            all_queued
                .iter()
                .filter(|j| j.source_path.trim() == sp.as_str())
                .cloned()
                .collect()
        } else {
            all_queued.clone()
        };
        let same_video_chip: Option<(String, usize)> = active_same_video.as_ref().and_then(|_| {
            scoped_queued
                .first()
                .map(|j| (job_file_name(j).to_string(), scoped_queued.len()))
        });

        let active_list: Vec<&JobRecord> = scoped_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Ready
                        | JobStatus::Queued
                        | JobStatus::Probing
                        | JobStatus::Encoding
                        | JobStatus::Verifying
                        | JobStatus::Publishing
                )
            })
            .collect();
        let completed_list: Vec<&JobRecord> = scoped_queued
            .iter()
            .filter(|j| j.status == JobStatus::Completed)
            .collect();
        let replaced_source_paths: std::collections::HashSet<&str> = all_queued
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
        let undecided_list: Vec<&JobRecord> = scoped_queued
            .iter()
            .filter(|j| {
                let sp = j.source_path.trim();
                if !sp.is_empty() && replaced_source_paths.contains(sp) {
                    return false;
                }
                (j.status == JobStatus::Completed
                    && j.cleanup_outcome != CleanupOutcome::Trashed
                    && !j.destination_path.is_empty()
                    && j.destination_path != j.source_path)
                    || (j.status == JobStatus::NeedsAttention
                        && j.error_stage.as_deref() == Some("confirm_replace"))
            })
            .collect();
        let failed_list: Vec<&JobRecord> = scoped_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::BelowSavingsTarget
                        | JobStatus::NeedsAttention
                        | JobStatus::Canceled
                )
            })
            .collect();

        let mut multi_codec_order: Vec<String> = Vec::new();
        let mut multi_codec_map: HashMap<String, Vec<JobRecord>> = HashMap::new();
        for j in &scoped_queued {
            let sp = j.source_path.trim();
            if sp.is_empty() {
                continue;
            }
            let key = sp.to_string();
            if !multi_codec_map.contains_key(&key) {
                multi_codec_order.push(key.clone());
            }
            multi_codec_map.entry(key).or_default().push(j.clone());
        }
        let all_multi_codec_groups: Vec<(String, Vec<JobRecord>, bool)> = multi_codec_order
            .into_iter()
            .filter_map(|sp| {
                let jobs = multi_codec_map.remove(&sp)?;
                if jobs.len() >= 2 {
                    let decided = replaced_source_paths.contains(sp.as_str());
                    Some((sp, jobs, decided))
                } else {
                    None
                }
            })
            .collect();
        let all_multi_codec_count = all_multi_codec_groups.len();
        let include_decided = self.queue_ui.multi_codec_include_decided;
        let visible_multi_codec_groups: Vec<(String, Vec<JobRecord>, bool)> = if include_decided {
            all_multi_codec_groups
        } else {
            all_multi_codec_groups
                .into_iter()
                .filter(|(_, _, decided)| !*decided)
                .collect()
        };
        let multi_codec_cnt = visible_multi_codec_groups.len();

        let active_filter = self.active_queue_page_filter();
        let actionable_subfilter = self.active_actionable_subfilter();
        let is_actionable_view = active_filter == "actionable";
        let is_multi_codec_view = is_actionable_view && actionable_subfilter == "multi_codec";
        let visible_jobs: Vec<JobRecord> = match active_filter {
            "active" => active_list.iter().map(|j| (*j).clone()).collect(),
            "completed" => completed_list.iter().map(|j| (*j).clone()).collect(),
            "actionable" => {
                if is_multi_codec_view {
                    Vec::new()
                } else {
                    undecided_list.iter().map(|j| (*j).clone()).collect()
                }
            }
            "failed" => failed_list.iter().map(|j| (*j).clone()).collect(),
            _ => scoped_queued.clone(),
        };

        let is_busy_status = |s: JobStatus| {
            matches!(
                s,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            )
        };

        let selectable_visible_ids: Vec<String> = visible_jobs
            .iter()
            .filter(|j| !is_busy_status(j.status))
            .map(|j| j.id.clone())
            .collect();
        let checked_removable: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| !is_busy_status(j.status) && self.queue_checked_ids.contains(&j.id))
            .collect();
        let checked_retryable_ids: Vec<String> = checked_removable
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::Canceled
                        | JobStatus::NeedsAttention
                ) && !is_publish_recoverable(j)
            })
            .map(|j| j.id.clone())
            .collect();
        let checked_requeueable_ids: Vec<String> = checked_removable
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Completed
                        | JobStatus::BelowSavingsTarget
                        | JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::Canceled
                        | JobStatus::NeedsAttention
                )
            })
            .map(|j| j.id.clone())
            .collect();
        let checked_recoverable_ids: Vec<String> = checked_removable
            .iter()
            .filter(|j| is_publish_recoverable(j))
            .map(|j| j.id.clone())
            .collect();
        let all_recoverable_ids: Vec<String> = all_queued
            .iter()
            .filter(|j| is_publish_recoverable(j))
            .map(|j| j.id.clone())
            .collect();
        let checked_err_keys: HashSet<String> = checked_removable
            .iter()
            .filter(|j| j.error_message.is_some())
            .map(|j| error_group_key(j))
            .collect();
        let same_issue_expandable_ids: Vec<String> = if checked_err_keys.is_empty() {
            Vec::new()
        } else {
            all_queued
                .iter()
                .filter(|j| {
                    j.error_message.is_some()
                        && checked_err_keys.contains(&error_group_key(j))
                        && !self.queue_checked_ids.contains(&j.id)
                        && !is_busy_status(j.status)
                })
                .map(|j| j.id.clone())
                .collect()
        };

        let retryable_all_ids: Vec<String> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::Canceled
                        | JobStatus::NeedsAttention
                ) && !is_publish_recoverable(j)
            })
            .map(|j| j.id.clone())
            .collect();
        let finished_all_ids: Vec<String> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Completed | JobStatus::BelowSavingsTarget | JobStatus::Canceled
                )
            })
            .map(|j| j.id.clone())
            .collect();

        let mut running_now_jobs: Vec<JobRecord> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                )
            })
            .cloned()
            .collect();
        running_now_jobs.sort_by(|a, b| {
            let oa = self
                .encode_run_order
                .get(&a.id)
                .copied()
                .unwrap_or(u64::MAX);
            let ob = self
                .encode_run_order
                .get(&b.id)
                .copied()
                .unwrap_or(u64::MAX);
            oa.cmp(&ob)
                .then_with(|| a.position.cmp(&b.position))
                .then_with(|| a.id.cmp(&b.id))
        });

        let active_prog: Option<JobProgressEvent> = self
            .active_progress
            .as_ref()
            .filter(|p| p.queue_id == qid)
            .cloned();

        let all_vis_checked = !selectable_visible_ids.is_empty()
            && selectable_visible_ids
                .iter()
                .all(|id| self.queue_checked_ids.contains(id));
        let some_vis_checked = !all_vis_checked
            && selectable_visible_ids
                .iter()
                .any(|id| self.queue_checked_ids.contains(id));

        let waiting_ids: Vec<String> = all_queued
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued))
            .map(|j| j.id.clone())
            .collect();
        let waiting_pos_map: HashMap<String, (usize, usize)> = waiting_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.clone(), (i, waiting_ids.len())))
            .collect();

        let mut error_group_counts: HashMap<String, usize> = HashMap::new();
        for j in &all_queued {
            if is_publish_recoverable(j) {
                *error_group_counts.entry(error_group_key(j)).or_insert(0) += 1;
            }
        }

        let active_cnt = active_list.len();
        let completed_cnt = completed_list.len();
        let undecided_cnt = undecided_list.len();
        let failed_cnt = failed_list.len();
        let total_queued = all_queued.len();
        let scoped_total = scoped_queued.len();
        let visible_count = visible_jobs.len();

        let filter_pills: [(&'static str, &'static str, usize, bool); 5] = [
            ("all", "All", scoped_total, false),
            ("active", "Active", active_cnt, false),
            ("completed", "Done", completed_cnt, false),
            ("actionable", "Actionable", undecided_cnt, false),
            ("failed", "Stopped", failed_cnt, failed_cnt > 0),
        ];
        let actionable_sub_pills: [(&'static str, &'static str, usize); 2] = [
            ("undecided", "Undecided", undecided_cnt),
            ("multi_codec", "Multiple Codec", multi_codec_cnt),
        ];

        let qid_restart_sel = qid.clone();

        let checked_removable_ids: Vec<String> =
            checked_removable.iter().map(|j| j.id.clone()).collect();

        let cols = self.queue_ui.col_widths;
        let vis = self.queue_ui.visible_cols;
        let is_resizing = self.queue_ui.resizing_col.is_some();

        div()
            .id("queue-page-root")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(6.0))
            .when(is_resizing, |el| {
                el.on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if let Some((col_key, start_x, start_w)) = this.queue_ui.resizing_col {
                        let dx = f32::from(ev.position.x) - start_x;
                        let next = (start_w + dx).round();
                        match col_key {
                            "rank" => this.queue_ui.col_widths.rank = next.clamp(28.0, 100.0),
                            "video" => this.queue_ui.col_widths.video = next.clamp(120.0, 700.0),
                            "recipe" => this.queue_ui.col_widths.recipe = next.clamp(96.0, 420.0),
                            "source" => this.queue_ui.col_widths.source = next.clamp(56.0, 180.0),
                            "compression" => {
                                this.queue_ui.col_widths.compression = next.clamp(112.0, 380.0)
                            }
                            "bitrate" => {
                                this.queue_ui.col_widths.bitrate = next.clamp(104.0, 320.0)
                            }
                            "status" => this.queue_ui.col_widths.status = next.clamp(96.0, 280.0),
                            "actions" => {
                                this.queue_ui.col_widths.actions = next.clamp(150.0, 440.0)
                            }
                            _ => {}
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.queue_ui.resizing_col.take().is_some() {
                            this.persist_queue_page_prefs();
                            cx.notify();
                        }
                    }),
                )
            })
            // 1. Compact Single-Row Queue Toolbar (Filter Tabs + Parallel/CPU Priority + Resolve/Retry + Menu)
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
                            .gap(px(4.0))
                            .children(filter_pills.into_iter().map(|(key, lbl, cnt, warn_cnt)| {
                                let on = active_filter == key;
                                div()
                                    .id(SharedString::from(format!("qp-flt-{key}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .bg(if on {
                                        Palette::surface_elevated()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .when(!on, |d| d.hover(|s| s.bg(Palette::hover_bg())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_active_queue_page_filter(key);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .font_weight(if on {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if on {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .child(lbl),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(if warn_cnt {
                                                Palette::warn()
                                            } else {
                                                Palette::muted()
                                            })
                                            .child(format!("{cnt}")),
                                    )
                            }))

                            .when_some(same_video_chip, |el, (vid_name, vid_cnt)| {
                                let qid_clear = qid.clone();
                                el.child(
                                    div()
                                        .id("qp-clear-same-video-chip")
                                        .ml(px(4.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(26.0))
                                        .max_w(px(260.0))
                                        .px(px(8.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .border_1()
                                        .border_color(Palette::accent_border())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.queue_ui.same_video_filter_by_tab.remove(&qid_clear);
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::Layers,
                                            11.0,
                                            Palette::accent_text(),
                                        ))
                                        .child(div().truncate().child(vid_name))
                                        .child(div().flex_shrink_0().child(format!("({vid_cnt})")))
                                        .child(div().flex_shrink_0().opacity(0.8).child("×")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(!is_multi_codec_view, |el| {
                                el.child(
                                    div()
                                        .id("qp-group-by-filename")
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(30.0))
                                        .px(px(9.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .bg(if group_by_filename {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface_elevated()
                                        })
                                        .border_1()
                                        .border_color(if group_by_filename {
                                            Palette::accent_border()
                                        } else {
                                            Palette::border()
                                        })
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .text_xs()
                                        .font_weight(if group_by_filename {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if group_by_filename {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let qid = this.active_queue_id();
                                            let enabled = this
                                                .queue_ui
                                                .group_by_filename_by_tab
                                                .get(&qid)
                                                .copied()
                                                .unwrap_or(false);
                                            this.queue_ui
                                                .group_by_filename_by_tab
                                                .insert(qid, !enabled);
                                            this.persist_queue_page_prefs();
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::Layers,
                                            12.5,
                                            if group_by_filename {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            },
                                        ))
                                        .child("Group by filename"),
                                )
                            })
                            .child(self.render_queue_columns_picker(cx))
                            .child(self.render_queue_perf_dropdown(cur_parallel, tab_priority, cx))
                            .when(
                                checked_recoverable_ids.is_empty() && all_recoverable_ids.len() > 1,
                                |el| {
                                    let ids = all_recoverable_ids.clone();
                                    let cnt = ids.len();
                                    el.child(
                                        div()
                                            .id("qp-resolve-all-btn")
                                            .flex()
                                            .items_center()
                                            .h(px(30.0))
                                            .px(px(11.0))
                                            .rounded(px(8.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .border_1()
                                            .border_color(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_batch_resolve_modal(ids.clone(), cx);
                                            }))
                                            .child(format!("Resolve All ({cnt})…")),
                                    )
                                },
                            )
                            .when(!retryable_all_ids.is_empty(), |el| {
                                let ids = retryable_all_ids.clone();
                                let cnt = ids.len();
                                el.child(
                                    div()
                                        .id("qp-retry-all-btn")
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(30.0))
                                        .px(px(11.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent())
                                        .border_1()
                                        .border_color(Palette::accent())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_fg())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            match this.backend.retry_jobs(&ids) {
                                                Ok(n) => {
                                                    this.set_status(format!(
                                                        "Retried {n} failed job(s)."
                                                    ));
                                                    this.reload_active_queue_data(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::RotateCcw,
                                            12.5,
                                            Palette::accent_fg(),
                                        ))
                                        .child(format!("Retry Failed ({cnt})")),
                                )
                            })
                            .child(self.render_queue_more_menu(finished_all_ids, cx)),
                    ),
            )

            // 1b. Actionable Sub-Filter Bar (Undecided vs. Multiple Codec + Include Decided toggle)
            .when(is_actionable_view, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(2.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .p(px(2.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface())
                                .border_1()
                                .border_color(Palette::border())
                                .children(actionable_sub_pills.into_iter().map(|(sub_key, sub_lbl, sub_cnt)| {
                                    let on = actionable_subfilter == sub_key;
                                    div()
                                        .id(SharedString::from(format!("qp-act-sub-{sub_key}")))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(24.0))
                                        .px(px(9.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if on {
                                            Palette::accent_soft()
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .when(!on, |d| d.hover(|s| s.bg(Palette::hover_bg())))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_active_actionable_subfilter(sub_key);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .font_weight(if on {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if on {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .child(sub_lbl),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(if on {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .child(format!("{sub_cnt}")),
                                        )
                                })),
                        )
                        .when(is_multi_codec_view, |bar| {
                            bar.child(
                                div()
                                    .id("qp-mc-include-decided")
                                    .pl(px(10.0))
                                    .border_l_1()
                                    .border_color(Palette::border())
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.queue_ui.multi_codec_include_decided =
                                            !this.queue_ui.multi_codec_include_decided;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w(px(30.0))
                                            .h(px(17.0))
                                            .p(px(2.0))
                                            .rounded(px(999.0))
                                            .bg(if include_decided {
                                                Palette::accent()
                                            } else {
                                                Palette::surface_elevated()
                                            })
                                            .border_1()
                                            .border_color(if include_decided {
                                                Palette::accent()
                                            } else {
                                                Palette::border()
                                            })
                                            .flex()
                                            .items_center()
                                            .when(include_decided, |d| d.justify_end())
                                            .when(!include_decided, |d| d.justify_start())
                                            .child(
                                                div()
                                                    .w(px(11.0))
                                                    .h(px(11.0))
                                                    .rounded(px(999.0))
                                                    .bg(gpui::rgb(0xFFFFFF)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(Palette::muted())
                                            .child("Include decided"),
                                    ),
                            )
                        }),
                )
            })
            // Page Body (Live Telemetry + Selection Bar + Fixed-Header Queue Table)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(px(6.0))
                    .pb(px(6.0))

            // 4. Compact One-Liner Live Telemetry + Expandable Details/Charts
            .when(!running_now_jobs.is_empty(), |el| {
                el.child(self.render_live_telemetry_card(
                    &running_now_jobs,
                    active_prog.as_ref(),
                    &all_queued,
                    cx,
                ))
            })
            // 5. Batch Selection Bar
            .when(!checked_removable_ids.is_empty(), |el| {
                let sel_cnt = checked_removable_ids.len();
                let same_err_ids = same_issue_expandable_ids.clone();
                let recov_ids = checked_recoverable_ids.clone();
                let retry_ids = checked_retryable_ids.clone();
                let restart_ids = checked_requeueable_ids.clone();
                let remove_ids = checked_removable_ids.clone();
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(10.0))
                        .bg(Palette::accent_soft())
                        .border_1()
                        .border_color(Palette::accent_border())
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::accent_text())
                                .child(format!("{sel_cnt} selected")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.0))
                                .when(!same_err_ids.is_empty(), |d| {
                                    let cnt = same_err_ids.len();
                                    d.child(
                                        div()
                                            .id("qp-sel-same-err-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                for id in &same_err_ids {
                                                    this.queue_checked_ids.insert(id.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(format!("Select +{cnt} Same Error")),
                                    )
                                })
                                .when(!recov_ids.is_empty(), |d| {
                                    let cnt = recov_ids.len();
                                    d.child(
                                        div()
                                            .id("qp-batch-resolve-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_batch_resolve_modal(
                                                    recov_ids.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(format!("Batch Resolve ({cnt})…")),
                                    )
                                })
                                .when(!retry_ids.is_empty(), |d| {
                                    let cnt = retry_ids.len();
                                    d.child(
                                        div()
                                            .id("qp-retry-sel-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                match this.backend.retry_jobs(&retry_ids) {
                                                    Ok(n) => {
                                                        for id in &retry_ids {
                                                            this.queue_checked_ids.remove(id);
                                                        }
                                                        this.set_status(format!(
                                                            "Retried {n} selected job(s)."
                                                        ));
                                                        this.reload_active_queue_data(cx);
                                                    }
                                                    Err(e) => this.set_error(e),
                                                }
                                                cx.notify();
                                            }))
                                            .child(format!("Retry Failed ({cnt})")),
                                    )
                                })
                                .when(!restart_ids.is_empty(), |d| {
                                    let cnt = restart_ids.len();
                                    let qid_r = qid_restart_sel.clone();
                                    d.child(
                                        div()
                                            .id("qp-restart-sel-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !qid_r.is_empty() {
                                                    for id in &restart_ids {
                                                        this.queue_checked_ids.remove(id);
                                                    }
                                                    this.run_enqueue_with_consent(
                                                        &qid_r,
                                                        &restart_ids,
                                                        None,
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(format!("Restart ({cnt})")),
                                    )
                                })
                                .child(
                                    div()
                                        .id("qp-remove-sel-btn")
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .text_xs()
                                        .text_color(Palette::danger())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            match this.backend.dequeue_jobs(&remove_ids) {
                                                Ok(n) => {
                                                    for id in &remove_ids {
                                                        this.queue_checked_ids.remove(id);
                                                    }
                                                    this.set_status(format!(
                                                        "Removed {n} item(s) from Queue (still in Video List)."
                                                    ));
                                                    this.reload_active_queue_data(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }))
                                        .child(format!("Remove {sel_cnt} from Queue")),
                                )
                                .child(
                                    div()
                                        .id("qp-clear-sel-btn")
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.queue_checked_ids.clear();
                                            this.queue_checked_anchor = None;
                                            cx.notify();
                                        }))
                                        .child("Clear"),
                                ),
                        ),
                )
            })
            // 6. Multiple Codec Grouped View, Empty State, or Queue Table
            .child(if is_multi_codec_view {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id("qp-page-vscroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.queue_ui.scroll_handle)
                            .pb(px(10.0))
                            .child(self.render_multi_codec_groups(
                                &visible_multi_codec_groups,
                                all_multi_codec_count,
                                include_decided,
                                cx,
                            )),
                    )
                    .child(
                        Scrollbar::new(&self.queue_ui.scroll_handle)
                            .axis(ScrollbarAxis::Vertical),
                    )
                    .into_any_element()
            } else if visible_count == 0 {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .p(px(24.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child(if total_queued == 0 {
                                "This tab's Queue is empty"
                            } else {
                                "No queued items match this filter"
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child(if total_queued == 0 {
                                "Select videos in this tab's Video List and click \"Start\" — they enter here and begin processing right away."
                            } else {
                                "Switch filter pills above to inspect other queued items."
                            }),
                    )
                    .when(total_queued == 0, |d| {
                        d.child(
                            div()
                                .id("qp-empty-back-btn")
                                .mt(px(4.0))
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::accent())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::accent_fg())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.queue_view_active = false;
                                    cx.notify();
                                }))
                                .child("Browse Videos in This Tab"),
                        )
                    })
                    .into_any_element()
            } else {
                let sel_vis_arc = Arc::new(selectable_visible_ids.clone());
                let all_queued_arc = Arc::new(all_queued.clone());
                let waiting_ids_arc = Arc::new(waiting_ids);
                let table_min_w = cols.min_table_width(vis);
                let scheduler_rank_by_id: HashMap<&str, usize> = all_queued
                    .iter()
                    .enumerate()
                    .map(|(index, job)| (job.id.as_str(), index + 1))
                    .collect();
                let mut table_rows: Vec<AnyElement> = Vec::new();
                if group_by_filename {
                    for (group_idx, (source_key, jobs)) in
                        group_queue_jobs_by_source(visible_jobs).into_iter().enumerate()
                    {
                        if jobs.len() >= 2 {
                            table_rows.push(
                                self.render_grouped_source_block(
                                    group_idx,
                                    &qid,
                                    source_key,
                                    jobs,
                                    tab_is_paused,
                                    cols,
                                    vis,
                                    &scheduler_rank_by_id,
                                    &replaced_by_source,
                                    &sel_vis_arc,
                                    &waiting_ids_arc,
                                    &waiting_pos_map,
                                    cx,
                                )
                                .into_any_element(),
                            );
                        } else if let Some(job) = jobs.into_iter().next() {
                            let row_i = scheduler_rank_by_id
                                .get(job.id.as_str())
                                .copied()
                                .unwrap_or(1)
                                .saturating_sub(1);
                            let src_key = job.source_path.trim();
                            let same_src_cnt = same_source_counts
                                .get(src_key)
                                .copied()
                                .unwrap_or(1);
                            let same_src_active = active_same_video
                                .as_deref()
                                .is_some_and(|sp| !src_key.is_empty() && sp == src_key);
                            let replaced_sibling = replaced_by_source
                                .get(src_key)
                                .filter(|(rid, _)| rid != &job.id)
                                .cloned();
                            table_rows.push(
                                self.render_queue_row(
                                    row_i,
                                    job,
                                    tab_is_paused,
                                    cols,
                                    vis,
                                    same_src_cnt,
                                    same_src_active,
                                    replaced_sibling,
                                    &sel_vis_arc,
                                    &all_queued_arc,
                                    &waiting_ids_arc,
                                    &waiting_pos_map,
                                    &error_group_counts,
                                    cx,
                                )
                                .into_any_element(),
                            );
                        }
                    }
                } else {
                    for job in visible_jobs {
                        let row_i = scheduler_rank_by_id
                            .get(job.id.as_str())
                            .copied()
                            .unwrap_or(1)
                            .saturating_sub(1);
                        let src_key = job.source_path.trim();
                        let same_src_cnt = same_source_counts
                            .get(src_key)
                            .copied()
                            .unwrap_or(1);
                        let same_src_active = active_same_video
                            .as_deref()
                            .is_some_and(|sp| !src_key.is_empty() && sp == src_key);
                        let replaced_sibling = replaced_by_source
                            .get(src_key)
                            .filter(|(rid, _)| rid != &job.id)
                            .cloned();
                        table_rows.push(
                            self.render_queue_row(
                                row_i,
                                job,
                                tab_is_paused,
                                cols,
                                vis,
                                same_src_cnt,
                                same_src_active,
                                replaced_sibling,
                                &sel_vis_arc,
                                &all_queued_arc,
                                &waiting_ids_arc,
                                &waiting_pos_map,
                                &error_group_counts,
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                }
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    // Horizontally scrollable wrapper so Fixed Header + Rows stay aligned and Actions is never clipped
                    .child(
                        div()
                            .id("qp-table-hscroll")
                            .flex()
                            .flex_row()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .w_full()
                            .overflow_x_scroll()
                            .track_scroll(&self.queue_ui.h_scroll_handle)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_shrink_0()
                                    .min_w(px(table_min_w))
                                    .w_full()
                                    .h_full()
                                    .min_h_0()
                                    // Fixed Resizable Table Header
                                    .child(self.render_queue_table_header(
                                        cols,
                                        vis,
                                        selectable_visible_ids,
                                        all_vis_checked,
                                        some_vis_checked,
                                        cx,
                                    ))
                                    // Vertically Scrollable Rows (header stays fixed above)
                                    .child(
                                        div()
                                            .id("qp-page-vscroll")
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_h_0()
                                            .w_full()
                                            .overflow_y_scroll()
                                            .track_scroll(&self.queue_ui.scroll_handle)
                                            .pb(px(10.0))
                                            .children(table_rows),
                                    ),
                            ),
                    )
                    .child(
                        Scrollbar::new(&self.queue_ui.h_scroll_handle)
                            .axis(ScrollbarAxis::Horizontal),
                    )
                    .child(
                        Scrollbar::new(&self.queue_ui.scroll_handle)
                            .axis(ScrollbarAxis::Vertical),
                    )
                    .into_any_element()
            }),
            )
    }

    fn render_queue_columns_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.queue_ui.cols_menu_open;
        let vis = self.queue_ui.visible_cols;
        let col_items: [(&'static str, &'static str, bool); 6] = [
            ("rank", "Row #", vis.rank),
            ("recipe", "Target Recipe", vis.recipe),
            ("source", "Source", vis.source),
            ("compression", "Compression & Output", vis.compression),
            ("bitrate", "Bitrate Δ", vis.bitrate),
            ("status", "Status", vis.status),
        ];
        div()
            .relative()
            .child(
                div()
                    .id("qp-cols-btn")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(30.0))
                    .px(px(7.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if open {
                        Palette::accent_soft()
                    } else {
                        Palette::surface_elevated()
                    })
                    .border_1()
                    .border_color(if open {
                        Palette::accent_border()
                    } else {
                        Palette::border()
                    })
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_ui.cols_menu_open = !this.queue_ui.cols_menu_open;
                        this.queue_ui.priority_menu_open = false;
                        this.queue_ui.more_menu_open = false;
                        this.queue_ui.open_menu_job_id = None;
                        cx.notify();
                    }))
                    .child(lucide_icon(
                        IconName::Columns2,
                        13.0,
                        if open {
                            Palette::accent_text()
                        } else {
                            Palette::text()
                        },
                    ))
                    .child(lucide_icon(
                        if open {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        },
                        10.5,
                        Palette::muted(),
                    )),
            )
            .when(open, |el| {
                el.child(
                    deferred(
                        dropdown_menu_surface(210.0)
                            .absolute()
                            .top(px(34.0))
                            .right_0()
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pt(px(2.0))
                                    .pb(px(3.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("QUEUE COLUMNS"),
                            )
                            .children(col_items.into_iter().map(|(key, lbl, checked)| {
                                div()
                                    .id(SharedString::from(format!("qp-col-vis-{key}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        match key {
                                            "rank" => {
                                                this.queue_ui.visible_cols.rank =
                                                    !this.queue_ui.visible_cols.rank
                                            }
                                            "recipe" => {
                                                this.queue_ui.visible_cols.recipe =
                                                    !this.queue_ui.visible_cols.recipe
                                            }
                                            "source" => {
                                                this.queue_ui.visible_cols.source =
                                                    !this.queue_ui.visible_cols.source
                                            }
                                            "compression" => {
                                                this.queue_ui.visible_cols.compression =
                                                    !this.queue_ui.visible_cols.compression
                                            }
                                            "bitrate" => {
                                                this.queue_ui.visible_cols.bitrate =
                                                    !this.queue_ui.visible_cols.bitrate
                                            }
                                            "status" => {
                                                this.queue_ui.visible_cols.status =
                                                    !this.queue_ui.visible_cols.status
                                            }
                                            _ => {}
                                        }
                                        this.persist_queue_page_prefs();
                                        cx.notify();
                                    }))
                                    .child(lbl)
                                    .child(
                                        div()
                                            .w(px(14.0))
                                            .h(px(14.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(4.0))
                                            .border_1()
                                            .border_color(if checked {
                                                Palette::accent()
                                            } else {
                                                Palette::border_strong()
                                            })
                                            .bg(if checked {
                                                Palette::accent()
                                            } else {
                                                Palette::surface()
                                            })
                                            .when(checked, |d| {
                                                d.child(lucide_icon(
                                                    IconName::Check,
                                                    10.0,
                                                    Palette::accent_fg(),
                                                ))
                                            }),
                                    )
                            }))
                            .child(div().my(px(3.0)).h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .id("qp-reset-col-widths-btn")
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .hover(|s| {
                                        s.bg(Palette::hover_bg()).text_color(Palette::text())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.queue_ui.col_widths = QueuePageColWidths::default();
                                        this.queue_ui.cols_menu_open = false;
                                        this.persist_queue_page_prefs();
                                        cx.notify();
                                    }))
                                    .child("Reset Column Widths"),
                            ),
                    )
                    .with_priority(2),
                )
            })
    }

    fn render_queue_perf_dropdown(
        &self,
        cur_parallel: usize,
        current: ProcessPriority,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = self.queue_ui.priority_menu_open;
        let opts = [
            ProcessPriority::Background,
            ProcessPriority::BelowNormal,
            ProcessPriority::Normal,
        ];
        let mut parallel_opts: Vec<usize> = vec![1, 2, 3, 4, 6, 8];
        if !parallel_opts.contains(&cur_parallel) {
            parallel_opts.push(cur_parallel);
            parallel_opts.sort_unstable();
        }
        let trigger_parallel_label = format!("{cur_parallel} parallel");
        div()
            .relative()
            .child(
                div()
                    .id("qp-perf-btn")
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .h(px(30.0))
                    .px(px(9.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if open {
                        Palette::accent_soft()
                    } else {
                        Palette::surface_elevated()
                    })
                    .border_1()
                    .border_color(if open {
                        Palette::accent_border()
                    } else {
                        Palette::border()
                    })
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_ui.priority_menu_open = !this.queue_ui.priority_menu_open;
                        this.queue_ui.cols_menu_open = false;
                        this.queue_ui.more_menu_open = false;
                        this.queue_ui.open_menu_job_id = None;
                        cx.notify();
                    }))
                    .child(lucide_icon(
                        IconName::SlidersHorizontal,
                        12.5,
                        if open {
                            Palette::accent_text()
                        } else {
                            Palette::muted()
                        },
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if open {
                                Palette::accent_text()
                            } else {
                                Palette::text()
                            })
                            .child(trigger_parallel_label),
                    )
                    .child(div().text_color(Palette::muted()).opacity(0.6).child("·"))
                    .child(
                        div()
                            .text_color(if open {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .child(priority_short_label(current)),
                    )
                    .child(lucide_icon(
                        if open {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        },
                        11.0,
                        Palette::muted(),
                    )),
            )
            .when(open, |el| {
                el.child(
                    deferred(
                        dropdown_menu_surface(236.0)
                            .absolute()
                            .top(px(34.0))
                            .right_0()
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pt(px(2.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("PARALLEL ENCODES"),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pb(px(3.0))
                                    .text_size(px(10.5))
                                    .text_color(Palette::muted())
                                    .opacity(0.85)
                                    .child("Each encode uses multiple CPU cores"),
                            )
                            .children(parallel_opts.into_iter().map(|count| {
                                let active = count == cur_parallel;
                                let lbl = if count == 1 {
                                    "1 parallel (Default)".to_string()
                                } else {
                                    format!("{count} in parallel")
                                };
                                div()
                                    .id(SharedString::from(format!("qp-par-opt-{count}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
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
                                        this.queue_ui.priority_menu_open = false;
                                        if count == cur_parallel {
                                            cx.notify();
                                            return;
                                        }
                                        if this.backend.set_parallel_encode_limit(count).is_ok() {
                                            let msg = format!("Parallel encodes set to {count}.");
                                            this.set_status(msg);
                                            this.reload_meta_only(cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(lbl)
                                    .when(active, |b| {
                                        b.child(lucide_icon(
                                            IconName::Check,
                                            11.0,
                                            Palette::accent_text(),
                                        ))
                                    })
                            }))
                            .child(div().my(px(3.0)).h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pt(px(2.0))
                                    .pb(px(2.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("CPU PRIORITY"),
                            )
                            .children(opts.into_iter().map(|prio| {
                                let active = prio == current;
                                let lbl = priority_label(prio);
                                div()
                                    .id(SharedString::from(format!("qp-prio-{lbl}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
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
                                        this.queue_ui.priority_menu_open = false;
                                        if let Some(mut tab) = this.active_tab().cloned() {
                                            tab.priority = prio;
                                            match this.backend.update_queue_tab(&tab) {
                                                Ok(_) => {
                                                    this.set_status(format!(
                                                        "Queue CPU priority set to {lbl}."
                                                    ));
                                                    this.reload_meta_only(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child(lbl)
                                    .when(active, |b| {
                                        b.child(lucide_icon(
                                            IconName::Check,
                                            11.0,
                                            Palette::accent_text(),
                                        ))
                                    })
                            })),
                    )
                    .with_priority(2),
                )
            })
    }

    fn render_queue_more_menu(
        &self,
        finished_all_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = self.queue_ui.more_menu_open;
        let cnt = finished_all_ids.len();
        let bar_color = if open {
            Palette::accent_text()
        } else {
            Palette::text()
        };
        div()
            .relative()
            .child(
                div()
                    .id("qp-more-btn")
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .w(px(30.0))
                    .h(px(30.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if open {
                        Palette::accent_soft()
                    } else {
                        Palette::surface_elevated()
                    })
                    .border_1()
                    .border_color(if open {
                        Palette::accent_border()
                    } else {
                        Palette::border()
                    })
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_ui.more_menu_open = !this.queue_ui.more_menu_open;
                        this.queue_ui.cols_menu_open = false;
                        this.queue_ui.priority_menu_open = false;
                        this.queue_ui.open_menu_job_id = None;
                        cx.notify();
                    }))
                    .child(div().w(px(13.0)).h(px(1.5)).rounded_full().bg(bar_color))
                    .child(div().w(px(13.0)).h(px(1.5)).rounded_full().bg(bar_color))
                    .child(div().w(px(13.0)).h(px(1.5)).rounded_full().bg(bar_color)),
            )
            .when(open, |el| {
                el.child(
                    deferred(
                        dropdown_menu_surface(184.0)
                            .absolute()
                            .top(px(34.0))
                            .right_0()
                            .child(
                                div()
                                    .id("qp-clear-finished-btn")
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .text_xs()
                                    .text_color(if cnt > 0 {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(cnt == 0, |d| d.opacity(0.45))
                                    .when(cnt > 0, |d| {
                                        let ids = finished_all_ids.clone();
                                        d.cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                            this.queue_ui.more_menu_open = false;
                                            match this.backend.dequeue_jobs(&ids) {
                                                Ok(n) => {
                                                    for id in &ids {
                                                        this.queue_checked_ids.remove(id);
                                                    }
                                                    this.set_status(format!(
                                                        "Cleared {n} finished item(s) from Queue."
                                                    ));
                                                    this.reload_active_queue_data(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }))
                                    })
                                    .child(format!("Clear Finished ({cnt})")),
                            ),
                    )
                    .with_priority(2),
                )
            })
    }

    #[allow(dead_code)]
    fn render_dual_progress_card(
        &self,
        tab: Option<&QueueTab>,
        all_queued: &[JobRecord],
        prog: Option<&JobProgressEvent>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let done_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Completed | JobStatus::BelowSavingsTarget
                )
            })
            .collect();
        let completed_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| j.status == JobStatus::Completed)
            .collect();
        let waiting_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Queued | JobStatus::Ready | JobStatus::Probing
                )
            })
            .collect();
        let failed_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| j.status == JobStatus::Failed)
            .collect();
        let warn_jobs: Vec<&JobRecord> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Interrupted | JobStatus::NeedsAttention | JobStatus::Canceled
                )
            })
            .collect();

        let active_job = prog
            .and_then(|p| all_queued.iter().find(|j| j.id == p.job_id))
            .or_else(|| {
                all_queued.iter().find(|j| {
                    matches!(
                        j.status,
                        JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                    )
                })
            });
        let live_prog = active_job.and_then(|aj| prog.filter(|p| p.job_id == aj.id));

        let (cur_pct, cur_title, cur_stat, cur_bar_color) = if let Some(aj) = active_job {
            if matches!(aj.status, JobStatus::Verifying | JobStatus::Publishing) {
                (
                    99.0f64,
                    format!("{} ({})", job_file_name(aj), status_label_str(aj.status)),
                    "99%".to_string(),
                    Palette::accent(),
                )
            } else {
                let dur = live_prog
                    .and_then(|p| p.duration_secs)
                    .or_else(|| aj.probe.as_ref().and_then(|pr| pr.format.duration_secs))
                    .unwrap_or(0.0);
                let out_t = live_prog.map(|p| p.out_time_secs).unwrap_or(0.0);
                let pct = if dur > 0.0 {
                    ((out_t / dur) * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                let mut parts = vec![format!("{pct:.1}%")];
                if let Some(sp) = live_prog.and_then(|p| p.speed) {
                    parts.push(format!("{sp:.2}x"));
                }
                if let Some(eta) = live_prog.and_then(|p| p.eta_secs) {
                    parts.push(format!("ETA {}", fmt_dur(eta)));
                }
                (
                    pct,
                    job_file_name(aj).to_string(),
                    parts.join(" · "),
                    Palette::accent(),
                )
            }
        } else if let Some(first_w) = waiting_jobs.first() {
            let prefix = if tab.is_some_and(|t| t.is_paused) {
                "Paused · Next"
            } else {
                "Next"
            };
            (
                0.0,
                format!("{prefix}: {}", job_file_name(first_w)),
                "Waiting".to_string(),
                Palette::accent(),
            )
        } else if !failed_jobs.is_empty() {
            let title = if !warn_jobs.is_empty() {
                format!(
                    "Finished ({} failed, {} need review)",
                    failed_jobs.len(),
                    warn_jobs.len()
                )
            } else {
                format!("Finished ({} failed)", failed_jobs.len())
            };
            (100.0, title, "Failed".to_string(), Palette::danger())
        } else if !warn_jobs.is_empty() {
            (
                100.0,
                format!("Finished ({} need review)", warn_jobs.len()),
                "Review".to_string(),
                Palette::warn(),
            )
        } else {
            (
                100.0,
                "All queued videos finished".to_string(),
                "100%".to_string(),
                Palette::ok(),
            )
        };

        let total_bytes: u64 = all_queued.iter().map(|j| j.input_bytes).sum();
        let done_bytes: u64 = done_jobs.iter().map(|j| j.input_bytes).sum();
        let err_bytes: u64 = failed_jobs.iter().map(|j| j.input_bytes).sum();
        let warn_bytes: u64 = warn_jobs.iter().map(|j| j.input_bytes).sum();
        let active_frac_bytes: f64 = active_job
            .map(|aj| (aj.input_bytes as f64) * (cur_pct / 100.0))
            .unwrap_or(0.0);

        let total_len = all_queued.len().max(1) as f64;
        let tot_ok_pct = if total_bytes > 0 {
            ((done_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0)
        } else {
            ((done_jobs.len() as f64 / total_len) * 100.0).clamp(0.0, 100.0)
        };
        let tot_active_pct = if total_bytes > 0 {
            ((active_frac_bytes / total_bytes as f64) * 100.0)
                .clamp(0.0, (100.0 - tot_ok_pct).max(0.0))
        } else {
            0.0
        };
        let tot_err_pct = if total_bytes > 0 {
            ((err_bytes as f64 / total_bytes as f64) * 100.0)
                .clamp(0.0, (100.0 - tot_ok_pct - tot_active_pct).max(0.0))
        } else {
            ((failed_jobs.len() as f64 / total_len) * 100.0)
                .clamp(0.0, (100.0 - tot_ok_pct).max(0.0))
        };
        let tot_warn_pct = if total_bytes > 0 {
            ((warn_bytes as f64 / total_bytes as f64) * 100.0).clamp(
                0.0,
                (100.0 - tot_ok_pct - tot_active_pct - tot_err_pct).max(0.0),
            )
        } else {
            ((warn_jobs.len() as f64 / total_len) * 100.0)
                .clamp(0.0, (100.0 - tot_ok_pct - tot_err_pct).max(0.0))
        };
        let tot_pct = (tot_ok_pct + tot_active_pct).min(100.0);
        let tot_title = format!(
            "{} / {} videos · {} / {}",
            done_jobs.len(),
            all_queued.len(),
            format_bytes_pub(done_bytes.saturating_add(active_frac_bytes.round() as u64)),
            format_bytes_pub(total_bytes)
        );

        let mut summary_text = String::new();
        if !completed_jobs.is_empty() {
            let sum_in: u64 = completed_jobs.iter().map(|j| j.input_bytes).sum();
            let sum_out: u64 = completed_jobs
                .iter()
                .map(|j| j.output_bytes.unwrap_or(0))
                .sum();
            if sum_in > 0 && sum_out > 0 {
                let delta = sum_in as i128 - sum_out as i128;
                let pct_saved = ((delta as f64 / sum_in as f64) * 100.0).round() as i64;
                let delta_lbl = if delta >= 0 {
                    format!(
                        "{pct_saved}% smaller · {} saved",
                        format_bytes_pub(delta as u64)
                    )
                } else {
                    format!(
                        "+{}% larger · +{}",
                        -pct_saved,
                        format_bytes_pub((-delta) as u64)
                    )
                };
                let kept_count = completed_jobs
                    .iter()
                    .filter(|j| j.cleanup_outcome != CleanupOutcome::Trashed)
                    .count();
                summary_text = format!(
                    "{} → {} ({delta_lbl}) · {kept_count} kept",
                    format_bytes_pub(sum_in),
                    format_bytes_pub(sum_out)
                );
            }
        }

        let heading = if active_job.is_some() {
            "Encoding Queue Active"
        } else if !completed_jobs.is_empty() {
            "Queue Progress"
        } else {
            "Queue Ready"
        };
        let first_completed_dest = completed_jobs.first().map(|j| j.destination_path.clone());
        let has_completed = !completed_jobs.is_empty();
        let show_current_bar = active_job.is_none();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(12.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(heading),
                            )
                            .when(!summary_text.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(summary_text),
                                )
                            }),
                    )
                    .when(has_completed, |d| {
                        let dest_show = first_completed_dest.clone();
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when_some(dest_show, |b, path| {
                                    b.child(
                                        div()
                                            .id("qp-dual-show-out")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Err(e) = this.backend.reveal_output(&path) {
                                                    this.set_error(e);
                                                    cx.notify();
                                                }
                                            }))
                                            .child("Show Output"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("qp-dual-review-orig")
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_fg())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_batch_resolve_modal(Vec::new(), cx);
                                        }))
                                        .child("Manage Files…"),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(14.0))
                    .w_full()
                    .when(show_current_bar, |el| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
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
                                                .gap(px(4.0))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::text())
                                                        .flex_shrink_0()
                                                        .child("Current Video:"),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(Palette::text())
                                                        .truncate()
                                                        .child(cur_title),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::muted())
                                                .child(cur_stat),
                                        ),
                                )
                                .child(
                                    div()
                                        .h(px(6.0))
                                        .w_full()
                                        .rounded_full()
                                        .bg(Palette::canvas())
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative((cur_pct / 100.0) as f32))
                                                .rounded_full()
                                                .bg(cur_bar_color),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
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
                                            .gap(px(4.0))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .flex_shrink_0()
                                                    .child("Total Progress:"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(tot_title),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child(format!("{tot_pct:.1}%")),
                                    ),
                            )
                            .child({
                                let tot_segs: Vec<(f64, Rgba)> = [
                                    (tot_ok_pct, Palette::ok()),
                                    (tot_active_pct, Palette::accent()),
                                    (tot_err_pct, Palette::danger()),
                                    (tot_warn_pct, Palette::warn()),
                                ]
                                .into_iter()
                                .filter(|(pct, _)| *pct > 0.0)
                                .collect();
                                let seg_len = tot_segs.len();
                                div()
                                    .flex()
                                    .h(px(6.0))
                                    .w_full()
                                    .rounded_full()
                                    .bg(Palette::canvas())
                                    .overflow_hidden()
                                    .children(tot_segs.into_iter().enumerate().map(
                                        |(idx, (pct, col))| {
                                            div()
                                                .h_full()
                                                .w(relative((pct / 100.0) as f32))
                                                .bg(col)
                                                .when(idx == 0, |d| d.rounded_l_full())
                                                .when(idx + 1 == seg_len, |d| d.rounded_r_full())
                                        },
                                    ))
                            }),
                    ),
            )
    }

    fn render_live_telemetry_card(
        &self,
        running_jobs: &[JobRecord],
        prog: Option<&JobProgressEvent>,
        all_queued: &[JobRecord],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let job = self
            .queue_ui
            .telemetry_selected_job_id
            .as_deref()
            .and_then(|sel| running_jobs.iter().find(|j| j.id == sel))
            .unwrap_or(&running_jobs[0]);
        let p = self
            .active_progresses
            .get(&job.id)
            .or_else(|| prog.filter(|ev| ev.job_id == job.id));
        let dur = p
            .and_then(|ev| ev.duration_secs)
            .or_else(|| job.probe.as_ref().and_then(|pr| pr.format.duration_secs))
            .unwrap_or(0.0);
        let out_time = p.map(|ev| ev.out_time_secs).unwrap_or(0.0);
        let pct = if dur > 0.0 {
            ((out_time / dur) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let bytes_out = p.map(|ev| ev.bytes_written).unwrap_or(0);
        let ratio = p.and_then(|ev| ev.est_final_ratio).filter(|r| *r > 0.0);
        let est_size_pct = ratio.map(|r| 100.0 / r);
        let saved_pct = ratio.map(|r| ((1.0 - (1.0 / r)) * 100.0).round() as i64);
        let est_final_bytes = ratio
            .filter(|_| job.input_bytes > 0)
            .map(|r| (job.input_bytes as f64 / r).round() as u64);
        let out_mbps = if out_time > 0.5 && bytes_out > 0 {
            Some(((bytes_out as f64 * 8.0) / out_time) / 1_000_000.0)
        } else {
            None
        };

        let pts = &self.queue_ui.live_speed_history;
        let speeds: Vec<f64> = pts.iter().map(|s| s.speed).filter(|v| *v > 0.0).collect();
        let cur_speed = p
            .and_then(|ev| ev.speed)
            .filter(|s| *s > 0.0)
            .or_else(|| speeds.last().copied());
        let avg_speed = if !speeds.is_empty() {
            Some(speeds.iter().sum::<f64>() / speeds.len() as f64)
        } else {
            cur_speed
        };
        let peak_speed = speeds.iter().copied().reduce(f64::max).or(cur_speed);

        let ratio_is_larger = est_size_pct.is_some_and(|v| v > 100.0);
        let ratio_main = est_size_pct
            .map(|v| format!("{v:.1}%"))
            .unwrap_or_else(|| "Estimating…".to_string());
        let ratio_sub = if let Some(est_b) = est_final_bytes {
            let delta = saved_pct
                .map(|s| {
                    if s >= 0 {
                        format!("{s}% smaller")
                    } else {
                        format!("+{}% larger", -s)
                    }
                })
                .unwrap_or_default();
            let early = if dur > 0.0 && out_time / dur < 0.10 {
                " (early)"
            } else {
                ""
            };
            format!("{delta} · Est. {}{early}", format_bytes_pub(est_b))
        } else if out_time > 0.0 {
            "Waiting for ≥2s output data".to_string()
        } else {
            format!("Original: 100% ({})", format_bytes_pub(job.input_bytes))
        };

        let out_main = if bytes_out > 0 {
            format_bytes_pub(bytes_out)
        } else {
            "0 B".to_string()
        };
        let out_sub = match out_mbps {
            Some(m) => format!(
                "of {} · ~{m:.1} Mbps out",
                format_bytes_pub(job.input_bytes)
            ),
            None => format!("of {}", format_bytes_pub(job.input_bytes)),
        };

        let speed_main = cur_speed
            .map(|s| format!("{s:.2}x"))
            .unwrap_or_else(|| "—".to_string());
        let mut speed_sub_parts = Vec::new();
        if let Some(fps) = p.and_then(|ev| ev.fps).filter(|f| *f > 0.0) {
            speed_sub_parts.push(format!("{fps:.1} fps"));
        }
        if let Some(avg) = avg_speed {
            speed_sub_parts.push(format!("Avg {avg:.2}x"));
        }
        if let Some(pk) = peak_speed {
            speed_sub_parts.push(format!("Peak {pk:.2}x"));
        }
        let speed_sub = if speed_sub_parts.is_empty() {
            "Measuring speed…".to_string()
        } else {
            speed_sub_parts.join(" · ")
        };

        let prog_main = format!("{pct:.1}%");
        let prog_sub = format!(
            "{} / {} · ETA {}",
            fmt_dur(out_time),
            if dur > 0.0 {
                fmt_dur(dur)
            } else {
                "—".to_string()
            },
            p.and_then(|ev| ev.eta_secs)
                .map(fmt_dur)
                .unwrap_or_else(|| "—".to_string())
        );
        let elapsed_text = format!(
            "Elapsed {}",
            p.map(|ev| fmt_dur(ev.elapsed_secs))
                .unwrap_or_else(|| "—".to_string())
        );

        let details_expanded = self.queue_ui.telemetry_details_expanded;
        let expanded = self.queue_ui.telemetry_expanded;
        let metric = self.queue_ui.telemetry_metric;
        let extra_running = running_jobs.len().saturating_sub(1);
        let selected_job_id = job.id.clone();

        let mut one_line_parts: Vec<String> = vec![prog_main.clone()];
        if speed_main != "—" {
            one_line_parts.push(speed_main.clone());
        }
        if let Some(eta) = p.and_then(|ev| ev.eta_secs).filter(|&e| e > 0.0) {
            one_line_parts.push(format!("ETA {}", fmt_dur(eta)));
        }
        if ratio_main != "Estimating…" {
            one_line_parts.push(format!("Est. {ratio_main}"));
        }
        let one_line_stats = one_line_parts.join(" · ");

        let running_rows_data: Vec<(String, String, f64, String)> =
            if details_expanded && running_jobs.len() > 1 {
                running_jobs
                    .iter()
                    .map(|rj| {
                        let rp = self.active_progresses.get(&rj.id);
                        let r_dur = rp
                            .and_then(|ev| ev.duration_secs)
                            .or_else(|| rj.probe.as_ref().and_then(|pr| pr.format.duration_secs))
                            .unwrap_or(0.0);
                        let r_pct =
                            if matches!(rj.status, JobStatus::Verifying | JobStatus::Publishing) {
                                99.0
                            } else if r_dur > 0.0 {
                                rp.map(|ev| ((ev.out_time_secs / r_dur) * 100.0).clamp(0.0, 100.0))
                                    .unwrap_or(0.0)
                            } else {
                                0.0
                            };
                        let mut mparts = vec![format!("{r_pct:.1}%")];
                        if let Some(sp) = rp.and_then(|ev| ev.speed).filter(|&s| s > 0.0) {
                            mparts.push(format!("{sp:.2}x"));
                        }
                        if let Some(eta) = rp.and_then(|ev| ev.eta_secs).filter(|&e| e > 0.0) {
                            mparts.push(format!("ETA {}", fmt_dur(eta)));
                        }
                        (
                            rj.id.clone(),
                            job_file_name(rj).to_string(),
                            r_pct,
                            mparts.join(" · "),
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };

        div()
            .flex()
            .flex_col()
            .gap(if details_expanded { px(8.0) } else { px(0.0) })
            .px(px(10.0))
            .py(if details_expanded { px(10.0) } else { px(6.0) })
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::accent_border())
            // Compact One-Liner Header (always visible; click to expand/collapse details)
            .child(
                div()
                    .id("qp-tel-oneliner")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_ui.telemetry_details_expanded =
                            !this.queue_ui.telemetry_details_expanded;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(7.0))
                                    .py(px(1.5))
                                    .rounded_full()
                                    .bg(Palette::accent_soft())
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child(status_label_str(job.status)),
                            )
                            .child(
                                div()
                                    .max_w(px(220.0))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(job_file_name(job).to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(one_line_stats),
                            )
                            .when(extra_running > 0, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded_full()
                                        .bg(Palette::accent())
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xffffff))
                                        .child(format!("+{extra_running}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child(elapsed_text),
                            )
                            .child(
                                div()
                                    .id("qp-tel-toggle-details")
                                    .px(px(8.0))
                                    .py(px(2.5))
                                    .rounded(px(6.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .child(if details_expanded {
                                        "Hide ▴"
                                    } else {
                                        "Details ▾"
                                    }),
                            ),
                    ),
            )
            // Expandable Multi-Job Switcher (when 2+ concurrent encodes are running)
            .when(details_expanded && !running_rows_data.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .children(running_rows_data.into_iter().map(
                            |(rj_id, rj_name, rj_pct, rj_meta)| {
                                let is_sel = rj_id == selected_job_id;
                                let pick_id = rj_id.clone();
                                div()
                                    .id(SharedString::from(format!("qp-tel-pick-{rj_id}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .px(px(8.0))
                                    .py(px(4.5))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(if is_sel {
                                        Palette::accent_soft()
                                    } else {
                                        Palette::surface_elevated()
                                    })
                                    .border_1()
                                    .border_color(if is_sel {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    })
                                    .hover(|s| s.border_color(Palette::border_strong()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.queue_ui.telemetry_selected_job_id =
                                            Some(pick_id.clone());
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(rj_name),
                                    )
                                    .child(
                                        div()
                                            .w(px(72.0))
                                            .h(px(4.0))
                                            .rounded_full()
                                            .bg(Palette::canvas())
                                            .overflow_hidden()
                                            .flex_shrink_0()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(
                                                        (rj_pct / 100.0).clamp(0.03, 1.0) as f32
                                                    ))
                                                    .rounded_full()
                                                    .bg(Palette::accent()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .child(rj_meta),
                                    )
                            },
                        )),
                )
            })
            // 4 KPI Cards (shown only when Details expanded)
            .when(details_expanded, |el| {
                el.child(
                    div()
                        .flex()
                        .items_stretch()
                        .gap(px(8.0))
                        .when(running_jobs.len() <= 1, |d| {
                            d.pt(px(8.0)).border_t_1().border_color(Palette::border())
                        })
                        .child(
                            div()
                                .id("qp-tel-kpi-ratio")
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(if expanded && metric == TelemetryChartMetric::Ratio {
                                    Palette::accent_soft()
                                } else {
                                    Palette::surface_elevated()
                                })
                                .border_1()
                                .border_color(
                                    if expanded && metric == TelemetryChartMetric::Ratio {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.queue_ui.telemetry_expanded
                                        && this.queue_ui.telemetry_metric
                                            == TelemetryChartMetric::Ratio
                                    {
                                        this.queue_ui.telemetry_expanded = false;
                                    } else {
                                        this.queue_ui.telemetry_metric =
                                            TelemetryChartMetric::Ratio;
                                        this.queue_ui.telemetry_expanded = true;
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child("Est. Output Size"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if ratio_is_larger {
                                            Palette::warn()
                                        } else {
                                            Palette::text()
                                        })
                                        .child(ratio_main),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(if ratio_is_larger {
                                            Palette::warn()
                                        } else {
                                            Palette::muted()
                                        })
                                        .truncate()
                                        .child(ratio_sub),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child("Current Output Size"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Palette::text())
                                        .child(out_main),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(out_sub),
                                ),
                        )
                        .child(
                            div()
                                .id("qp-tel-kpi-speed")
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(if expanded && metric == TelemetryChartMetric::Speed {
                                    Palette::accent_soft()
                                } else {
                                    Palette::surface_elevated()
                                })
                                .border_1()
                                .border_color(
                                    if expanded && metric == TelemetryChartMetric::Speed {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.queue_ui.telemetry_expanded
                                        && this.queue_ui.telemetry_metric
                                            == TelemetryChartMetric::Speed
                                    {
                                        this.queue_ui.telemetry_expanded = false;
                                    } else {
                                        this.queue_ui.telemetry_metric =
                                            TelemetryChartMetric::Speed;
                                        this.queue_ui.telemetry_expanded = true;
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child("Encode Speed"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Palette::text())
                                        .child(speed_main),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(speed_sub),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child("Progress & ETA"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Palette::text())
                                        .child(prog_main),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(prog_sub),
                                ),
                        ),
                )
            })
            .when(details_expanded, |el| {
                el.child(
                    div().flex().justify_end().child(
                        div()
                            .id("qp-tel-toggle-chart")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .text_xs()
                            .text_color(Palette::text())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.queue_ui.telemetry_expanded =
                                    !this.queue_ui.telemetry_expanded;
                                cx.notify();
                            }))
                            .child(if expanded {
                                "Hide Chart ▴"
                            } else {
                                "Live Chart ▾"
                            }),
                    ),
                )
            })
            // Expandable Chart Panel (when Details + Live Chart expanded)
            .when(details_expanded && expanded, |el| {
                el.child(self.render_telemetry_chart_panel(
                    job,
                    metric,
                    ratio,
                    cur_speed,
                    est_size_pct,
                    all_queued,
                    cx,
                ))
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_telemetry_chart_panel(
        &self,
        active_job: &JobRecord,
        metric: TelemetryChartMetric,
        cur_ratio: Option<f64>,
        cur_speed: Option<f64>,
        cur_size_pct: Option<f64>,
        all_queued: &[JobRecord],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pts = self.queue_ui.live_speed_history.clone();
        let (title, legend) = match metric {
            TelemetryChartMetric::Speed => {
                let s_lbl = cur_speed
                    .map(|v| format!("Now {v:.2}x · 1.0x realtime ref"))
                    .unwrap_or_else(|| "1.0x realtime ref".to_string());
                ("Encode Speed Over Time", s_lbl)
            }
            TelemetryChartMetric::Ratio => {
                let vals: Vec<f64> = pts
                    .iter()
                    .filter_map(|p| p.est_final_ratio.filter(|r| *r > 0.0).map(|r| 100.0 / r))
                    .collect();
                let avg = if !vals.is_empty() {
                    Some(vals.iter().sum::<f64>() / vals.len() as f64)
                } else {
                    cur_size_pct
                };
                let min_v = vals.iter().copied().reduce(f64::min).or(cur_size_pct);
                let l = format!(
                    "Now {} · Avg {} · Min {}",
                    cur_size_pct
                        .map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".to_string()),
                    avg.map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".to_string()),
                    min_v
                        .map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".to_string())
                );
                ("Est. Output Size (% of Original) Over Time", l)
            }
            TelemetryChartMetric::Compare => {
                let l = format!(
                    "Speed {}  ·  Est. Size {}",
                    cur_speed
                        .map(|v| format!("{v:.2}x"))
                        .unwrap_or_else(|| "—".to_string()),
                    cur_size_pct
                        .map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".to_string())
                );
                ("Speed vs. Est. Output Size (%)", l)
            }
        };

        let metric_tabs = [
            (TelemetryChartMetric::Speed, "Speed"),
            (TelemetryChartMetric::Ratio, "Est. Size % + Files"),
            (TelemetryChartMetric::Compare, "Speed vs Size %"),
        ];

        // Prepare per-file compression distribution rows for Ratio tab
        let mut dist_rows: Vec<(String, f64, bool)> = Vec::new();
        if metric == TelemetryChartMetric::Ratio {
            for j in all_queued {
                if j.id == active_job.id {
                    if let Some(r) = cur_ratio.filter(|r| *r > 0.0) {
                        dist_rows.push((format!("{} (live)", job_file_name(j)), 100.0 / r, true));
                    }
                } else if j.status == JobStatus::Completed {
                    let out = known_output_bytes(j);
                    if out > 0 && j.input_bytes > 0 {
                        dist_rows.push((
                            job_file_name(j).to_string(),
                            (out as f64 / j.input_bytes as f64) * 100.0,
                            false,
                        ));
                    }
                }
            }
        }

        let series_a: Vec<(f64, f64)> = match metric {
            TelemetryChartMetric::Speed | TelemetryChartMetric::Compare => pts
                .iter()
                .filter(|p| p.speed > 0.0)
                .map(|p| (p.elapsed_secs, p.speed))
                .collect(),
            TelemetryChartMetric::Ratio => pts
                .iter()
                .filter_map(|p| {
                    p.est_final_ratio
                        .filter(|r| *r > 0.0)
                        .map(|r| (p.elapsed_secs, 100.0 / r))
                })
                .collect(),
        };
        let series_b: Vec<(f64, f64)> = if metric == TelemetryChartMetric::Compare {
            pts.iter()
                .filter_map(|p| {
                    p.est_final_ratio
                        .filter(|r| *r > 0.0)
                        .map(|r| (p.elapsed_secs, 100.0 / r))
                })
                .collect()
        } else {
            Vec::new()
        };

        let ref_val: Option<f64> = match metric {
            TelemetryChartMetric::Speed => Some(1.0),
            TelemetryChartMetric::Ratio => Some(100.0),
            TelemetryChartMetric::Compare => None,
        };
        let stroke_a = if metric == TelemetryChartMetric::Ratio {
            Palette::ok()
        } else {
            Palette::accent()
        };
        let stroke_b = Palette::ok();
        let grid_color = Palette::border();
        let ref_color = Palette::muted();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(9.0))
            .bg(Palette::surface_elevated())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .p(px(2.0))
                                    .rounded(px(6.0))
                                    .bg(Palette::seg_track())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .children(metric_tabs.into_iter().map(|(m, lbl)| {
                                        let on = metric == m;
                                        div()
                                            .id(SharedString::from(format!("qp-tel-m-{lbl}")))
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(4.5))
                                            .cursor_pointer()
                                            .text_size(px(10.5))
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
                                                this.queue_ui.telemetry_metric = m;
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(Palette::muted())
                            .child(legend),
                    ),
            )
            // Line chart canvas (or collecting placeholder)
            .child(if series_a.len() < 2 {
                div()
                    .h(px(72.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(Palette::muted())
                    .child("Collecting live telemetry samples… chart renders once 2+ progress ticks arrive.")
                    .into_any_element()
            } else {
                canvas(
                    move |_bounds, _window, _cx| (),
                    move |bounds, _, window, _cx| {
                        let pad_l = 8.0f32;
                        let pad_r = 8.0f32;
                        let pad_t = 8.0f32;
                        let pad_b = 8.0f32;
                        let w = (f32::from(bounds.size.width) - pad_l - pad_r).max(1.0);
                        let h = (f32::from(bounds.size.height) - pad_t - pad_b).max(1.0);
                        let ox = f32::from(bounds.origin.x) + pad_l;
                        let oy = f32::from(bounds.origin.y) + pad_t;

                        let min_t = series_a.first().map(|p| p.0).unwrap_or(0.0);
                        let max_t = series_a
                            .last()
                            .map(|p| p.0)
                            .unwrap_or(min_t + 1.0)
                            .max(min_t + 1.0);

                        let floor_a = if metric == TelemetryChartMetric::Ratio {
                            110.0
                        } else {
                            1.25
                        };
                        let max_a = series_a
                            .iter()
                            .map(|p| p.1)
                            .fold(floor_a, f64::max)
                            * 1.1;

                        // Subtle horizontal gridlines
                        for step in [0.0f32, 0.5, 1.0] {
                            let y = oy + h * step;
                            let mut grid = PathBuilder::stroke(px(1.0));
                            grid.move_to(point(px(ox), px(y)));
                            grid.line_to(point(px(ox + w), px(y)));
                            if let Ok(path) = grid.build() {
                                window.paint_path(path, Hsla::from(grid_color));
                            }
                        }

                        // Reference line (1.0x or 100%)
                        if let Some(rv) = ref_val {
                            if rv <= max_a {
                                let ry = oy + h * (1.0 - (rv / max_a) as f32);
                                let mut rpath = PathBuilder::stroke(px(1.0));
                                rpath.move_to(point(px(ox), px(ry)));
                                rpath.line_to(point(px(ox + w), px(ry)));
                                if let Ok(path) = rpath.build() {
                                    window.paint_path(path, Hsla::from(ref_color).opacity(0.45));
                                }
                            }
                        }

                        // Primary curve
                        let mut pb = PathBuilder::stroke(px(2.0));
                        for (idx, (t, v)) in series_a.iter().enumerate() {
                            let x = ox + w * (((*t - min_t) / (max_t - min_t)) as f32).clamp(0.0, 1.0);
                            let y = oy + h * (1.0 - ((*v / max_a) as f32).clamp(0.0, 1.0));
                            if idx == 0 {
                                pb.move_to(point(px(x), px(y)));
                            } else {
                                pb.line_to(point(px(x), px(y)));
                            }
                        }
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, Hsla::from(stroke_a));
                        }

                        // Secondary curve for Speed vs Size %
                        if series_b.len() >= 2 {
                            let max_b = series_b
                                .iter()
                                .map(|p| p.1)
                                .fold(110.0, f64::max)
                                * 1.1;
                            let mut pb2 = PathBuilder::stroke(px(1.8));
                            for (idx, (t, v)) in series_b.iter().enumerate() {
                                let x = ox
                                    + w * (((*t - min_t) / (max_t - min_t)) as f32).clamp(0.0, 1.0);
                                let y = oy + h * (1.0 - ((*v / max_b) as f32).clamp(0.0, 1.0));
                                if idx == 0 {
                                    pb2.move_to(point(px(x), px(y)));
                                } else {
                                    pb2.line_to(point(px(x), px(y)));
                                }
                            }
                            if let Ok(path) = pb2.build() {
                                window.paint_path(path, Hsla::from(stroke_b));
                            }
                        }
                    },
                )
                .w_full()
                .h(px(110.0))
                .into_any_element()
            })
            // Per-file compression distribution bars (Ratio mode)
            .when(metric == TelemetryChartMetric::Ratio && !dist_rows.is_empty(), |el| {
                el.child(
                    div()
                        .id("qp-tel-dist-scroll")
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .max_h(px(120.0))
                        .overflow_y_scroll()
                        .children(dist_rows.into_iter().map(|(name, pct_of_orig, is_live)| {
                            let frac = (pct_of_orig / 120.0).clamp(0.03, 1.0) as f32;
                            let bar_col = if pct_of_orig > 100.0 {
                                Palette::warn()
                            } else if is_live {
                                Palette::accent()
                            } else {
                                Palette::ok()
                            };
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(10.5))
                                .child(
                                    div()
                                        .w(px(180.0))
                                        .flex_shrink_0()
                                        .text_color(if is_live {
                                            Palette::accent_text()
                                        } else {
                                            Palette::text()
                                        })
                                        .truncate()
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(Palette::canvas())
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(frac))
                                                .rounded_full()
                                                .bg(bar_col),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(46.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .text_color(if pct_of_orig > 100.0 {
                                            Palette::warn()
                                        } else {
                                            Palette::muted()
                                        })
                                        .child(format!("{pct_of_orig:.1}%")),
                                )
                        })),
                )
            })
    }

    fn render_col_resize_handle(
        &self,
        col_key: &'static str,
        cur_w: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("qp-col-res-{col_key}")))
            .w(px(6.0))
            .h(px(18.0))
            .flex_shrink_0()
            .cursor_col_resize()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        this.queue_ui.col_widths = QueuePageColWidths::default();
                        this.queue_ui.resizing_col = None;
                        this.persist_queue_page_prefs();
                    } else {
                        this.queue_ui.resizing_col =
                            Some((col_key, f32::from(ev.position.x), cur_w));
                    }
                    cx.notify();
                }),
            )
            .child(div().w(px(1.0)).h(px(12.0)).bg(Palette::border_strong()))
    }

    fn render_queue_table_header(
        &self,
        cols: QueuePageColWidths,
        vis: QueuePageVisibleCols,
        selectable_visible_ids: Vec<String>,
        all_vis_checked: bool,
        some_vis_checked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .w_full()
            .h(px(32.0))
            .px(px(10.0))
            .gap(px(6.0))
            .bg(Palette::surface_elevated())
            .border_b_1()
            .border_color(Palette::border())
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(Palette::muted())
            .child(
                div()
                    .w(px(26.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("qp-chk-all")
                            .w(px(16.0))
                            .h(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.5))
                            .cursor_pointer()
                            .border_1()
                            .border_color(if all_vis_checked || some_vis_checked {
                                Palette::accent()
                            } else {
                                Palette::border_strong()
                            })
                            .bg(if all_vis_checked || some_vis_checked {
                                Palette::accent()
                            } else {
                                Palette::surface()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if all_vis_checked || some_vis_checked {
                                    for id in &selectable_visible_ids {
                                        this.queue_checked_ids.remove(id);
                                    }
                                } else {
                                    for id in &selectable_visible_ids {
                                        this.queue_checked_ids.insert(id.clone());
                                    }
                                }
                                cx.notify();
                            }))
                            .when(all_vis_checked, |d| {
                                d.child(lucide_icon(IconName::Check, 11.0, Palette::accent_fg()))
                            })
                            .when(some_vis_checked, |d| {
                                d.child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(2.0))
                                        .rounded_full()
                                        .bg(Palette::accent_fg()),
                                )
                            }),
                    ),
            )
            .when(vis.rank, |el| {
                el.child(
                    div()
                        .w(px(cols.rank))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("#")
                        .child(self.render_col_resize_handle("rank", cols.rank, cx)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(cols.video))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("Video")
                    .child(self.render_col_resize_handle("video", cols.video, cx)),
            )
            .when(vis.recipe, |el| {
                el.child(
                    div()
                        .w(px(cols.recipe))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Target Recipe")
                        .child(self.render_col_resize_handle("recipe", cols.recipe, cx)),
                )
            })
            .when(vis.source, |el| {
                el.child(
                    div()
                        .w(px(cols.source))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(4.0))
                        .child("Source")
                        .child(self.render_col_resize_handle("source", cols.source, cx)),
                )
            })
            .when(vis.compression, |el| {
                el.child(
                    div()
                        .w(px(cols.compression))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Compression & Output")
                        .child(self.render_col_resize_handle("compression", cols.compression, cx)),
                )
            })
            .when(vis.bitrate, |el| {
                el.child(
                    div()
                        .w(px(cols.bitrate))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Bitrate Δ")
                        .child(self.render_col_resize_handle("bitrate", cols.bitrate, cx)),
                )
            })
            .when(vis.status, |el| {
                el.child(
                    div()
                        .w(px(cols.status))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Status")
                        .child(self.render_col_resize_handle("status", cols.status, cx)),
                )
            })
            .child(
                div()
                    .w(px(cols.actions))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(4.0))
                    .child("Actions")
                    .child(self.render_col_resize_handle("actions", cols.actions, cx)),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_queue_row(
        &self,
        row_i: usize,
        job: JobRecord,
        tab_is_paused: bool,
        cols: QueuePageColWidths,
        vis: QueuePageVisibleCols,
        same_source_count: usize,
        same_source_filter_active: bool,
        replaced_sibling: Option<(String, usize)>,
        sel_vis_arc: &Arc<Vec<String>>,
        all_queued_arc: &Arc<Vec<JobRecord>>,
        waiting_ids_arc: &Arc<Vec<String>>,
        waiting_pos_map: &HashMap<String, (usize, usize)>,
        error_group_counts: &HashMap<String, usize>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_busy = matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        let is_waiting = matches!(job.status, JobStatus::Ready | JobStatus::Queued);
        let is_stoppable = is_busy || is_waiting;
        let is_sel = self.selected_job_id.as_deref() == Some(job.id.as_str());
        let is_highlighted = self.queue_ui.highlighted_job_id.as_deref() == Some(job.id.as_str());
        let is_checked = self.queue_checked_ids.contains(&job.id);
        let recoverable = is_publish_recoverable(&job);
        let menu_open = self.queue_ui.open_menu_job_id.as_deref() == Some(job.id.as_str());

        let row_prog = self.active_progresses.get(&job.id).cloned().or_else(|| {
            self.active_progress
                .as_ref()
                .filter(|p| p.job_id == job.id)
                .cloned()
        });

        let wait_pos = waiting_pos_map.get(&job.id).copied();
        let can_move_up = wait_pos.is_some_and(|(pos, _)| pos > 0);
        let can_move_down = wait_pos.is_some_and(|(pos, total)| pos + 1 < total);

        // Status Icon
        let (st_icon, st_icon_col) = match job.status {
            JobStatus::Completed => (IconName::Check, Palette::ok()),
            JobStatus::Failed | JobStatus::NeedsAttention => (IconName::X, Palette::danger()),
            JobStatus::Probing
            | JobStatus::Encoding
            | JobStatus::Verifying
            | JobStatus::Publishing => (IconName::Activity, Palette::accent_text()),
            JobStatus::Interrupted | JobStatus::Canceled => (IconName::Pause, Palette::warn()),
            _ => (IconName::Clock, Palette::muted()),
        };

        // Bitrate Δ cell
        let (br_main, br_sub, br_col, _) = compute_bitrate_diff_parts(&job, row_prog.as_ref());

        // Compression & Output cell
        let known_out = known_output_bytes(&job);
        let (comp_main, comp_sub, comp_col) = if job.status == JobStatus::Completed && known_out > 0
        {
            let ratio_warn = job.input_bytes > 0 && known_out > job.input_bytes;
            let time_s = fmt_encode_time(job.encode_elapsed_secs);
            let dur = job.probe.as_ref().and_then(|p| p.format.duration_secs);
            let spd_s = match (dur, job.encode_elapsed_secs) {
                (Some(d), Some(e)) if d > 0.0 && e > 0.0 => format!(" ({:.2}x)", d / e),
                _ => String::new(),
            };
            let detail = if !time_s.is_empty() {
                format!("Out {} · {time_s}{spd_s}", format_bytes_pub(known_out))
            } else {
                format!("Out {}", format_bytes_pub(known_out))
            };
            (
                fmt_ratio(job.input_bytes, known_out),
                detail,
                if ratio_warn {
                    Palette::warn()
                } else {
                    Palette::ok()
                },
            )
        } else if let Some(ref p) = row_prog {
            let ratio = p.est_final_ratio.filter(|r| *r > 0.0);
            let saved = ratio.map(|r| ((1.0 - 1.0 / r) * 100.0).round() as i64);
            let est = ratio
                .filter(|_| job.input_bytes > 0)
                .map(|r| (job.input_bytes as f64 / r).round() as u64);
            let lbl = match (ratio, saved) {
                (Some(r), Some(s)) => {
                    let delta = if s >= 0 {
                        format!("{s}% smaller")
                    } else {
                        format!("+{}% larger", -s)
                    };
                    format!("{r:.2}:1 · {delta}")
                }
                _ => "Estimating…".to_string(),
            };
            let est_suffix = est
                .map(|b| format!(" → ~{}", format_bytes_pub(b)))
                .unwrap_or_default();
            let detail = format!(
                "Now {}{est_suffix}",
                if p.bytes_written > 0 {
                    format_bytes_pub(p.bytes_written)
                } else {
                    "0 B".to_string()
                }
            );
            let col = if saved.is_some_and(|s| s < 0) {
                Palette::warn()
            } else {
                Palette::accent_text()
            };
            (lbl, detail, col)
        } else if known_out > 0 {
            let time_s = fmt_encode_time(job.encode_elapsed_secs);
            let dur = job.probe.as_ref().and_then(|p| p.format.duration_secs);
            let spd_s = match (dur, job.encode_elapsed_secs) {
                (Some(d), Some(e)) if d > 0.0 && e > 0.0 => format!(" ({:.2}x)", d / e),
                _ => String::new(),
            };
            let prefix = if job.staged_path.is_some() {
                "Staged"
            } else if matches!(
                job.status,
                JobStatus::Canceled | JobStatus::BelowSavingsTarget
            ) {
                "Est."
            } else {
                "Out"
            };
            let detail = if !time_s.is_empty() {
                format!("{prefix} {} · {time_s}{spd_s}", format_bytes_pub(known_out))
            } else {
                format!("{prefix} {}", format_bytes_pub(known_out))
            };
            (
                fmt_ratio(job.input_bytes, known_out),
                detail,
                Palette::warn(),
            )
        } else if matches!(
            job.status,
            JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        ) {
            ("Starting…".to_string(), String::new(), Palette::muted())
        } else if matches!(
            job.status,
            JobStatus::Canceled
                | JobStatus::Interrupted
                | JobStatus::Failed
                | JobStatus::BelowSavingsTarget
        ) && job.encode_elapsed_secs.is_some_and(|s| s > 0.0)
        {
            let time_s = fmt_encode_time(job.encode_elapsed_secs);
            (
                status_label_str(job.status).to_string(),
                format!("Ran {time_s}"),
                Palette::warn(),
            )
        } else {
            ("—".to_string(), String::new(), Palette::muted())
        };

        let is_suspended = job.status == JobStatus::Encoding
            && self
                .meta
                .as_ref()
                .is_some_and(|m| m.suspended_job_ids.iter().any(|id| id == &job.id));

        // Status cell
        let live_bar: Option<(f32, String)> = if is_suspended {
            None
        } else {
            row_prog.as_ref().map(|p| {
                let dur = p
                    .duration_secs
                    .or_else(|| job.probe.as_ref().and_then(|pr| pr.format.duration_secs))
                    .unwrap_or(1.0)
                    .max(0.1);
                let pct = ((p.out_time_secs / dur) * 100.0).clamp(0.0, 100.0);
                let mut parts = vec![format!("{pct:.1}%")];
                if let Some(sp) = p.speed {
                    parts.push(format!("{sp:.2}x"));
                }
                if let Some(eta) = p.eta_secs {
                    parts.push(format!("ETA {}", fmt_dur(eta)));
                }
                ((pct / 100.0) as f32, parts.join(" · "))
            })
        };

        let (st_lbl, st_bg, st_fg) = if job.status == JobStatus::Completed {
            ("Done", Palette::ok_soft(), Palette::ok())
        } else if is_suspended {
            ("Suspended", Palette::warn_soft(), Palette::warn())
        } else if is_busy {
            (
                status_label_str(job.status),
                Palette::accent_soft(),
                Palette::accent_text(),
            )
        } else if is_waiting {
            if tab_is_paused {
                ("Paused", Palette::warn_soft(), Palette::warn())
            } else {
                ("Queued", Palette::accent_soft(), Palette::accent_text())
            }
        } else if job.status == JobStatus::Failed {
            ("Failed", Palette::danger_soft(), Palette::danger())
        } else if matches!(
            job.status,
            JobStatus::NeedsAttention | JobStatus::Interrupted | JobStatus::BelowSavingsTarget
        ) {
            (
                status_label_str(job.status),
                Palette::warn_soft(),
                Palette::warn(),
            )
        } else {
            (
                status_label_str(job.status),
                Palette::surface_elevated(),
                Palette::muted(),
            )
        };

        // Row actions & overflow items
        let can_delta_inline = !job.source_path.starts_with("mock://")
            && (job.status == JobStatus::Encoding
                || (job.status == JobStatus::Completed
                    && job.cleanup_outcome != CleanupOutcome::Trashed
                    && !job.destination_path.is_empty()
                    && job.destination_path != job.source_path)
                || (matches!(
                    job.status,
                    JobStatus::Canceled | JobStatus::Interrupted | JobStatus::Failed
                ) && job
                    .staged_path
                    .as_deref()
                    .is_some_and(|p| !p.is_empty())));
        let jid_suspend = job.id.clone();
        let jid_retry_right = job.id.clone();
        let can_open_delta = can_delta_inline
            || (!job.source_path.starts_with("mock://") && job.staged_path.is_some());
        let has_source_file =
            !job.source_path.is_empty() && !job.source_path.starts_with("mock://");
        let can_replace_orig = job.status == JobStatus::Completed
            && job.cleanup_outcome != CleanupOutcome::Trashed
            && !job.destination_path.is_empty()
            && job.destination_path != job.source_path;
        let can_compare_staged = recoverable
            && (job.staged_path.is_some() || job.error_stage.as_deref() == Some("confirm_replace"));
        let can_retry_preset = job.cleanup_outcome != CleanupOutcome::Trashed
            && !(job.status == JobStatus::Completed
                && job.output_mode == crate::models::OutputMode::ReplaceOriginal
                && job.destination_path == job.source_path)
            && !job.source_path.starts_with("mock://");
        let saved_presets = if can_retry_preset {
            collect_saved_preset_retry_options(self.meta.as_ref(), &job.recipe)
        } else {
            Vec::new()
        };
        let noticeably_larger =
            can_retry_preset && is_noticeably_larger_job(&job, row_prog.as_ref());

        // Overflow menu entries: (id, label, is_danger)
        let mut overflow_items: Vec<(String, String, bool)> = Vec::new();
        if noticeably_larger {
            for pr in &saved_presets {
                overflow_items.push((
                    format!("retry-preset:{}:{}", pr.kind, pr.id),
                    format!("Retry preset (Larger): {} ({})", pr.name, pr.summary),
                    false,
                ));
            }
        }
        if job.status == JobStatus::Completed {
            if can_open_delta && !can_delta_inline {
                overflow_items.push((
                    "compare".to_string(),
                    "Delta (Compare Output)".to_string(),
                    false,
                ));
            }
            if can_replace_orig && replaced_sibling.is_some() {
                overflow_items.push((
                    "replace-orig".to_string(),
                    "Replace original with this output…".to_string(),
                    false,
                ));
            }
            if has_source_file
                && job.cleanup_outcome != CleanupOutcome::Trashed
                && job.destination_path != job.source_path
            {
                overflow_items.push((
                    "reveal-source".to_string(),
                    "Reveal Original".to_string(),
                    false,
                ));
            }
            if !job.destination_path.is_empty() && !job.source_path.starts_with("mock://") {
                overflow_items.push((
                    "reveal-output".to_string(),
                    "Reveal Output".to_string(),
                    false,
                ));
            }
            overflow_items.push((
                "requeue".to_string(),
                "Re-queue with current setup".to_string(),
                false,
            ));
            if !noticeably_larger {
                for pr in &saved_presets {
                    overflow_items.push((
                        format!("retry-preset:{}:{}", pr.kind, pr.id),
                        format!("Retry preset: {} ({})", pr.name, pr.summary),
                        false,
                    ));
                }
            }
            let has_deletable_output = job.cleanup_outcome != CleanupOutcome::Trashed
                && !job.destination_path.is_empty()
                && job.destination_path != job.source_path;
            if has_deletable_output {
                overflow_items.push((
                    "delete-output-trash".to_string(),
                    "Delete Output (Move to Trash)".to_string(),
                    true,
                ));
                overflow_items.push((
                    "delete-output-perm".to_string(),
                    "Delete Output Permanently".to_string(),
                    true,
                ));
                overflow_items.push((
                    "remove-trash".to_string(),
                    "Remove & Move Output to Trash".to_string(),
                    true,
                ));
            }
            overflow_items.push(("remove".to_string(), "Remove from Queue (Keep File)".to_string(), true));
        } else {
            if job.status == JobStatus::Failed && !recoverable && !job.recipe.tolerant_decode {
                overflow_items.push((
                    "retry-tolerant".to_string(),
                    "Retry Tolerant (skip corrupt frames)".to_string(),
                    false,
                ));
            }
            if job.status != JobStatus::BelowSavingsTarget && job.status != JobStatus::Listed {
                overflow_items.push((
                    "requeue".to_string(),
                    "Re-queue with current setup".to_string(),
                    false,
                ));
            }
            if !noticeably_larger {
                for pr in &saved_presets {
                    overflow_items.push((
                        format!("retry-preset:{}:{}", pr.kind, pr.id),
                        format!("Retry preset: {} ({})", pr.name, pr.summary),
                        false,
                    ));
                }
            }
            if job.staged_path.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
                overflow_items.push((
                    "delete-output-trash".to_string(),
                    "Delete Partial Output (Trash)".to_string(),
                    true,
                ));
            }
            if can_compare_staged {
                overflow_items.push(("compare".to_string(), "Compare Staged".to_string(), false));
            }
            if has_source_file {
                overflow_items.push((
                    "reveal-source".to_string(),
                    "Reveal Original".to_string(),
                    false,
                ));
            }
            if job.staged_path.is_some() && !job.source_path.starts_with("mock://") {
                overflow_items.push((
                    "reveal-staged".to_string(),
                    "Reveal Output".to_string(),
                    false,
                ));
            }
            if !is_busy {
                overflow_items.push(("remove".to_string(), "Remove from Queue".to_string(), true));
            }
        }

        // Error / Status reason subrow data
        let is_missing_source = self
            .queue_ui
            .missing_source_job_ids_by_queue
            .get(&job.queue_id)
            .is_some_and(|ids| ids.contains(&job.id));
        let show_error_subrow = (is_missing_source || matches!(
            job.status,
            JobStatus::Failed
                | JobStatus::NeedsAttention
                | JobStatus::Interrupted
                | JobStatus::BelowSavingsTarget
        ) || (job.status == JobStatus::Canceled
            && job.status_reason.as_deref() != Some("Not selected")))
            && (job.error_message.is_some()
                || job.status_reason.is_some()
                || job.diagnostics.is_some()
                || is_missing_source);
        let error_message_full = if show_error_subrow {
            let is_failure = matches!(job.status, JobStatus::Failed | JobStatus::NeedsAttention);
            let base = if is_missing_source {
                "Source missing from attached folder"
            } else if is_failure {
                job.error_message
                    .as_deref()
                    .or(job.status_reason.as_deref())
                    .unwrap_or("FFmpeg encode failed")
            } else {
                job.status_reason
                    .as_deref()
                    .or(job.error_message.as_deref())
                    .unwrap_or(match job.status {
                        JobStatus::Canceled => "Canceled",
                        JobStatus::BelowSavingsTarget => "Skipped below savings target",
                        JobStatus::Interrupted => "Interrupted before completion",
                        _ => "Stopped",
                    })
            };
            let issue_det = if is_failure {
                job.plan
                    .as_ref()
                    .and_then(|pl| pl.issues.first())
                    .map(|iss| iss.details.as_str())
                    .filter(|d| !d.is_empty() && !base.contains(d))
            } else {
                None
            };
            match issue_det {
                Some(det) => format!("{base} — {det}"),
                None => base.to_string(),
            }
        } else {
            String::new()
        };
        let error_diagnostics_tail: Option<String> = job
            .diagnostics
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                let lines: Vec<&str> = s.lines().collect();
                let start = lines.len().saturating_sub(80);
                lines[start..].join("\n")
            });
        let error_command: Option<String> = job
            .plan
            .as_ref()
            .map(|p| p.printable_command.clone())
            .filter(|c| !c.is_empty());
        let has_log_content = error_diagnostics_tail.is_some() || error_command.is_some();
        let log_open = self.queue_ui.open_log_job_ids.contains(&job.id);
        let same_err_count = if recoverable {
            error_group_counts
                .get(&error_group_key(&job))
                .copied()
                .unwrap_or(0)
        } else {
            0
        };

        let jid_select = job.id.clone();
        let jid_chk = job.id.clone();
        let jid_up = job.id.clone();
        let jid_dn = job.id.clone();
        let jid_delta = job.id.clone();
        let jid_stop = job.id.clone();
        let jid_replace = job.id.clone();
        let jid_replace_name = job_file_name(&job).to_string();
        let jid_replace_dest = std::path::Path::new(&job.destination_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&job.destination_path)
            .to_string();
        let jid_replace_in_bytes = job.input_bytes;
        let jid_replace_out_bytes = job.output_bytes.or(job.staged_bytes).unwrap_or(0);
        let is_larger_than_original = jid_replace_out_bytes > 0
            && jid_replace_in_bytes > 0
            && jid_replace_out_bytes > jid_replace_in_bytes;
        let jid_retry = job.id.clone();
        let jid_retry_tolerant = job.id.clone();
        let can_retry_tolerant =
            job.status == JobStatus::Failed && !recoverable && !job.recipe.tolerant_decode;
        let jid_requeue_btn = job.id.clone();
        let jid_resolve_btn = job.id.clone();
        let jid_menu_toggle = job.id.clone();
        let jid_menu_job = job.clone();
        let jid_log_toggle = job.id.clone();
        let jid_open_staged = job.id.clone();
        let err_key_for_same = error_group_key(&job);
        let all_queued_for_same = Arc::clone(all_queued_arc);
        let sel_vis_row = Arc::clone(sel_vis_arc);
        let sel_vis_chk = Arc::clone(sel_vis_arc);
        let wait_ids_up = Arc::clone(waiting_ids_arc);
        let wait_ids_dn = Arc::clone(waiting_ids_arc);

        div()
            .flex()
            .flex_col()
            .w_full()
            .border_b_1()
            .border_color(if is_highlighted {
                Palette::accent()
            } else {
                Palette::border()
            })
            .when(is_highlighted, |el| el.border_t_1().border_l_2())
            // Main Row
            .child(
                div()
                    .id(SharedString::from(format!("qp-row-{row_i}")))
                    .flex()
                    .items_center()
                    .w_full()
                    .min_h(px(46.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .gap(px(6.0))
                    .bg(if is_highlighted || is_sel || is_checked {
                        Palette::accent_soft()
                    } else {
                        Palette::surface()
                    })
                    .hover(|s| s.bg(Palette::surface_elevated()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.queue_ui.open_menu_job_id = None;
                        this.queue_ui.priority_menu_open = false;
                        this.queue_ui.cols_menu_open = false;
                        this.queue_ui.more_menu_open = false;
                        if !is_busy && ev.modifiers().shift {
                            this.toggle_queue_selection_with_shift(
                                &jid_select,
                                true,
                                &sel_vis_row,
                            );
                        }
                        this.selected_job_id = Some(jid_select.clone());
                        if let Some(rows) = this.active_rows() {
                            this.selected_job_index =
                                rows.iter().position(|r| r.id == jid_select);
                        }
                        this.sidebar_tab = SidebarTab::JobDetails;
                        this.sidebar_open = true;
                        this.ensure_detail_job_loaded(&jid_select, cx);
                        this.sync_inline_preview_for_selected(cx);
                        cx.notify();
                    }))
                    // Checkbox
                    .child(
                        div()
                            .w(px(26.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("qp-chk-{row_i}")))
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.5))
                                    .border_1()
                                    .border_color(if is_busy {
                                        Palette::border()
                                    } else if is_checked {
                                        Palette::accent()
                                    } else {
                                        Palette::border_strong()
                                    })
                                    .bg(if is_checked && !is_busy {
                                        Palette::accent()
                                    } else {
                                        Palette::surface()
                                    })
                                    .when(!is_busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, ev: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_queue_selection_with_shift(
                                                    &jid_chk,
                                                    ev.modifiers().shift,
                                                    &sel_vis_chk,
                                                );
                                                cx.notify();
                                            },
                                        ))
                                    })
                                    .when(is_checked && !is_busy, |d| {
                                        d.child(lucide_icon(
                                            IconName::Check,
                                            11.0,
                                            Palette::accent_fg(),
                                        ))
                                    }),
                            ),
                    )
                    // # Rank + Move Up/Down arrows
                    .when(vis.rank, |el| {
                        el.child(
                            div()
                                .w(px(cols.rank))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w(px(22.0))
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(format!("{}", row_i + 1)),
                                )
                                .when(can_move_up, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("qp-up-{row_i}")))
                                            .p(px(2.5))
                                            .rounded(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.reorder_waiting_queue_job(
                                                    &jid_up,
                                                    &wait_ids_up,
                                                    true,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::ArrowUp,
                                                11.0,
                                                Palette::muted(),
                                            )),
                                    )
                                })
                                .when(can_move_down, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("qp-dn-{row_i}")))
                                            .p(px(2.5))
                                            .rounded(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.reorder_waiting_queue_job(
                                                    &jid_dn,
                                                    &wait_ids_dn,
                                                    false,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::ArrowDown,
                                                11.0,
                                                Palette::muted(),
                                            )),
                                    )
                                }),
                        )
                    })
                    // Video (status icon or clickable multi-encode marker + filename + media summary)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .flex_1()
                            .min_w(px(cols.video))
                            .child(if same_source_count > 1 {
                                let src_toggle = job.source_path.trim().to_string();
                                let fg = if same_source_filter_active {
                                    Palette::accent_fg()
                                } else {
                                    st_icon_col
                                };
                                let bg = if same_source_filter_active {
                                    Palette::accent()
                                } else if job.status == JobStatus::Completed {
                                    Palette::ok_soft()
                                } else if matches!(
                                    job.status,
                                    JobStatus::Failed | JobStatus::NeedsAttention
                                ) {
                                    Palette::danger_soft()
                                } else if is_busy {
                                    Palette::accent_soft()
                                } else if matches!(
                                    job.status,
                                    JobStatus::Interrupted | JobStatus::Canceled
                                ) {
                                    Palette::warn_soft()
                                } else {
                                    Palette::surface_elevated()
                                };
                                let bd = if same_source_filter_active {
                                    Palette::accent()
                                } else {
                                    st_icon_col
                                };
                                div()
                                    .id(SharedString::from(format!("qp-same-vid-{row_i}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .h(px(20.0))
                                    .px(px(5.0))
                                    .rounded(px(6.0))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .bg(bg)
                                    .border_1()
                                    .border_color(bd)
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(fg)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let qid = this.active_queue_id();
                                        if !qid.is_empty() && !src_toggle.is_empty() {
                                            if this
                                                .queue_ui
                                                .same_video_filter_by_tab
                                                .get(&qid)
                                                .map(|s| s.as_str())
                                                == Some(src_toggle.as_str())
                                            {
                                                this.queue_ui.same_video_filter_by_tab.remove(&qid);
                                            } else {
                                                this.queue_ui
                                                    .same_video_filter_by_tab
                                                    .insert(qid, src_toggle.clone());
                                                this.set_active_queue_page_filter("all");
                                            }
                                            cx.notify();
                                        }
                                    }))
                                    .child(lucide_icon(IconName::Layers, 11.0, fg))
                                    .child(format!("{same_source_count}"))
                                    .into_any_element()
                            } else {
                                lucide_icon(st_icon, 13.0, st_icon_col).into_any_element()
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .truncate()
                                            .child(job_file_name(&job).to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(media_summary(&job)),
                                    ),
                            ),
                    )
                    // Target Recipe + Destination
                    .when(vis.recipe, |el| {
                        el.child(
                            div()
                                .w(px(cols.recipe))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(recipe_summary(&job)),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(format!("→ {}", dest_file_name(&job))),
                                ),
                        )
                    })
                    // Source size
                    .when(vis.source, |el| {
                        el.child(
                            div()
                                .w(px(cols.source))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .justify_end()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(format_bytes_pub(job.input_bytes)),
                        )
                    })
                    // Compression & Output
                    .when(vis.compression, |el| {
                        el.child(
                            div()
                                .w(px(cols.compression))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(comp_col)
                                        .truncate()
                                        .child(comp_main),
                                )
                                .when(!comp_sub.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(comp_sub),
                                    )
                                }),
                        )
                    })
                    // Bitrate Δ
                    .when(vis.bitrate, |el| {
                        el.child(
                            div()
                                .w(px(cols.bitrate))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(br_col)
                                        .truncate()
                                        .child(br_main),
                                )
                                .when(!br_sub.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(br_sub),
                                    )
                                }),
                        )
                    })
                    // Status (inline progress bar while encoding, or badge)
                    .when(vis.status, |el| {
                        el.child(
                            div()
                                .w(px(cols.status))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(if let Some((frac, summary)) = live_bar {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .w_full()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_text())
                                                .truncate()
                                                .child(summary),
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
                                                        .w(relative(frac))
                                                        .rounded_full()
                                                        .bg(Palette::accent()),
                                                ),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(st_bg)
                                        .text_xs()
                                        .text_color(st_fg)
                                        .child(st_lbl)
                                        .into_any_element()
                                }),
                        )
                    })
                    // Actions + Overflow menu (aligned 3-track layout)
                    .child(
                        div()
                            .w(px(cols.actions))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(5.0))
                                    // Left action track (fixed 72px)
                                    .child(
                                        div()
                                            .w(px(72.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .when(can_delta_inline, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-delta-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(70.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::accent_soft())
                                                        .border_1()
                                                        .border_color(Palette::accent_border())
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(Palette::accent_text())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.open_preview_compare_for_job(&jid_delta, cx);
                                                        }))
                                                        .child("Delta"),
                                                )
                                            })

                                            .when(job.status == JobStatus::BelowSavingsTarget, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-req-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(64.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .text_size(px(10.5))
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let qid = this.active_queue_id();
                                                            if !qid.is_empty() {
                                                                this.run_enqueue_with_consent(
                                                                    &qid,
                                                                    std::slice::from_ref(&jid_requeue_btn),
                                                                    None,
                                                                    cx,
                                                                );
                                                            }
                                                        }))
                                                        .child("Re-queue"),
                                                )
                                            })
                                            .when(job.status != JobStatus::Completed && recoverable, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-res-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(64.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::accent())
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::accent_fg())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.open_batch_resolve_modal(
                                                                vec![jid_resolve_btn.clone()],
                                                                cx,
                                                            );
                                                        }))
                                                        .child("Resolve…"),
                                                )
                                            })
                                            .when(
                                                !can_delta_inline
                                                    && job.status != JobStatus::Completed
                                                    && !recoverable
                                                    && matches!(
                                                        job.status,
                                                        JobStatus::Failed
                                                            | JobStatus::Interrupted
                                                            | JobStatus::Canceled
                                                            | JobStatus::NeedsAttention
                                                    ),
                                                |d| {
                                                    d.child(
                                                        div()
                                                            .id(SharedString::from(format!("qp-ret-{row_i}")))
                                                            .flex_shrink_0()
                                                            .w(px(64.0))
                                                            .flex()
                                                            .justify_center()
                                                            .whitespace_nowrap()
                                                            .px(px(6.0))
                                                            .py(px(2.5))
                                                            .rounded(px(5.0))
                                                            .cursor_pointer()
                                                            .bg(Palette::surface_elevated())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .hover(|s| s.bg(Palette::hover_bg()))
                                                            .text_size(px(10.5))
                                                            .text_color(Palette::text())
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                match this.backend.retry_jobs(std::slice::from_ref(&jid_retry)) {
                                                                    Ok(_) => this.reload_active_queue_data(cx),
                                                                    Err(e) => this.set_error(e),
                                                                }
                                                                cx.notify();
                                                            }))
                                                            .child("Retry"),
                                                    )
                                                },
                                            ),
                                    )
                                    // Right action track (fixed 104px so Replace / Replaced #N / Pause+Stop never shift left buttons)
                                    .child(
                                        div()
                                            .w(px(104.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(4.0))
                                            .when(job.status == JobStatus::Encoding, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-susp-{row_i}")))
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(if is_suspended {
                                                            Palette::warn_soft()
                                                        } else {
                                                            Palette::surface_elevated()
                                                        })
                                                        .border_1()
                                                        .border_color(if is_suspended {
                                                            Palette::warn()
                                                        } else {
                                                            Palette::border()
                                                        })
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_size(px(10.5))
                                                        .text_color(if is_suspended {
                                                            Palette::warn()
                                                        } else {
                                                            Palette::text()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let res = if is_suspended {
                                                                this.backend.resume_job_encode(&jid_suspend)
                                                            } else {
                                                                this.backend.suspend_job_encode(&jid_suspend)
                                                            };
                                                            match res {
                                                                Ok(_) => this.reload_meta_only(cx),
                                                                Err(e) => this.set_error(e),
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(if is_suspended { "Resume" } else { "Pause" }),
                                                )
                                            })
                                            .when(is_stoppable, |d| {
                                                d.child(
                                                    div()
                                                        .id(SharedString::from(format!("qp-stop-{row_i}")))
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::danger_soft())
                                                        .border_1()
                                                        .border_color(Palette::danger())
                                                        .text_size(px(10.5))
                                                        .text_color(Palette::danger())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            if let Err(e) = this.backend.cancel_job_file(&jid_stop) {
                                                                this.set_error(e);
                                                            } else {
                                                                this.reload_active_queue_data(cx);
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child("Stop"),
                                                )
                                            })
                                            .when(
                                                can_delta_inline
                                                    && job.status != JobStatus::Completed
                                                    && !recoverable
                                                    && matches!(
                                                        job.status,
                                                        JobStatus::Failed
                                                            | JobStatus::Interrupted
                                                            | JobStatus::Canceled
                                                            | JobStatus::NeedsAttention
                                                    ),
                                                |d| {
                                                    d.child(
                                                        div()
                                                            .id(SharedString::from(format!("qp-ret-r-{row_i}")))
                                                            .flex_shrink_0()
                                                            .w(px(64.0))
                                                            .flex()
                                                            .justify_center()
                                                            .whitespace_nowrap()
                                                            .px(px(6.0))
                                                            .py(px(2.5))
                                                            .rounded(px(5.0))
                                                            .cursor_pointer()
                                                            .bg(Palette::surface_elevated())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .hover(|s| s.bg(Palette::hover_bg()))
                                                            .text_size(px(10.5))
                                                            .text_color(Palette::text())
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                match this.backend.retry_jobs(std::slice::from_ref(&jid_retry_right)) {
                                                                    Ok(_) => this.reload_active_queue_data(cx),
                                                                    Err(e) => this.set_error(e),
                                                                }
                                                                cx.notify();
                                                            }))
                                                            .child("Retry"),
                                                    )
                                                },
                                            )
                                            .when(job.status == JobStatus::Completed, |d| {
                                                d.child(if let Some((target_id, target_rank)) = replaced_sibling.filter(|_| can_replace_orig) {
                                                    let target_id_click = target_id.clone();
                                                    div()
                                                        .id(SharedString::from(format!("qp-jump-replaced-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(104.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::warn_soft())
                                                        .border_1()
                                                        .border_color(Palette::warn())
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(Palette::warn())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            let qid = this.active_queue_id();
                                                            if !qid.is_empty() {
                                                                this.queue_ui.filter_by_tab.insert(qid, "all");
                                                            }
                                                            this.selected_job_id = Some(target_id_click.clone());
                                                            if let Some(rows) = this.active_rows() {
                                                                this.selected_job_index =
                                                                    rows.iter().position(|r| r.id == target_id_click);
                                                            }
                                                            this.sidebar_tab = SidebarTab::JobDetails;
                                                            this.sidebar_open = true;
                                                            this.ensure_detail_job_loaded(&target_id_click, cx);
                                                            this.queue_ui.highlighted_job_id = Some(target_id_click.clone());
                                                            this.queue_ui.highlight_gen = this.queue_ui.highlight_gen.wrapping_add(1);
                                                            let hl_gen = this.queue_ui.highlight_gen;
                                                            let approx_y = ((target_rank.saturating_sub(1)) as f32 * 48.0).max(0.0);
                                                            this.queue_ui.scroll_handle.set_offset(point(px(0.0), px(-approx_y)));
                                                            cx.spawn(async move |weak, cx| {
                                                                cx.background_executor()
                                                                    .timer(std::time::Duration::from_millis(2400))
                                                                    .await;
                                                                let _ = weak.update(cx, |app, cx| {
                                                                    if app.queue_ui.highlight_gen == hl_gen {
                                                                        app.queue_ui.highlighted_job_id = None;
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            })
                                                            .detach();
                                                            cx.notify();
                                                        }))
                                                        .child(format!("Replaced #{target_rank} ↗"))
                                                        .into_any_element()
                                                } else if can_replace_orig {
                                                    div()
                                                        .id(SharedString::from(format!("qp-replace-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(104.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(if is_larger_than_original {
                                                            Palette::warn().opacity(0.14)
                                                        } else {
                                                            Palette::accent_soft()
                                                        })
                                                        .border_1()
                                                        .border_color(if is_larger_than_original {
                                                            Palette::warn().opacity(0.50)
                                                        } else {
                                                            Palette::accent_border()
                                                        })
                                                        .hover(move |s| {
                                                            s.bg(if is_larger_than_original {
                                                                Palette::warn().opacity(0.24)
                                                            } else {
                                                                Palette::hover_bg()
                                                            })
                                                        })
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if is_larger_than_original {
                                                            Palette::warn()
                                                        } else {
                                                            Palette::accent_text()
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.request_replace_original_for_job(
                                                                jid_replace.clone(),
                                                                jid_replace_name.clone(),
                                                                jid_replace_dest.clone(),
                                                                jid_replace_in_bytes,
                                                                jid_replace_out_bytes,
                                                                false,
                                                                cx,
                                                            );
                                                        }))
                                                        .child("Replace")
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .id(SharedString::from(format!("qp-replaced-{row_i}")))
                                                        .flex_shrink_0()
                                                        .w(px(104.0))
                                                        .flex()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .px(px(6.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .opacity(0.58)
                                                        .text_size(px(10.5))
                                                        .text_color(Palette::muted())
                                                        .child("Replaced")
                                                        .into_any_element()
                                                })
                                            })
                                            ,
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(26.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .justify_center()
                                    .when(!overflow_items.is_empty(), |d| {
                                d.child(
                                    div()
                                        .relative()
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "qp-menu-btn-{row_i}"
                                                )))
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(if menu_open {
                                                    Palette::accent_soft()
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.queue_ui.priority_menu_open = false;
                                                    this.queue_ui.cols_menu_open = false;
                                                    this.queue_ui.more_menu_open = false;
                                                    if this.queue_ui.open_menu_job_id.as_deref()
                                                        == Some(jid_menu_toggle.as_str())
                                                    {
                                                        this.queue_ui.open_menu_job_id = None;
                                                    } else {
                                                        this.queue_ui.open_menu_job_id =
                                                            Some(jid_menu_toggle.clone());
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("⋯"),
                                        )
                                        .when(menu_open, |m| {
                                            let job_for_menu = jid_menu_job.clone();
                                            m.child(
                                                deferred(
                                                    dropdown_menu_surface(245.0)
                                                        .absolute()
                                                        .top(px(24.0))
                                                        .right_0()
                                                        .children(overflow_items.into_iter().map(
                                                            |(act_id, act_lbl, is_danger)| {
                                                                let j_act = job_for_menu.clone();
                                                                let act_id_click = act_id.clone();
                                                                div()
                                                                    .id(SharedString::from(
                                                                        format!(
                                                                            "qp-m-{row_i}-{act_id}"
                                                                        ),
                                                                    ))
                                                                    .px(px(8.0))
                                                                    .py(px(5.0))
                                                                    .rounded(px(6.0))
                                                                    .cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(if is_danger {
                                                                            Palette::danger_soft()
                                                                        } else {
                                                                            Palette::hover_bg()
                                                                        })
                                                                    })
                                                                    .text_xs()
                                                                    .text_color(if is_danger {
                                                                        Palette::danger()
                                                                    } else {
                                                                        Palette::text()
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            cx.stop_propagation();
                                                                            this.queue_ui
                                                                                .open_menu_job_id =
                                                                                None;
                                                                            this.handle_queue_row_overflow_action(
                                                                                &j_act,
                                                                                &act_id_click,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child(act_lbl)
                                                            },
                                                        )),
                                                )
                                                .with_priority(3),
                                            )
                                        }),
                                )
                            }),
                            ),
                    ),
            )
            // Inline Error Subrow + Expandable FFmpeg Log Viewer
            .when(show_error_subrow, |el| {
                let err_color = if job.status == JobStatus::Failed {
                    Palette::danger()
                } else if is_missing_source {
                    Palette::muted()
                } else {
                    Palette::warn()
                };
                let copy_msg = error_message_full.clone();
                let copy_cmd = error_command.clone();
                let copy_diag = error_diagnostics_tail.clone();
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(14.0))
                        .py(px(7.0))
                        .bg(Palette::surface_elevated())
                        .border_t_1()
                        .border_color(Palette::border())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(err_color)
                                        .child(error_message_full),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .when(has_log_content, |b| {
                                            b.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-log-btn-{row_i}"
                                                    )))
                                                    .px(px(7.0))
                                                    .py(px(2.5))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if !this
                                                            .queue_ui
                                                            .open_log_job_ids
                                                            .remove(&jid_log_toggle)
                                                        {
                                                            this.queue_ui
                                                                .open_log_job_ids
                                                                .insert(jid_log_toggle.clone());
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(if log_open {
                                                        "Hide FFmpeg Log"
                                                    } else {
                                                        "FFmpeg Log"
                                                    }),
                                            )
                                        })
                                        .when(can_retry_tolerant, |b| {
                                            let jid_tol = jid_retry_tolerant.clone();
                                            b.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-retry-tol-{row_i}"
                                                    )))
                                                    .px(px(7.0))
                                                    .py(px(2.5))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::accent())
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::accent_fg())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match this.backend.retry_jobs_tolerant(
                                                            std::slice::from_ref(&jid_tol),
                                                        ) {
                                                            Ok(_) => {
                                                                this.queue_checked_ids.remove(&jid_tol);
                                                                this.set_status("Retrying with tolerant decode (skipping corrupt input frames).");
                                                                this.reload_active_queue_data(cx);
                                                            }
                                                            Err(e) => this.set_error(e),
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("Retry Tolerant"),
                                            )
                                        })
                                        .when(recoverable, |b| {
                                            b.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-open-staged-{row_i}"
                                                    )))
                                                    .px(px(7.0))
                                                    .py(px(2.5))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) = this
                                                            .backend
                                                            .reveal_staged_file(&jid_open_staged)
                                                        {
                                                            this.set_error(e);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("Open Staged Folder"),
                                            )
                                            .when(same_err_count > 1, |b2| {
                                                let key = err_key_for_same.clone();
                                                let all_q = Arc::clone(&all_queued_for_same);
                                                b2.child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "qp-res-same-{row_i}"
                                                        )))
                                                        .px(px(7.0))
                                                        .py(px(2.5))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::accent())
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::accent_fg())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let ids: Vec<String> = all_q
                                                                    .iter()
                                                                    .filter(|c| {
                                                                        is_publish_recoverable(c)
                                                                            && error_group_key(c)
                                                                                == key
                                                                    })
                                                                    .map(|c| c.id.clone())
                                                                    .collect();
                                                                this.open_batch_resolve_modal(
                                                                    ids, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(format!(
                                                            "Resolve All {same_err_count} Same…"
                                                        )),
                                                )
                                            })
                                        }),
                                ),
                        )
                        .when(log_open && has_log_content, |d| {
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
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::muted())
                                                    .child("FFmpeg Output (last 80 lines)"),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-copy-log-{row_i}"
                                                    )))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(px(4.0))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::accent_text())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut parts = vec![copy_msg.clone()];
                                                        if let Some(ref cmd) = copy_cmd {
                                                            parts.push(format!("Command:\n{cmd}"));
                                                        }
                                                        if let Some(ref diag) = copy_diag {
                                                            parts.push(format!(
                                                                "FFmpeg Log:\n{diag}"
                                                            ));
                                                        }
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                parts.join("\n\n"),
                                                            ),
                                                        );
                                                        this.set_status(
                                                            "Copied FFmpeg log to clipboard.",
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::Copy,
                                                        10.5,
                                                        Palette::accent_text(),
                                                    ))
                                                    .child("Copy Log"),
                                            ),
                                    )
                                    .when_some(error_command, |d2, cmd| {
                                        d2.child(
                                            div()
                                                .p(px(6.0))
                                                .rounded(px(5.0))
                                                .bg(Palette::surface())
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .child(cmd),
                                        )
                                    })
                                    .when_some(error_diagnostics_tail, |d2, diag| {
                                        d2.child(
                                            div()
                                                .id(SharedString::from(format!("qp-diag-scroll-{row_i}")))
                                                .p(px(6.0))
                                                .rounded(px(5.0))
                                                .bg(Palette::surface())
                                                .max_h(px(180.0))
                                                .overflow_y_scroll()
                                                .text_size(px(10.5))
                                                .text_color(Palette::text())
                                                .child(diag),
                                        )
                                    }),
                            )
                        }),
                )
            })
    }

    fn retry_job_with_saved_preset(
        &mut self,
        job_id: &str,
        preset_id: &str,
        preset_kind: Option<&str>,
        preset_name: &str,
        cx: &mut Context<Self>,
    ) {
        match self
            .backend
            .retry_job_with_preset(job_id, preset_id, preset_kind)
        {
            Ok(_) => {
                self.queue_checked_ids.remove(job_id);
                self.set_status(format!("Retrying with saved preset \"{preset_name}\"."));
                self.reload_active_queue_data(cx);
            }
            Err(e) => self.set_error(e),
        }
        cx.notify();
    }

    fn handle_queue_row_overflow_action(
        &mut self,
        job: &JobRecord,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(rest) = action.strip_prefix("retry-preset:") {
            let mut parts = rest.splitn(2, ':');
            let kind = parts.next();
            let pid = parts.next().unwrap_or("");
            if !pid.is_empty() {
                let pname = self
                    .meta
                    .as_ref()
                    .and_then(|m| {
                        m.named_presets
                            .iter()
                            .find(|p| p.id == pid)
                            .map(|p| p.name.as_str())
                            .or_else(|| {
                                m.profiles
                                    .iter()
                                    .find(|p| p.id == pid)
                                    .map(|p| p.name.as_str())
                            })
                    })
                    .unwrap_or("Preset")
                    .to_string();
                self.retry_job_with_saved_preset(&job.id, pid, kind, &pname, cx);
            }
            return;
        }
        match action {
            "retry-tolerant" => {
                match self
                    .backend
                    .retry_jobs_tolerant(std::slice::from_ref(&job.id))
                {
                    Ok(_) => {
                        self.queue_checked_ids.remove(&job.id);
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
            "requeue" => {
                let qid = self.active_queue_id();
                if !qid.is_empty() {
                    self.queue_checked_ids.remove(&job.id);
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
            "delete-output-trash" | "delete-output-perm" => {
                let move_to_trash = action == "delete-output-trash";
                match self
                    .backend
                    .delete_job_outputs(std::slice::from_ref(&job.id), move_to_trash)
                {
                    Ok(outcomes) => {
                        if let Some((_, Err(err))) = outcomes.into_iter().next() {
                            self.set_error(err);
                        } else {
                            self.set_status(if move_to_trash {
                                "Moved encoded output to Trash."
                            } else {
                                "Permanently deleted encoded output."
                            });
                        }
                        self.reload_active_queue_data(cx);
                    }
                    Err(e) => self.set_error(e),
                }
            }
            "remove-trash" => match self
                .backend
                .dequeue_jobs_with_cleanup(std::slice::from_ref(&job.id), Some(true))
            {
                Ok(_) => {
                    self.queue_checked_ids.remove(&job.id);
                    self.set_status("Removed from Queue and moved unused output to Trash.");
                    self.reload_active_queue_data(cx);
                }
                Err(e) => self.set_error(e),
            },
            "remove" => match self.backend.dequeue_jobs(std::slice::from_ref(&job.id)) {
                Ok(_) => {
                    self.queue_checked_ids.remove(&job.id);
                    self.reload_active_queue_data(cx);
                }
                Err(e) => self.set_error(e),
            },
            _ => {}
        }
        cx.notify();
    }

    fn reorder_waiting_queue_job(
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

    #[allow(clippy::too_many_arguments)]
    fn render_grouped_source_block(
        &self,
        group_idx: usize,
        qid: &str,
        source_key: String,
        jobs: Vec<JobRecord>,
        tab_is_paused: bool,
        cols: QueuePageColWidths,
        vis: QueuePageVisibleCols,
        scheduler_rank_by_id: &HashMap<&str, usize>,
        replaced_by_source: &HashMap<String, (String, usize)>,
        sel_vis_arc: &Arc<Vec<String>>,
        waiting_ids_arc: &Arc<Vec<String>>,
        waiting_pos_map: &HashMap<String, (usize, usize)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const VARIANT_ROW_H: f32 = 54.0;
        let first = &jobs[0];
        let file_name = job_file_name(first).to_string();
        let media_str = media_summary(first);
        let source_size_str = format_bytes_pub(first.input_bytes);
        let first_rank = scheduler_rank_by_id
            .get(first.id.as_str())
            .copied()
            .unwrap_or(1);
        let group_count = jobs.len();
        let summary = summarize_source_group(&jobs, &self.queue_checked_ids);
        let is_collapsed = self
            .queue_ui
            .collapsed_source_groups_by_tab
            .get(qid)
            .is_some_and(|set| set.contains(&source_key));

        let qid_toggle = qid.to_string();
        let key_toggle = source_key.clone();
        let qid_compare = qid.to_string();
        let src_compare = first.source_path.trim().to_string();
        let selectable_for_chk = summary.selectable_ids.clone();
        let all_chk = summary.all_checked;
        let some_chk = summary.some_checked;

        if is_collapsed {
            let qid_row_exp = qid_toggle.clone();
            let key_row_exp = key_toggle.clone();
            let qid_btn_exp = qid_toggle.clone();
            let key_btn_exp = key_toggle.clone();
            let first_recipe = recipe_summary(first);
            let recipe_sub = summary
                .best_recipe_label
                .as_ref()
                .map(|r| format!("Best: {r}"))
                .unwrap_or(first_recipe);

            let mut status_lines: Vec<(String, Rgba)> = Vec::new();
            if summary.done_count > 0 {
                status_lines.push((format!("{} done", summary.done_count), Palette::ok()));
            }
            if summary.active_count > 0 {
                status_lines.push((
                    format!("{} active", summary.active_count),
                    Palette::accent_text(),
                ));
            }
            if summary.queued_count > 0 {
                status_lines.push((format!("{} queued", summary.queued_count), Palette::muted()));
            }
            if summary.stopped_count > 0 {
                status_lines.push((format!("{} stopped", summary.stopped_count), Palette::warn()));
            }
            if summary.failed_count > 0 {
                status_lines.push((format!("{} failed", summary.failed_count), Palette::danger()));
            }

            return div()
                .id(SharedString::from(format!("qp-grp-fold-{group_idx}")))
                .flex()
                .items_center()
                .w_full()
                .min_h(px(52.0))
                .px(px(10.0))
                .py(px(7.0))
                .gap(px(6.0))
                .bg(Palette::surface())
                .hover(|s| s.bg(Palette::surface_elevated()))
                .border_b_1()
                .border_color(Palette::border())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let set = this
                        .queue_ui
                        .collapsed_source_groups_by_tab
                        .entry(qid_row_exp.clone())
                        .or_default();
                    set.remove(&key_row_exp);
                    cx.notify();
                }))
                // Group Checkbox
                .child(
                    div()
                        .w(px(26.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("qp-grp-chk-{group_idx}")))
                                .w(px(16.0))
                                .h(px(16.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.5))
                                .border_1()
                                .border_color(if selectable_for_chk.is_empty() {
                                    Palette::border()
                                } else if all_chk || some_chk {
                                    Palette::accent()
                                } else {
                                    Palette::border_strong()
                                })
                                .bg(if (all_chk || some_chk) && !selectable_for_chk.is_empty() {
                                    Palette::accent()
                                } else {
                                    Palette::surface()
                                })
                                .when(!selectable_for_chk.is_empty(), |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if all_chk {
                                                for id in &selectable_for_chk {
                                                    this.queue_checked_ids.remove(id);
                                                }
                                            } else {
                                                for id in &selectable_for_chk {
                                                    this.queue_checked_ids.insert(id.clone());
                                                }
                                            }
                                            cx.notify();
                                        },
                                    ))
                                })
                                .when(all_chk, |d| {
                                    d.child(lucide_icon(
                                        IconName::Check,
                                        11.0,
                                        Palette::accent_fg(),
                                    ))
                                })
                                .when(some_chk, |d| {
                                    d.child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(2.0))
                                            .rounded_full()
                                            .bg(Palette::accent_fg()),
                                    )
                                }),
                        ),
                )
                // Rank
                .when(vis.rank, |el| {
                    el.child(
                        div()
                            .w(px(cols.rank))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child(format!("{first_rank}")),
                    )
                })
                // Video (chevron + filename + count pill + media summary)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .flex_1()
                        .min_w(px(cols.video))
                        .child(
                            div()
                                .w(px(20.0))
                                .h(px(20.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .child(lucide_icon(IconName::ChevronRight, 13.0, Palette::muted())),
                        )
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
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(file_name),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.5))
                                                .h(px(19.0))
                                                .px(px(6.0))
                                                .rounded(px(5.5))
                                                .flex_shrink_0()
                                                .bg(Palette::ok_soft())
                                                .border_1()
                                                .border_color(Palette::ok().opacity(0.45))
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(Palette::ok())
                                                .child(lucide_icon(
                                                    IconName::Layers,
                                                    10.5,
                                                    Palette::ok(),
                                                ))
                                                .child(format!("{group_count}")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(media_str),
                                ),
                        ),
                )
                // Target Recipe summary
                .when(vis.recipe, |el| {
                    el.child(
                        div()
                            .w(px(cols.recipe))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(format!("{group_count} variants")),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(recipe_sub),
                            ),
                    )
                })
                // Source size
                .when(vis.source, |el| {
                    el.child(
                        div()
                            .w(px(cols.source))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .justify_end()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child(source_size_str),
                    )
                })
                // Compression & Output (Best summary)
                .when(vis.compression, |el| {
                    el.child(
                        div()
                            .w(px(cols.compression))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(if let Some(ref ratio_lbl) = summary.best_ratio_label {
                                let out_lbl = summary
                                    .best_output_size
                                    .as_deref()
                                    .map(|s| format!("({s})"))
                                    .unwrap_or_default();
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if summary.best_is_larger {
                                                Palette::warn()
                                            } else {
                                                Palette::ok()
                                            })
                                            .truncate()
                                            .child(format!("Best: {ratio_lbl}")),
                                    )
                                    .when(!out_lbl.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .truncate()
                                                .child(out_lbl),
                                        )
                                    })
                                    .into_any_element()
                            } else if summary.active_count > 0 {
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child("Encoding…")
                                    .into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("—")
                                    .into_any_element()
                            }),
                    )
                })
                // Bitrate Δ (Best summary)
                .when(vis.bitrate, |el| {
                    el.child(
                        div()
                            .w(px(cols.bitrate))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(if let Some((ref br_lbl, ref br_det, br_larger)) = summary.best_bitrate_diff {
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if br_larger {
                                                Palette::warn()
                                            } else {
                                                Palette::ok()
                                            })
                                            .truncate()
                                            .child(br_lbl.clone()),
                                    )
                                    .when(!br_det.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(Palette::muted())
                                                .truncate()
                                                .child(br_det.clone()),
                                        )
                                    })
                                    .into_any_element()
                            } else if summary.active_count > 0 {
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child("Encoding…")
                                    .into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("—")
                                    .into_any_element()
                            }),
                    )
                })
                // Status (stacked per-state counts)
                .when(vis.status, |el| {
                    el.child(
                        div()
                            .w(px(cols.status))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(1.5))
                            .children(status_lines.into_iter().map(|(txt, col)| {
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(col)
                                    .truncate()
                                    .child(txt)
                            })),
                    )
                })
                // Actions
                .child(
                    div()
                        .w(px(cols.actions))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
                        .when(summary.completed_count >= 2, |d| {
                            let cmp_cnt = summary.completed_count;
                            let qid_c = qid_compare.clone();
                            let src_c = src_compare.clone();
                            d.child(
                                div()
                                    .id(SharedString::from(format!("qp-grp-fcmp-{group_idx}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(8.0))
                                    .py(px(3.5))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border_strong())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !qid_c.is_empty() && !src_c.is_empty() {
                                            this.queue_ui
                                                .same_video_filter_by_tab
                                                .insert(qid_c.clone(), src_c.clone());
                                            this.queue_ui.multi_codec_include_decided = true;
                                            this.set_active_queue_page_filter("actionable");
                                            this.set_active_actionable_subfilter("multi_codec");
                                            cx.notify();
                                        }
                                    }))
                                    .child(lucide_icon(IconName::Columns2, 11.5, Palette::ok()))
                                    .child(format!("Compare ({cmp_cnt})")),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("qp-grp-expbtn-{group_idx}")))
                                .px(px(8.0))
                                .py(px(3.5))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .text_size(px(11.0))
                                .text_color(Palette::muted())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let set = this
                                        .queue_ui
                                        .collapsed_source_groups_by_tab
                                        .entry(qid_btn_exp.clone())
                                        .or_default();
                                    set.remove(&key_btn_exp);
                                    cx.notify();
                                }))
                                .child("Expand"),
                        ),
                )
                .into_any_element();
        }

        // Expanded multi-variant group with merged Video and Source cells
        let mut left_slots: Vec<AnyElement> = Vec::with_capacity(group_count);
        let mut recipe_slots: Vec<AnyElement> = Vec::with_capacity(group_count);
        let mut right_slots: Vec<AnyElement> = Vec::with_capacity(group_count);
        let mut open_log_panels: Vec<AnyElement> = Vec::new();

        for (v_idx, job) in jobs.iter().enumerate() {
            let is_last = v_idx + 1 == group_count;
            let row_i = scheduler_rank_by_id
                .get(job.id.as_str())
                .copied()
                .unwrap_or(1)
                .saturating_sub(1);
            let is_busy = matches!(
                job.status,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            );
            let is_waiting = matches!(job.status, JobStatus::Ready | JobStatus::Queued);
            let is_stoppable = is_busy || is_waiting;
            let is_sel = self.selected_job_id.as_deref() == Some(job.id.as_str());
            let is_highlighted = self.queue_ui.highlighted_job_id.as_deref() == Some(job.id.as_str());
            let is_checked = self.queue_checked_ids.contains(&job.id);
            let is_best = summary.best_job_id.as_deref() == Some(job.id.as_str());
            let recoverable = is_publish_recoverable(job);
            let menu_open = self.queue_ui.open_menu_job_id.as_deref() == Some(job.id.as_str());
            let slot_bg = if is_highlighted || is_sel || is_checked {
                Palette::accent_soft()
            } else {
                Palette::surface()
            };

            let wait_pos = waiting_pos_map.get(&job.id).copied();
            let can_move_up = wait_pos.is_some_and(|(pos, _)| pos > 0);
            let can_move_down = wait_pos.is_some_and(|(pos, total)| pos + 1 < total);

            let jid_chk = job.id.clone();
            let jid_up = job.id.clone();
            let jid_dn = job.id.clone();
            let sel_vis_chk = Arc::clone(sel_vis_arc);
            let wait_ids_up = Arc::clone(waiting_ids_arc);
            let wait_ids_dn = Arc::clone(waiting_ids_arc);

            // Col 1 slot: checkbox + optional rank
            left_slots.push(
                div()
                    .flex()
                    .items_center()
                    .h(px(VARIANT_ROW_H))
                    .gap(px(6.0))
                    .bg(slot_bg)
                    .when(!is_last, |d| d.border_b_1().border_color(Palette::border()))
                    .child(
                        div()
                            .w(px(26.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("qp-gchk-{group_idx}-{v_idx}")))
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.5))
                                    .border_1()
                                    .border_color(if is_busy {
                                        Palette::border()
                                    } else if is_checked {
                                        Palette::accent()
                                    } else {
                                        Palette::border_strong()
                                    })
                                    .bg(if is_checked && !is_busy {
                                        Palette::accent()
                                    } else {
                                        Palette::surface()
                                    })
                                    .when(!is_busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, ev: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_queue_selection_with_shift(
                                                    &jid_chk,
                                                    ev.modifiers().shift,
                                                    &sel_vis_chk,
                                                );
                                                cx.notify();
                                            },
                                        ))
                                    })
                                    .when(is_checked && !is_busy, |d| {
                                        d.child(lucide_icon(
                                            IconName::Check,
                                            11.0,
                                            Palette::accent_fg(),
                                        ))
                                    }),
                            ),
                    )
                    .when(vis.rank, |el| {
                        el.child(
                            div()
                                .w(px(cols.rank))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w(px(22.0))
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(format!("{}", row_i + 1)),
                                )
                                .when(can_move_up, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "qp-gup-{group_idx}-{v_idx}"
                                            )))
                                            .p(px(2.5))
                                            .rounded(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.reorder_waiting_queue_job(
                                                    &jid_up,
                                                    &wait_ids_up,
                                                    true,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::ArrowUp,
                                                11.0,
                                                Palette::muted(),
                                            )),
                                    )
                                })
                                .when(can_move_down, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "qp-gdn-{group_idx}-{v_idx}"
                                            )))
                                            .p(px(2.5))
                                            .rounded(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.reorder_waiting_queue_job(
                                                    &jid_dn,
                                                    &wait_ids_dn,
                                                    false,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::ArrowDown,
                                                11.0,
                                                Palette::muted(),
                                            )),
                                    )
                                }),
                        )
                    })
                    .into_any_element(),
            );

            // Col 3 slot: Target Recipe with tree connector
            let jid_sel_recipe = job.id.clone();
            if vis.recipe {
                recipe_slots.push(
                    div()
                        .id(SharedString::from(format!("qp-grec-{group_idx}-{v_idx}")))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(VARIANT_ROW_H))
                        .w(px(cols.recipe))
                        .overflow_hidden()
                        .bg(slot_bg)
                        .hover(|s| s.bg(Palette::surface_elevated()))
                        .cursor_pointer()
                        .when(!is_last, |d| d.border_b_1().border_color(Palette::border()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_job_id = Some(jid_sel_recipe.clone());
                            if let Some(rows) = this.active_rows() {
                                this.selected_job_index =
                                    rows.iter().position(|r| r.id == jid_sel_recipe);
                            }
                            this.sidebar_tab = SidebarTab::JobDetails;
                            this.sidebar_open = true;
                            this.ensure_detail_job_loaded(&jid_sel_recipe, cx);
                            this.sync_inline_preview_for_selected(cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(13.0))
                                .text_color(Palette::muted())
                                .opacity(0.65)
                                .child(if is_last { "└" } else { "├" }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(recipe_summary(job)),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(format!("→ {}", dest_file_name(job))),
                                ),
                        )
                        .into_any_element(),
                );
            }

            // Col 5 slot: Compression & Output + Status + Actions
            let row_prog = self.active_progresses.get(&job.id).cloned().or_else(|| {
                self.active_progress
                    .as_ref()
                    .filter(|p| p.job_id == job.id)
                    .cloned()
            });
            let (br_main, br_sub, br_col, _) = compute_bitrate_diff_parts(job, row_prog.as_ref());
            let known_out = known_output_bytes(job);
            let show_inline_err = (matches!(
                job.status,
                JobStatus::Failed
                    | JobStatus::NeedsAttention
                    | JobStatus::Interrupted
                    | JobStatus::BelowSavingsTarget
            ) || (job.status == JobStatus::Canceled
                && job.status_reason.as_deref() != Some("Not selected")))
                && known_out == 0
                && row_prog.is_none()
                && (job.error_message.is_some()
                    || job.status_reason.is_some()
                    || job.diagnostics.is_some());
            let err_is_failure = matches!(job.status, JobStatus::Failed | JobStatus::NeedsAttention);
            let err_msg_short = if show_inline_err {
                job.error_message
                    .as_deref()
                    .or(job.status_reason.as_deref())
                    .unwrap_or(status_label_str(job.status))
                    .to_string()
            } else {
                String::new()
            };
            let has_log_content = job
                .diagnostics
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
                || job
                    .plan
                    .as_ref()
                    .is_some_and(|p| !p.printable_command.is_empty());
            let log_open = self.queue_ui.open_log_job_ids.contains(&job.id);
            if log_open && has_log_content {
                let diag_tail = job
                    .diagnostics
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        let lines: Vec<&str> = s.lines().collect();
                        let start = lines.len().saturating_sub(80);
                        lines[start..].join("\n")
                    });
                let cmd_opt = job
                    .plan
                    .as_ref()
                    .map(|p| p.printable_command.clone())
                    .filter(|c| !c.is_empty());
                let jid_close_log = job.id.clone();
                open_log_panels.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .px(px(14.0))
                        .py(px(8.0))
                        .bg(Palette::canvas())
                        .border_b_1()
                        .border_color(Palette::border())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::muted())
                                        .child(format!(
                                            "FFmpeg Log · #{} {}",
                                            row_i + 1,
                                            recipe_summary(job)
                                        )),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "qp-glog-close-{group_idx}-{v_idx}"
                                        )))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.queue_ui.open_log_job_ids.remove(&jid_close_log);
                                            cx.notify();
                                        }))
                                        .child("Hide Log"),
                                ),
                        )
                        .when_some(cmd_opt, |d, cmd| {
                            d.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(Palette::muted())
                                    .child(cmd),
                            )
                        })
                        .when_some(diag_tail, |d, tail| {
                            d.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(Palette::text())
                                    .child(tail),
                            )
                        })
                        .into_any_element(),
                );
            }

            let (comp_main, comp_sub, comp_col) = if job.status == JobStatus::Completed
                && known_out > 0
            {
                let ratio_warn = job.input_bytes > 0 && known_out > job.input_bytes;
                let time_s = fmt_encode_time(job.encode_elapsed_secs);
                let detail = if !time_s.is_empty() {
                    format!("Out {} · {time_s}", format_bytes_pub(known_out))
                } else {
                    format!("Out {}", format_bytes_pub(known_out))
                };
                (
                    fmt_ratio(job.input_bytes, known_out),
                    detail,
                    if ratio_warn {
                        Palette::warn()
                    } else {
                        Palette::ok()
                    },
                )
            } else if let Some(ref p) = row_prog {
                let ratio = p.est_final_ratio.filter(|r| *r > 0.0);
                let saved = ratio.map(|r| ((1.0 - 1.0 / r) * 100.0).round() as i64);
                let lbl = match (ratio, saved) {
                    (Some(r), Some(s)) => {
                        let delta = if s >= 0 {
                            format!("{s}% smaller")
                        } else {
                            format!("+{}% larger", -s)
                        };
                        format!("{r:.2}:1 · {delta}")
                    }
                    _ => "Estimating…".to_string(),
                };
                let detail = format!(
                    "Now {} · ETA {}",
                    if p.bytes_written > 0 {
                        format_bytes_pub(p.bytes_written)
                    } else {
                        "0 B".to_string()
                    },
                    p.eta_secs.map(fmt_dur).unwrap_or_else(|| "—".to_string())
                );
                let col = if saved.is_some_and(|s| s < 0) {
                    Palette::warn()
                } else {
                    Palette::accent_text()
                };
                (lbl, detail, col)
            } else if known_out > 0 {
                let time_s = fmt_encode_time(job.encode_elapsed_secs);
                let detail = if !time_s.is_empty() {
                    format!("Out {} · {time_s}", format_bytes_pub(known_out))
                } else {
                    format!("Out {}", format_bytes_pub(known_out))
                };
                (fmt_ratio(job.input_bytes, known_out), detail, Palette::warn())
            } else if matches!(
                job.status,
                JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
            ) {
                ("Starting…".to_string(), String::new(), Palette::muted())
            } else {
                ("—".to_string(), String::new(), Palette::muted())
            };

            let is_suspended = job.status == JobStatus::Encoding
                && self
                    .meta
                    .as_ref()
                    .is_some_and(|m| m.suspended_job_ids.iter().any(|id| id == &job.id));
            let live_bar: Option<(f32, String)> = if is_suspended {
                None
            } else {
                row_prog.as_ref().map(|p| {
                    let dur = p
                        .duration_secs
                        .or_else(|| job.probe.as_ref().and_then(|pr| pr.format.duration_secs))
                        .unwrap_or(1.0)
                        .max(0.1);
                    let pct = ((p.out_time_secs / dur) * 100.0).clamp(0.0, 100.0);
                    let mut parts = vec![format!("{pct:.1}%")];
                    if let Some(sp) = p.speed {
                        parts.push(format!("{sp:.2}x"));
                    }
                    if let Some(eta) = p.eta_secs {
                        parts.push(format!("ETA {}", fmt_dur(eta)));
                    }
                    ((pct / 100.0) as f32, parts.join(" · "))
                })
            };
            let (st_lbl, st_bg, st_fg) = if job.status == JobStatus::Completed {
                ("Done", Palette::ok_soft(), Palette::ok())
            } else if is_suspended {
                ("Suspended", Palette::warn_soft(), Palette::warn())
            } else if is_busy {
                (
                    status_label_str(job.status),
                    Palette::accent_soft(),
                    Palette::accent_text(),
                )
            } else if is_waiting {
                if tab_is_paused {
                    ("Paused", Palette::warn_soft(), Palette::warn())
                } else {
                    ("Queued", Palette::accent_soft(), Palette::accent_text())
                }
            } else if job.status == JobStatus::Failed {
                ("Failed", Palette::danger_soft(), Palette::danger())
            } else if matches!(
                job.status,
                JobStatus::NeedsAttention
                    | JobStatus::Interrupted
                    | JobStatus::BelowSavingsTarget
                    | JobStatus::Canceled
            ) {
                (
                    status_label_str(job.status),
                    Palette::warn_soft(),
                    Palette::warn(),
                )
            } else {
                (
                    status_label_str(job.status),
                    Palette::surface_elevated(),
                    Palette::muted(),
                )
            };

            let can_delta_inline = !job.source_path.starts_with("mock://")
                && (job.status == JobStatus::Encoding
                    || (job.status == JobStatus::Completed
                        && job.cleanup_outcome != CleanupOutcome::Trashed
                        && !job.destination_path.is_empty()
                        && job.destination_path != job.source_path)
                    || (matches!(
                        job.status,
                        JobStatus::Canceled | JobStatus::Interrupted | JobStatus::Failed
                    ) && job
                        .staged_path
                        .as_deref()
                        .is_some_and(|p| !p.is_empty())));
            let can_replace_orig = job.status == JobStatus::Completed
                && job.cleanup_outcome != CleanupOutcome::Trashed
                && !job.destination_path.is_empty()
                && job.destination_path != job.source_path;
            let src_trimmed = job.source_path.trim();
            let replaced_sibling = replaced_by_source
                .get(src_trimmed)
                .filter(|(rid, _)| rid != &job.id)
                .cloned();
            let is_larger_than_original =
                known_out > 0 && job.input_bytes > 0 && known_out > job.input_bytes;

            let mut overflow_items: Vec<(String, String, bool)> = Vec::new();
            if job.status == JobStatus::Completed {
                if !job.destination_path.is_empty() && !job.source_path.starts_with("mock://") {
                    overflow_items.push((
                        "reveal-output".to_string(),
                        "Reveal Output".to_string(),
                        false,
                    ));
                }
                overflow_items.push((
                    "requeue".to_string(),
                    "Re-queue with current setup".to_string(),
                    false,
                ));
                if can_replace_orig {
                    overflow_items.push((
                        "delete-output-trash".to_string(),
                        "Delete Output (Move to Trash)".to_string(),
                        true,
                    ));
                }
                overflow_items.push((
                    "remove".to_string(),
                    "Remove from Queue (Keep File)".to_string(),
                    true,
                ));
            } else {
                if job.status == JobStatus::Failed && !recoverable && !job.recipe.tolerant_decode {
                    overflow_items.push((
                        "retry-tolerant".to_string(),
                        "Retry Tolerant".to_string(),
                        false,
                    ));
                }
                overflow_items.push((
                    "requeue".to_string(),
                    "Re-queue with current setup".to_string(),
                    false,
                ));
                if !is_busy {
                    overflow_items.push((
                        "remove".to_string(),
                        "Remove from Queue".to_string(),
                        true,
                    ));
                }
            }

            let jid_sel_right = job.id.clone();
            let jid_log_toggle = job.id.clone();
            let jid_delta = job.id.clone();
            let jid_stop = job.id.clone();
            let jid_retry = job.id.clone();
            let jid_retry_r = job.id.clone();
            let jid_replace = job.id.clone();
            let jid_replace_name = job_file_name(job).to_string();
            let jid_replace_dest = dest_file_name(job).to_string();
            let jid_replace_in = job.input_bytes;
            let jid_replace_out = known_out;
            let jid_resolve = job.id.clone();
            let jid_menu_toggle = job.id.clone();
            let jid_menu_job = job.clone();

            right_slots.push(
                div()
                    .id(SharedString::from(format!("qp-gright-{group_idx}-{v_idx}")))
                    .flex()
                    .items_center()
                    .h(px(VARIANT_ROW_H))
                    .gap(px(6.0))
                    .bg(slot_bg)
                    .hover(|s| s.bg(Palette::surface_elevated()))
                    .cursor_pointer()
                    .when(!is_last, |d| d.border_b_1().border_color(Palette::border()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.queue_ui.open_menu_job_id = None;
                        this.selected_job_id = Some(jid_sel_right.clone());
                        if let Some(rows) = this.active_rows() {
                            this.selected_job_index =
                                rows.iter().position(|r| r.id == jid_sel_right);
                        }
                        this.sidebar_tab = SidebarTab::JobDetails;
                        this.sidebar_open = true;
                        this.ensure_detail_job_loaded(&jid_sel_right, cx);
                        this.sync_inline_preview_for_selected(cx);
                        cx.notify();
                    }))
                    // Compression & Output
                    .when(vis.compression, |el| {
                        el.child(
                            div()
                                .w(px(cols.compression))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(if show_inline_err {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if err_is_failure {
                                                    Palette::danger()
                                                } else {
                                                    Palette::warn()
                                                })
                                                .truncate()
                                                .child(err_msg_short),
                                        )
                                        .when(has_log_content, |d| {
                                            d.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "qp-glog-{group_idx}-{v_idx}"
                                                    )))
                                                    .flex_shrink_0()
                                                    .px(px(5.0))
                                                    .py(px(1.5))
                                                    .rounded(px(4.5))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .text_size(px(10.0))
                                                    .text_color(Palette::muted())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        if this
                                                            .queue_ui
                                                            .open_log_job_ids
                                                            .contains(&jid_log_toggle)
                                                        {
                                                            this.queue_ui
                                                                .open_log_job_ids
                                                                .remove(&jid_log_toggle);
                                                        } else {
                                                            this.queue_ui
                                                                .open_log_job_ids
                                                                .insert(jid_log_toggle.clone());
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(if log_open { ">_ Hide" } else { ">_ Log" }),
                                            )
                                        })
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(comp_col)
                                                        .truncate()
                                                        .child(comp_main),
                                                )
                                                .when(is_best, |d| {
                                                    d.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px(px(5.0))
                                                            .py(px(0.5))
                                                            .rounded(px(4.5))
                                                            .bg(Palette::ok_soft())
                                                            .border_1()
                                                            .border_color(Palette::ok().opacity(0.5))
                                                            .text_size(px(9.5))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(Palette::ok())
                                                            .child("BEST"),
                                                    )
                                                }),
                                        )
                                        .when(!comp_sub.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::muted())
                                                    .truncate()
                                                    .child(comp_sub),
                                            )
                                        })
                                        .into_any_element()
                                }),
                        )
                    })
                    // Bitrate Δ
                    .when(vis.bitrate, |el| {
                        el.child(
                            div()
                                .w(px(cols.bitrate))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(br_col)
                                        .truncate()
                                        .child(br_main),
                                )
                                .when(!br_sub.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(br_sub),
                                    )
                                }),
                        )
                    })
                    // Status
                    .when(vis.status, |el| {
                        el.child(
                            div()
                                .w(px(cols.status))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(if let Some((frac, summary_txt)) = live_bar {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .w_full()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_text())
                                                .truncate()
                                                .child(summary_txt),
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
                                                        .w(relative(frac))
                                                        .rounded_full()
                                                        .bg(Palette::accent()),
                                                ),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(st_bg)
                                        .text_xs()
                                        .text_color(st_fg)
                                        .child(st_lbl)
                                        .into_any_element()
                                }),
                        )
                    })
                    // Actions
                    .child(
                        div()
                            .w(px(cols.actions))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(5.0))
                            .when(can_delta_inline, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "qp-gdelta-{group_idx}-{v_idx}"
                                        )))
                                        .px(px(7.0))
                                        .py(px(2.5))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .border_1()
                                        .border_color(Palette::accent_border())
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.open_preview_compare_for_job(&jid_delta, cx);
                                        }))
                                        .child("Delta"),
                                )
                            })
                            .when(job.status != JobStatus::Completed && recoverable, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "qp-gres-{group_idx}-{v_idx}"
                                        )))
                                        .px(px(7.0))
                                        .py(px(2.5))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent())
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_fg())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.open_batch_resolve_modal(
                                                vec![jid_resolve.clone()],
                                                cx,
                                            );
                                        }))
                                        .child("Resolve…"),
                                )
                            })
                            .when(is_stoppable, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "qp-gstop-{group_idx}-{v_idx}"
                                        )))
                                        .px(px(7.0))
                                        .py(px(2.5))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .text_size(px(10.5))
                                        .text_color(Palette::danger())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if let Err(e) = this.backend.cancel_job_file(&jid_stop)
                                            {
                                                this.set_error(e);
                                            } else {
                                                this.reload_active_queue_data(cx);
                                            }
                                            cx.notify();
                                        }))
                                        .child("Stop"),
                                )
                            })
                            .when(
                                !recoverable
                                    && matches!(
                                        job.status,
                                        JobStatus::Failed
                                            | JobStatus::Interrupted
                                            | JobStatus::Canceled
                                            | JobStatus::NeedsAttention
                                    ),
                                |d| {
                                    let retry_id = if can_delta_inline {
                                        jid_retry_r
                                    } else {
                                        jid_retry
                                    };
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "qp-gret-{group_idx}-{v_idx}"
                                            )))
                                            .px(px(7.0))
                                            .py(px(2.5))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_size(px(10.5))
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                match this
                                                    .backend
                                                    .retry_jobs(std::slice::from_ref(&retry_id))
                                                {
                                                    Ok(_) => this.reload_active_queue_data(cx),
                                                    Err(e) => this.set_error(e),
                                                }
                                                cx.notify();
                                            }))
                                            .child("Retry"),
                                    )
                                },
                            )
                            .when(job.status == JobStatus::Completed && can_replace_orig, |d| {
                                if let Some((target_id, target_rank)) = replaced_sibling {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "qp-gjmp-{group_idx}-{v_idx}"
                                            )))
                                            .px(px(7.0))
                                            .py(px(2.5))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .bg(Palette::warn_soft())
                                            .border_1()
                                            .border_color(Palette::warn())
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::warn())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.selected_job_id = Some(target_id.clone());
                                                this.sidebar_tab = SidebarTab::JobDetails;
                                                this.sidebar_open = true;
                                                this.ensure_detail_job_loaded(&target_id, cx);
                                                cx.notify();
                                            }))
                                            .child(format!("Replaced #{target_rank} ↗")),
                                    )
                                } else {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "qp-grep-{group_idx}-{v_idx}"
                                            )))
                                            .px(px(7.0))
                                            .py(px(2.5))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .bg(if is_larger_than_original {
                                                Palette::warn().opacity(0.14)
                                            } else {
                                                Palette::accent_soft()
                                            })
                                            .border_1()
                                            .border_color(if is_larger_than_original {
                                                Palette::warn().opacity(0.5)
                                            } else {
                                                Palette::accent_border()
                                            })
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if is_larger_than_original {
                                                Palette::warn()
                                            } else {
                                                Palette::accent_text()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.request_replace_original_for_job(
                                                    jid_replace.clone(),
                                                    jid_replace_name.clone(),
                                                    jid_replace_dest.clone(),
                                                    jid_replace_in,
                                                    jid_replace_out,
                                                    false,
                                                    cx,
                                                );
                                            }))
                                            .child("Replace"),
                                    )
                                }
                            })
                            .when(!overflow_items.is_empty(), |d| {
                                d.child(
                                    div()
                                        .relative()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "qp-gmenu-{group_idx}-{v_idx}"
                                                )))
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if this.queue_ui.open_menu_job_id.as_deref()
                                                        == Some(jid_menu_toggle.as_str())
                                                    {
                                                        this.queue_ui.open_menu_job_id = None;
                                                    } else {
                                                        this.queue_ui.open_menu_job_id =
                                                            Some(jid_menu_toggle.clone());
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("⋯"),
                                        )
                                        .when(menu_open, |m| {
                                            let job_for_menu = jid_menu_job.clone();
                                            m.child(
                                                deferred(
                                                    dropdown_menu_surface(216.0)
                                                        .absolute()
                                                        .top(px(26.0))
                                                        .right_0()
                                                        .children(overflow_items.into_iter().map(
                                                            |(act_id, act_lbl, is_danger)| {
                                                                let j_clone = job_for_menu.clone();
                                                                div()
                                                                    .id(SharedString::from(format!(
                                                                        "qp-gm-{group_idx}-{v_idx}-{act_id}"
                                                                    )))
                                                                    .px(px(8.0))
                                                                    .py(px(5.0))
                                                                    .rounded(px(6.0))
                                                                    .cursor_pointer()
                                                                    .text_xs()
                                                                    .text_color(if is_danger {
                                                                        Palette::danger()
                                                                    } else {
                                                                        Palette::text()
                                                                    })
                                                                    .hover(|s| {
                                                                        s.bg(Palette::hover_bg())
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            cx.stop_propagation();
                                                                            this.queue_ui
                                                                                .open_menu_job_id =
                                                                                None;
                                                                            this.handle_queue_row_overflow_action(
                                                                                &j_clone,
                                                                                &act_id,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child(act_lbl)
                                                            },
                                                        )),
                                                )
                                                .with_priority(3),
                                            )
                                        }),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }

        let selectable_for_link = summary.selectable_ids.clone();
        let all_sel_link = summary.all_checked;

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(
                div()
                    .id(SharedString::from(format!("qp-source-group-{group_idx}")))
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .w_full()
                    .px(px(10.0))
                    .gap(px(6.0))
                    .bg(Palette::surface())
                    .border_b_1()
                    .border_color(Palette::border_strong())
                    // Col 1: Stacked checkbox + rank
                    .child(div().flex().flex_col().flex_shrink_0().children(left_slots))
                    // Col 2: Merged Video cell
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w(px(cols.video))
                            .items_start()
                            .gap(px(7.0))
                            .py(px(10.0))
                            .pr(px(8.0))
                            .border_r_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .id(SharedString::from(format!("qp-grp-chev-{group_idx}")))
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let set = this
                                            .queue_ui
                                            .collapsed_source_groups_by_tab
                                            .entry(qid_toggle.clone())
                                            .or_default();
                                        set.insert(key_toggle.clone());
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::ChevronDown,
                                        13.0,
                                        Palette::muted(),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(Palette::text())
                                                    .truncate()
                                                    .child(file_name),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(3.5))
                                                    .h(px(19.0))
                                                    .px(px(6.0))
                                                    .rounded(px(5.5))
                                                    .flex_shrink_0()
                                                    .bg(Palette::ok_soft())
                                                    .border_1()
                                                    .border_color(Palette::ok().opacity(0.45))
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(Palette::ok())
                                                    .child(lucide_icon(
                                                        IconName::Layers,
                                                        10.5,
                                                        Palette::ok(),
                                                    ))
                                                    .child(format!("{group_count}")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(media_str),
                                    )
                                    .when(!selectable_for_link.is_empty(), |d| {
                                        let lbl = if all_sel_link {
                                            format!("Deselect all {group_count}")
                                        } else {
                                            format!("Select all {group_count}")
                                        };
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "qp-grp-selall-{group_idx}"
                                                )))
                                                .mt(px(2.0))
                                                .cursor_pointer()
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .underline()
                                                .hover(|s| s.text_color(Palette::text()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if all_sel_link {
                                                        for id in &selectable_for_link {
                                                            this.queue_checked_ids.remove(id);
                                                        }
                                                    } else {
                                                        for id in &selectable_for_link {
                                                            this.queue_checked_ids
                                                                .insert(id.clone());
                                                        }
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(lbl),
                                        )
                                    })
                                    .when(summary.completed_count >= 2, |d| {
                                        let cmp_cnt = summary.completed_count;
                                        d.child(
                                            div()
                                                .flex()
                                                .mt(px(4.0))
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "qp-grp-cmp-{group_idx}"
                                                        )))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(5.0))
                                                        .px(px(9.0))
                                                        .py(px(4.0))
                                                        .rounded(px(6.5))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border_strong())
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                if !qid_compare.is_empty()
                                                                    && !src_compare.is_empty()
                                                                {
                                                                    this.queue_ui
                                                                        .same_video_filter_by_tab
                                                                        .insert(
                                                                            qid_compare.clone(),
                                                                            src_compare.clone(),
                                                                        );
                                                                    this.queue_ui
                                                                        .multi_codec_include_decided =
                                                                        true;
                                                                    this.set_active_queue_page_filter(
                                                                        "actionable",
                                                                    );
                                                                    this.set_active_actionable_subfilter(
                                                                        "multi_codec",
                                                                    );
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child(lucide_icon(
                                                            IconName::Columns2,
                                                            12.0,
                                                            Palette::ok(),
                                                        ))
                                                        .child(format!("Compare ({cmp_cnt})")),
                                                ),
                                        )
                                    }),
                            ),
                    )
                    // Col 3: Stacked Target Recipe
                    .when(vis.recipe, |el| {
                        el.child(
                            div()
                                .w(px(cols.recipe))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .children(recipe_slots),
                        )
                    })
                    // Col 4: Merged Source size (vertically centered)
                    .when(vis.source, |el| {
                        el.child(
                            div()
                                .w(px(cols.source))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_end()
                                .px(px(4.0))
                                .border_l_1()
                                .border_r_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(source_size_str),
                        )
                    })
                    // Col 5: Stacked Compression + Status + Actions
                    .child(div().flex().flex_col().flex_shrink_0().children(right_slots)),
            )
            .children(open_log_panels)
            .into_any_element()
    }

    fn render_multi_codec_groups(
        &self,
        groups: &[(String, Vec<JobRecord>, bool)],
        all_group_count: usize,
        include_decided: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let queue_id = self.active_queue_id();
        let mut ordered_jobs: Vec<&JobRecord> = self
            .queue_ui
            .queued_jobs_cache
            .get(&queue_id)
            .into_iter()
            .flat_map(|jobs| jobs.iter())
            .filter(|job| is_queued_job_record(job))
            .collect();
        ordered_jobs.sort_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.id.cmp(&b.id))
        });
        let run_order: HashMap<&str, usize> = ordered_jobs
            .iter()
            .enumerate()
            .map(|(index, job)| (job.id.as_str(), index + 1))
            .collect();
        if groups.is_empty() {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .p(px(24.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(if all_group_count == 0 {
                            "No files with multiple codecs yet"
                        } else {
                            "All multiple-codec files are decided"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(if all_group_count == 0 {
                            "Re-queue a video with a different encoding setup to compare its outputs here."
                        } else {
                            "Turn on \"Include decided\" above to view files you have already replaced."
                        }),
                )
                .when(all_group_count > 0 && !include_decided, |d| {
                    d.child(
                        div()
                            .id("qp-mc-empty-show-decided")
                            .mt(px(4.0))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::text())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.queue_ui.multi_codec_include_decided = true;
                                cx.notify();
                            }))
                            .child(format!("Include decided ({all_group_count})")),
                    )
                })
                .into_any_element();
        }

        let selected_id = self.selected_job_id.clone();
        let mut group_els: Vec<AnyElement> = Vec::with_capacity(groups.len());
        for (g_idx, (_, jobs, decided)) in groups.iter().enumerate() {
            let Some(first) = jobs.first() else {
                continue;
            };
            let file_name = job_file_name(first).to_string();
            let src_meta = format_bytes_pub(first.input_bytes);
            let decided = *decided;

            let mut format_rows: Vec<AnyElement> = Vec::with_capacity(jobs.len());
            for (f_idx, job) in jobs.iter().enumerate() {
                let has_pending_sibling = jobs.iter().any(|candidate| {
                    candidate.id != job.id
                        && matches!(
                            candidate.status,
                            JobStatus::Queued
                                | JobStatus::Ready
                                | JobStatus::Probing
                                | JobStatus::Encoding
                                | JobStatus::Verifying
                                | JobStatus::Publishing
                        )
                });
                let recipe_lbl = recipe_summary(job);
                let run_rank = run_order.get(job.id.as_str()).copied().unwrap_or(0);
                let dest_name = std::path::Path::new(&job.destination_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&job.destination_path)
                    .to_string();
                let out_bytes = job.output_bytes.or(job.staged_bytes).unwrap_or(0);
                let is_larger = out_bytes > 0 && job.input_bytes > 0 && out_bytes > job.input_bytes;
                let is_this_replaced = job.status == JobStatus::Completed
                    && (job.cleanup_outcome == CleanupOutcome::Trashed
                        || job.output_mode == crate::models::OutputMode::ReplaceOriginal
                        || job.destination_path == job.source_path);
                let can_replace = job.status == JobStatus::Completed
                    && !is_this_replaced
                    && !job.destination_path.is_empty()
                    && job.destination_path != job.source_path;
                let is_selected = selected_id.as_deref() == Some(job.id.as_str());
                let jid_sel = job.id.clone();
                let jid_show = job.destination_path.clone();
                let jid_rep = job.id.clone();
                let rep_src_name = job_file_name(job).to_string();
                let rep_dest_name = dest_name.clone();
                let rep_in_bytes = job.input_bytes;
                let rep_out_bytes = out_bytes;
                let elapsed_str = {
                    let t = fmt_encode_time(job.encode_elapsed_secs);
                    (!t.is_empty()).then_some(t)
                };

                format_rows.push(
                    div()
                        .id(SharedString::from(format!("mc-row-{g_idx}-{f_idx}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(12.0))
                        .py(px(9.0))
                        .when(f_idx > 0, |d| {
                            d.border_t_1().border_color(Palette::border())
                        })
                        .when(is_selected, |d| d.bg(Palette::accent_soft()))
                        .hover(|s| s.bg(Palette::hover_bg()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_job_id = Some(jid_sel.clone());
                            this.sidebar_tab = SidebarTab::JobDetails;
                            this.sidebar_open = true;
                            this.ensure_detail_job_loaded(&jid_sel, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(format!("#{run_rank} · {recipe_lbl}")),
                                )
                                .when(!dest_name.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(format!("→ {dest_name}")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(if job.status == JobStatus::Completed && out_bytes > 0 {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if is_larger {
                                                    Palette::warn()
                                                } else {
                                                    Palette::ok()
                                                })
                                                .child(fmt_ratio(job.input_bytes, out_bytes)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .child(match elapsed_str {
                                                    Some(t) => format!(
                                                        "Done · Out {} · {t}",
                                                        format_bytes_pub(out_bytes)
                                                    ),
                                                    None => format!(
                                                        "Done · Out {}",
                                                        format_bytes_pub(out_bytes)
                                                    ),
                                                }),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(Palette::muted())
                                        .child(status_label_str(job.status))
                                        .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .when(
                                    job.status == JobStatus::Completed
                                        && !job.destination_path.is_empty(),
                                    |d| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "mc-show-{g_idx}-{f_idx}"
                                                )))
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_size(px(11.0))
                                                .text_color(Palette::text())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if let Err(e) =
                                                        this.backend.reveal_output(&jid_show)
                                                    {
                                                        this.set_error(e);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child("Show Output"),
                                        )
                                    },
                                )
                                .when(job.status == JobStatus::Completed, |d| {
                                    if is_this_replaced {
                                        d.child(
                                            div()
                                                .w(px(92.0))
                                                .flex()
                                                .justify_center()
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(6.0))
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .opacity(0.58)
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .child("Replaced"),
                                        )
                                    } else if can_replace && has_pending_sibling {
                                        d.child(
                                            div()
                                                .w(px(150.0))
                                                .flex()
                                                .justify_center()
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(6.0))
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .opacity(0.58)
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .child("Finish variants first"),
                                        )
                                    } else if can_replace {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "mc-rep-{g_idx}-{f_idx}"
                                                )))
                                                .w(px(92.0))
                                                .flex()
                                                .justify_center()
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(if is_larger {
                                                    Palette::warn().opacity(0.14)
                                                } else if decided {
                                                    Palette::surface_elevated()
                                                } else {
                                                    Palette::accent_soft()
                                                })
                                                .border_1()
                                                .border_color(if is_larger {
                                                    Palette::warn().opacity(0.50)
                                                } else if decided {
                                                    Palette::border()
                                                } else {
                                                    Palette::accent_border()
                                                })
                                                .hover(move |s| {
                                                    s.bg(if is_larger {
                                                        Palette::warn().opacity(0.24)
                                                    } else {
                                                        Palette::hover_bg()
                                                    })
                                                })
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if is_larger {
                                                    Palette::warn()
                                                } else if decided {
                                                    Palette::text()
                                                } else {
                                                    Palette::accent_text()
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.request_replace_original_for_job(
                                                        jid_rep.clone(),
                                                        rep_src_name.clone(),
                                                        rep_dest_name.clone(),
                                                        rep_in_bytes,
                                                        rep_out_bytes,
                                                        false,
                                                        cx,
                                                    );
                                                }))
                                                .child(if decided {
                                                    "Use This"
                                                } else {
                                                    "Replace"
                                                }),
                                        )
                                    } else {
                                        d
                                    }
                                }),
                        )
                        .into_any_element(),
                );
            }

            group_els.push(
                div()
                    .id(SharedString::from(format!("mc-group-{g_idx}")))
                    .flex()
                    .flex_col()
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .px(px(12.0))
                            .py(px(8.0))
                            .bg(Palette::surface_elevated())
                            .border_b_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .truncate()
                                            .child(file_name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .flex_shrink_0()
                                            .child(src_meta),
                                    ),
                            )
                            .when(decided, |d| {
                                let unused_ids: Vec<String> = jobs
                                    .iter()
                                    .filter(|j| {
                                        j.status == JobStatus::Completed
                                            && j.cleanup_outcome != CleanupOutcome::Trashed
                                            && !j.destination_path.is_empty()
                                            && j.destination_path != j.source_path
                                    })
                                    .map(|j| j.id.clone())
                                    .collect();
                                let unused_count = unused_ids.len();
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .when(unused_count > 0, |row| {
                                            let clean_ids = unused_ids.clone();
                                            row.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "mc-clean-unused-{g_idx}"
                                                    )))
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .border_1()
                                                    .border_color(Palette::danger().opacity(0.45))
                                                    .bg(Palette::danger().opacity(0.08))
                                                    .hover(|s| s.bg(Palette::danger().opacity(0.16)))
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::danger())
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            match this
                                                                .backend
                                                                .delete_job_outputs(&clean_ids, true)
                                                            {
                                                                Ok(outcomes) => {
                                                                    let ok = outcomes
                                                                        .iter()
                                                                        .filter(|(_, r)| r.is_ok())
                                                                        .count();
                                                                    this.set_status(format!(
                                                                        "Moved {ok} unused sibling output(s) to Trash."
                                                                    ));
                                                                    this.reload_active_queue_data(cx);
                                                                }
                                                                Err(e) => this.set_error(e),
                                                            }
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(format!(
                                                        "Clean Up {unused_count} Unused (Trash)"
                                                    )),
                                            )
                                        })
                                        .child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(999.0))
                                                .bg(Palette::ok().opacity(0.16))
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::ok())
                                                .child("Decided"),
                                        ),
                                )
                            }),
                    )
                    .children(format_rows)
                    .into_any_element(),
            );
        }

        div()
            .id("qp-mc-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(10.0))
            .pb(px(12.0))
            .children(group_els)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fmt_ratio, sort_queue_for_execution, is_noticeably_larger_job,
        parse_actionable_subfilter_key, parse_filter_key, QueuePageColWidths, QueuePageVisibleCols,
    };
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
        let grouped_ids: Vec<String> = super::group_queue_jobs_by_source(input.clone())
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
        let summary = super::summarize_source_group(&jobs, &checked);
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
}
