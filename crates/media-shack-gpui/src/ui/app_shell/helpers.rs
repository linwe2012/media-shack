use crate::backend::Backend;
use crate::db::JobRowSummary;
use crate::models::{JobStatus, TabType};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::*;
use std::collections::HashSet;

pub(super) struct ShellTooltip {
    text: SharedString,
}

impl Render for ShellTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(280.0))
            .px(px(9.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .bg(Palette::surface_elevated())
            .border_1()
            .border_color(Palette::border_strong())
            .shadow_md()
            .text_xs()
            .text_color(Palette::text())
            .child(self.text.clone())
    }
}

pub(in crate::ui) fn shell_tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text: SharedString = text.into();
    move |_window, cx| cx.new(|_| ShellTooltip { text: text.clone() }).into()
}

#[cfg(test)]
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

pub(in crate::ui) fn format_bytes_pub(bytes: u64) -> String {
    format_bytes(bytes)
}

pub(in crate::ui) fn format_duration_pub(secs: Option<f64>) -> String {
    format_duration(secs)
}

/// Cap active FFmpeg encoding progress below 100% (`[0.0, 99.0]`) so a job never
/// reports 100% while FFmpeg is still flushing, muxing, verifying, or publishing.
pub(in crate::ui) fn encoding_progress_pct(out_time_secs: f64, duration_secs: f64) -> f64 {
    if !duration_secs.is_finite()
        || duration_secs <= 0.0
        || !out_time_secs.is_finite()
        || out_time_secs <= 0.0
    {
        return 0.0;
    }
    ((out_time_secs / duration_secs) * 100.0).clamp(0.0, 99.0)
}

pub(super) fn mode_icon_name(mode: TabType) -> IconName {
    match mode {
        TabType::Explore => IconName::Search,
        TabType::Encode => IconName::Zap,
        TabType::Edit => IconName::Scissors,
        TabType::Organize => IconName::FolderOpen,
        TabType::Repair => IconName::Wrench,
        TabType::Playground => IconName::FlaskConical,
    }
}

pub(super) fn mode_accent_color(mode: TabType) -> Rgba {
    if Palette::is_high_contrast() {
        return Palette::accent_text();
    }
    if Palette::is_light() {
        return match mode {
            TabType::Explore => rgb(0x0284C7),
            TabType::Encode => rgb(0x059669),
            TabType::Edit => rgb(0x7C3AED),
            TabType::Organize => rgb(0xB45309),
            TabType::Repair => rgb(0xE11D48),
            TabType::Playground => rgb(0xDB2777),
        };
    }
    match mode {
        TabType::Explore => rgb(0x38BDF8),
        TabType::Encode => rgb(0x34D399),
        TabType::Edit => rgb(0xA78BFA),
        TabType::Organize => rgb(0xFBBF24),
        TabType::Repair => rgb(0xFB7185),
        TabType::Playground => rgb(0xF472B6),
    }
}

pub(super) fn mode_full_label(mode: TabType) -> &'static str {
    match mode {
        TabType::Explore => "Explore & Triage",
        TabType::Encode => "Transcode Queue",
        TabType::Edit => "Edit Videos",
        TabType::Organize => "Organize & Deduplicate",
        TabType::Repair => "Repair Videos",
        TabType::Playground => "Transcode Playground",
    }
}

pub(super) fn format_duration(secs: Option<f64>) -> String {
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

pub(in crate::ui) fn format_bitrate(mbps: Option<f64>) -> String {
    match mbps {
        Some(v) if v >= 10.0 => format!("{v:.1} Mbps"),
        Some(v) if v > 0.0 => format!("{v:.2} Mbps"),
        _ => "—".to_string(),
    }
}

pub(super) fn format_compact_count(n: usize) -> String {
    if n >= 10_000 {
        format!("{}k", n / 1_000)
    } else {
        n.to_string()
    }
}

pub(in crate::ui) fn format_thousands(n: usize) -> String {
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

pub(super) fn status_label(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Listed => "Ready",
        JobStatus::Queued => "In Queue",
        JobStatus::Probing => "Probing",
        JobStatus::Ready => "In Queue",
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

pub(super) fn status_bg(status: JobStatus) -> Rgba {
    match status {
        JobStatus::Completed => Palette::ok_soft(),
        JobStatus::Queued | JobStatus::Ready => Palette::neutral_pill_bg(),
        JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing => {
            Palette::accent_soft()
        }
        JobStatus::Failed | JobStatus::NeedsAttention => Palette::danger_soft(),
        JobStatus::BelowSavingsTarget | JobStatus::Canceled | JobStatus::Interrupted => {
            Palette::warn_soft()
        }
        _ => Palette::surface_elevated(),
    }
}

pub(super) fn status_fg(status: JobStatus) -> Rgba {
    match status {
        JobStatus::Completed => Palette::ok(),
        JobStatus::Queued | JobStatus::Ready => Palette::neutral_pill_fg(),
        JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing => {
            Palette::accent_text()
        }
        JobStatus::Failed | JobStatus::NeedsAttention => Palette::danger(),
        JobStatus::BelowSavingsTarget | JobStatus::Canceled | JobStatus::Interrupted => {
            Palette::warn()
        }
        _ => Palette::muted(),
    }
}

pub(super) fn codec_pill_colors(codec: &str) -> (Rgba, Rgba) {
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

pub(super) fn stats_kpi_card(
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

pub(super) fn render_dist_chart_card(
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

pub(in crate::ui::app_shell) fn settings_tool_status_row(title: &str, sub: &str, badge: &str, ok: bool) -> impl IntoElement {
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
                .text_color(if ok { Palette::ok() } else { Palette::muted() })
                .child(badge.to_string()),
        )
}

pub(super) fn format_bytes(bytes: u64) -> String {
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

pub(super) fn extract_ffmpeg_short_version(raw: &str) -> Option<String> {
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
pub(super) fn apply_face_consent_toggle<FSet, FGet>(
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

/// Collects unique `(source_path, duration_secs)` pairs not already present in `cached_paths`.
pub(super) fn collect_uncached_poster_candidates<'a>(
    rows: impl IntoIterator<Item = &'a JobRowSummary>,
    cached_paths: &HashSet<String>,
) -> Vec<(String, Option<f64>)> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for job in rows {
        if job.source_path.is_empty()
            || job.source_path.starts_with("mock://")
            || cached_paths.contains(&job.source_path)
        {
            continue;
        }
        if seen.insert(job.source_path.clone()) {
            candidates.push((job.source_path.clone(), job.duration_secs));
        }
    }
    candidates
}

/// Runs a small batch of poster extractions concurrently on bounded scoped worker threads.
pub(super) fn warm_poster_batch_parallel(
    backend: &Backend,
    batch: Vec<(String, Option<f64>)>,
) -> Vec<(String, Result<std::path::PathBuf, String>)> {
    if batch.len() <= 1 {
        return batch
            .into_iter()
            .map(|(src, dur)| {
                let p = backend.warm_poster_for_source_result(&src, dur);
                (src, p)
            })
            .collect();
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = batch
            .into_iter()
            .map(|(src, dur)| {
                scope.spawn(move || {
                    let p = backend.warm_poster_for_source_result(&src, dur);
                    (src, p)
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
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

pub(super) fn poster_attempt_allowed(
    src: &str,
    errors: &std::collections::HashMap<String, String>,
    deadlines: &std::collections::HashMap<String, std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    !errors.contains_key(src) || deadlines.get(src).is_some_and(|until| now >= *until)
}
