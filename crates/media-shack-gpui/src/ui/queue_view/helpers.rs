use crate::models::{ContainerFormat, JobProgressEvent, JobRecord, JobStatus, PresetFamily, ProcessPriority, VideoCodec};
use crate::ui::app_shell::{format_bytes_pub, format_duration_pub};
use crate::ui::theme::Palette;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};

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

pub(super) fn is_publish_recoverable(j: &JobRecord) -> bool {
    if j.status == JobStatus::Canceled {
        return false;
    }
    j.staged_path.is_some()
        || matches!(
            j.error_stage.as_deref(),
            Some("publishing" | "confirm_replace")
        )
}

pub(super) fn is_noticeably_larger_job(j: &JobRecord, live_prog: Option<&JobProgressEvent>) -> bool {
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
pub(super) struct SavedPresetChoice {
    pub(super) id: String,
    pub(super) kind: &'static str, // "preset" | "profile"
    pub(super) name: String,
    pub(super) summary: String,
}

pub(super) fn recipe_label(recipe: &crate::models::EncodeRecipe) -> String {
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

pub(super) fn collect_saved_preset_retry_options(
    meta: Option<&crate::backend::UiMetaSnapshot>,
    current_recipe: &crate::models::EncodeRecipe,
) -> Vec<SavedPresetChoice> {
    let Some(meta) = meta else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in &meta.named_presets {
        if p.playground_only || &p.recipe == current_recipe {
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

pub(super) fn known_output_bytes(j: &JobRecord) -> u64 {
    j.output_bytes.or(j.staged_bytes).unwrap_or(0)
}

pub(super) fn error_group_key(j: &JobRecord) -> String {
    let stage = j.error_stage.as_deref().unwrap_or(j.status.as_str());
    let msg = j.error_message.as_deref().unwrap_or("").trim();
    format!("{stage}::{msg}")
}

pub(super) fn job_file_name(j: &JobRecord) -> &str {
    let p = if !j.source_rel_path.is_empty() {
        j.source_rel_path.as_str()
    } else {
        j.source_path.as_str()
    };
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

pub(super) fn dest_file_name(j: &JobRecord) -> &str {
    j.destination_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&j.destination_path)
}

pub(super) fn fmt_ratio(inp: u64, out: u64) -> String {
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

pub(super) fn fmt_dur(secs: f64) -> String {
    format_duration_pub(Some(secs))
}

pub(super) fn fmt_encode_time(secs: Option<f64>) -> String {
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

pub(super) fn codec_label(c: VideoCodec) -> &'static str {
    match c {
        VideoCodec::Hevc => "HEVC",
        VideoCodec::Av1 => "AV1",
    }
}

pub(super) fn container_label(c: ContainerFormat) -> &'static str {
    match c {
        ContainerFormat::Mp4 => "MP4",
        ContainerFormat::Mkv => "MKV",
    }
}

pub(super) fn recipe_summary(j: &JobRecord) -> String {
    let base = recipe_label(&j.recipe);
    if j.recipe.tolerant_decode {
        format!("{base} · Tolerant")
    } else {
        base
    }
}

pub(super) fn media_summary(j: &JobRecord) -> String {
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

pub(super) fn status_label_str(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Listed => "Ready",
        JobStatus::Queued => "In Queue",
        JobStatus::Probing => "Probing",
        JobStatus::Ready => "In Queue",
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

pub(super) fn priority_label(p: ProcessPriority) -> &'static str {
    match p {
        ProcessPriority::Background => "Low CPU (Background)",
        ProcessPriority::BelowNormal => "Quiet CPU (Below Normal)",
        ProcessPriority::Normal => "Normal CPU (Full Speed)",
    }
}

pub(super) fn priority_short_label(p: ProcessPriority) -> &'static str {
    match p {
        ProcessPriority::Background => "Low CPU",
        ProcessPriority::BelowNormal => "Quiet CPU",
        ProcessPriority::Normal => "Normal CPU",
    }
}

pub(super) fn parse_filter_key(s: &str) -> &'static str {
    match s {
        "active" => "active",
        "completed" => "completed",
        "actionable" | "undecided" | "multi_codec" => "actionable",
        "failed" => "failed",
        _ => "all",
    }
}

pub(super) fn parse_actionable_subfilter_key(s: &str) -> &'static str {
    match s {
        "multi_codec" => "multi_codec",
        _ => "undecided",
    }
}

pub(super) fn sort_queue_for_execution(jobs: &mut [JobRecord]) {
    jobs.sort_by(|a, b| {
        a.position
            .cmp(&b.position)
            .then_with(|| a.created_at.cmp(&b.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
}

pub(super) fn group_queue_job_indices_by_source(jobs: &[JobRecord]) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    let mut group_positions: HashMap<String, usize> = HashMap::new();
    for (job_index, job) in jobs.iter().enumerate() {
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
        groups[index].1.push(job_index);
    }
    groups
}

#[cfg(test)]
pub(super) fn group_queue_jobs_by_source(jobs: Vec<JobRecord>) -> Vec<(String, Vec<JobRecord>)> {
    group_queue_job_indices_by_source(&jobs)
        .into_iter()
        .map(|(key, indices)| {
            let grouped = indices.into_iter().map(|idx| jobs[idx].clone()).collect();
            (key, grouped)
        })
        .collect()
}

#[derive(Debug, Clone)]
pub(super) struct SourceGroupSummary {
    pub(super) best_job_id: Option<String>,
    pub(super) best_ratio_label: Option<String>,
    pub(super) best_output_size: Option<String>,
    pub(super) best_recipe_label: Option<String>,
    pub(super) best_bitrate_diff: Option<(String, String, bool)>,
    pub(super) best_is_larger: bool,
    pub(super) completed_count: usize,
    pub(super) done_count: usize,
    pub(super) active_count: usize,
    pub(super) queued_count: usize,
    pub(super) stopped_count: usize,
    pub(super) failed_count: usize,
    pub(super) selectable_ids: Vec<String>,
    pub(super) all_checked: bool,
    pub(super) some_checked: bool,
}

pub(super) fn fmt_bitrate_mbps(mbps: f64) -> String {
    if mbps >= 10.0 {
        format!("{mbps:.1} Mbps")
    } else if mbps >= 1.0 {
        format!("{mbps:.2} Mbps")
    } else {
        format!("{:.0} kbps", mbps * 1000.0)
    }
}

pub(super) fn job_input_bitrate_mbps(job: &JobRecord) -> Option<f64> {
    let dur = job
        .probe
        .as_ref()
        .and_then(|p| p.format.duration_secs)
        .filter(|d| *d > 0.0);
    // After replacing the original video, `job.probe` reflects the replaced (output) file
    // while `job.input_bytes` preserves the original input size. Compute original input
    // bitrate from `job.input_bytes / duration` whenever the job was replaced or probe size
    // no longer matches `job.input_bytes`.
    let is_replaced = job.cleanup_outcome == crate::models::CleanupOutcome::Trashed
        || job.output_mode == crate::models::OutputMode::ReplaceOriginal
        || (!job.destination_path.is_empty() && job.destination_path == job.source_path);
    let probe_size_mismatch = job
        .probe
        .as_ref()
        .and_then(|p| p.format.size_bytes)
        .is_some_and(|sb| {
            sb > 0
                && job.input_bytes > 0
                && sb.abs_diff(job.input_bytes) > (job.input_bytes / 100).max(1024)
        });
    if (is_replaced || probe_size_mismatch) && job.input_bytes > 0 {
        if let Some(d) = dur {
            return Some((job.input_bytes as f64 * 8.0) / (d * 1_000_000.0));
        }
    }
    if let Some(br) = job.probe.as_ref().and_then(|p| p.format.bit_rate) {
        if br > 0 {
            return Some(br as f64 / 1_000_000.0);
        }
    }
    if let Some(d) = dur {
        if job.input_bytes > 0 {
            return Some((job.input_bytes as f64 * 8.0) / (d * 1_000_000.0));
        }
    }
    None
}

pub(super) fn compute_bitrate_diff_parts(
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
        let is_larger = diff > 0.005;
        let sign = if is_larger {
            "+"
        } else if diff < -0.005 {
            "−"
        } else {
            ""
        };
        let prefix = if live { "~" } else { "" };
        let main = format!("{prefix}{sign}{}", fmt_bitrate_mbps(diff.abs()));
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

pub(super) fn summarize_source_group(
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

pub(super) fn job_content_duplicate_key(j: &JobRecord) -> Option<String> {
    let fp = j.source_fingerprint.as_ref()?;
    if let Some(full) = fp
        .full_blake3
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(format!("b3:{full}"));
    }
    let head = fp.head_hash.trim();
    if fp.size_bytes > 0 && !head.is_empty() {
        return Some(format!("hd:{}:{head}", fp.size_bytes));
    }
    None
}

pub(super) fn compute_duplicate_content_counts(jobs: &[JobRecord]) -> HashMap<String, usize> {
    let mut paths_by_key: HashMap<String, HashSet<String>> = HashMap::new();
    for job in jobs {
        let Some(key) = job_content_duplicate_key(job) else {
            continue;
        };
        let sp = job.source_path.trim().to_ascii_lowercase();
        if sp.is_empty() {
            continue;
        }
        paths_by_key.entry(key).or_default().insert(sp);
    }
    let mut counts = HashMap::new();
    for job in jobs {
        if let Some(key) = job_content_duplicate_key(job) {
            let distinct = paths_by_key.get(&key).map(|s| s.len()).unwrap_or(0);
            if distinct >= 2 {
                counts.insert(job.id.clone(), distinct);
            }
        }
    }
    counts
}

pub(super) fn reused_encode_source(job: &JobRecord) -> Option<&str> {
    let reason = job.status_reason.as_deref()?.trim();
    let rest = reason.strip_prefix("Reused encode from ")?.trim();
    if rest.is_empty() {
        Some("duplicate")
    } else {
        Some(rest)
    }
}

