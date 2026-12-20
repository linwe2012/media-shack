use crate::backend_ext::decode_image_bytes_to_render_image;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{choice_pill, modal_btn, modal_btn_when};
use crate::ui::theme::Palette;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use media_shack_core::app_service::duplicate_frames::DuplicateFrameTarget as Target;
use media_shack_core::duplicates::{DuplicateGroup, DuplicateMember};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QualityBadgeTone {
    Good,
    Warn,
    Danger,
    Neutral,
}

#[derive(Debug, Clone)]
pub(super) struct QualityBadge {
    pub label: String,
    pub tone: QualityBadgeTone,
}

#[derive(Debug, Clone)]
pub(super) struct DuplicateQualityScore {
    pub asset_id: String,
    pub score: u32,
    pub recommended: bool,
    pub badges: Vec<QualityBadge>,
}

#[derive(Debug, Clone)]
pub(super) struct ComparisonMatrixRow {
    pub label: &'static str,
    pub left: String,
    pub right: String,
    pub winner: Option<usize>,
}

fn fmt_dup_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn fmt_dup_duration(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn codec_rank(codec: Option<&str>) -> u32 {
    let c = codec.unwrap_or("").trim().to_ascii_uppercase();
    if c.contains("AV1") || c.contains("AV01") {
        5
    } else if c.contains("HEVC") || c.contains("H265") || c.contains("H.265") || c.contains("HVC1")
    {
        4
    } else if c.contains("PRORES") || c.contains("VP9") {
        3
    } else if c.contains("H264") || c.contains("H.264") || c.contains("AVC") {
        2
    } else if c.is_empty() {
        0
    } else {
        1
    }
}

pub(super) fn score_duplicate_members(members: &[DuplicateMember]) -> Vec<DuplicateQualityScore> {
    if members.is_empty() {
        return Vec::new();
    }
    let max_pixels = members
        .iter()
        .map(|m| m.entry.width.unwrap_or(0) as u64 * m.entry.height.unwrap_or(0) as u64)
        .max()
        .unwrap_or(0);
    let max_bitrate = members
        .iter()
        .filter_map(|m| m.entry.bitrate)
        .max()
        .unwrap_or(0);
    let min_size = members
        .iter()
        .map(|m| m.entry.size_bytes)
        .filter(|&s| s > 0)
        .min()
        .unwrap_or(0);
    let max_codec = members
        .iter()
        .map(|m| codec_rank(m.entry.video_codec.as_deref()))
        .max()
        .unwrap_or(0);

    let mut scores: Vec<DuplicateQualityScore> = members
        .iter()
        .map(|m| {
            let e = &m.entry;
            let pixels = e.width.unwrap_or(0) as u64 * e.height.unwrap_or(0) as u64;
            let c_rank = codec_rank(e.video_codec.as_deref());
            let mut pts: i32 = 30;
            let mut badges = Vec::new();

            if max_pixels > 0 && pixels > 0 {
                let ratio = (pixels as f64 / max_pixels as f64).clamp(0.0, 1.0);
                pts += (ratio * 30.0).round() as i32;
                if pixels == max_pixels && members.len() > 1 {
                    let res_lbl = match (e.width, e.height) {
                        (Some(w), Some(h)) if h >= 2160 || w >= 3840 => "4K+".to_string(),
                        (Some(w), Some(h)) => format!("{w}×{h}"),
                        _ => "Highest Res".to_string(),
                    };
                    badges.push(QualityBadge {
                        label: res_lbl,
                        tone: QualityBadgeTone::Good,
                    });
                }
            }

            if c_rank > 0 {
                pts += (c_rank * 4) as i32;
                if c_rank == max_codec && c_rank >= 4 {
                    badges.push(QualityBadge {
                        label: e
                            .video_codec
                            .as_deref()
                            .unwrap_or("Modern")
                            .to_ascii_uppercase(),
                        tone: QualityBadgeTone::Good,
                    });
                }
            }

            if max_bitrate > 0 {
                if let Some(br) = e.bitrate {
                    let ratio = (br as f64 / max_bitrate as f64).clamp(0.0, 1.0);
                    pts += (ratio * 10.0).round() as i32;
                }
            }

            match e.integrity_status.as_str() {
                "valid" => {
                    pts += 10;
                    badges.push(QualityBadge {
                        label: "Valid".to_string(),
                        tone: QualityBadgeTone::Good,
                    });
                }
                "corrupted" => {
                    pts -= 35;
                    badges.push(QualityBadge {
                        label: "Corrupted".to_string(),
                        tone: QualityBadgeTone::Danger,
                    });
                }
                _ => {}
            }

            if !e.is_online {
                pts -= 15;
                badges.push(QualityBadge {
                    label: "Offline".to_string(),
                    tone: QualityBadgeTone::Warn,
                });
            }

            if min_size > 0 && e.size_bytes == min_size && members.len() > 1 && pixels == max_pixels
            {
                pts += 4;
                badges.push(QualityBadge {
                    label: "Compact".to_string(),
                    tone: QualityBadgeTone::Neutral,
                });
            }

            if m.suggested_keep {
                pts += 3;
            }

            DuplicateQualityScore {
                asset_id: e.asset_id.clone(),
                score: pts.clamp(0, 100) as u32,
                recommended: false,
                badges,
            }
        })
        .collect();

    if let Some((best_idx, _)) = scores
        .iter()
        .enumerate()
        .max_by_key(|(idx, s)| (s.score, members[*idx].suggested_keep))
    {
        scores[best_idx].recommended = true;
    }

    scores
}

pub(super) fn build_comparison_matrix(
    a: &DuplicateMember,
    b: &DuplicateMember,
) -> Vec<ComparisonMatrixRow> {
    let ea = &a.entry;
    let eb = &b.entry;
    let mut rows = Vec::new();

    let res_str = |w: Option<u32>, h: Option<u32>| match (w, h) {
        (Some(w), Some(h)) if w > 0 && h > 0 => format!("{w}×{h}"),
        _ => "—".to_string(),
    };
    let px_a = ea.width.unwrap_or(0) as u64 * ea.height.unwrap_or(0) as u64;
    let px_b = eb.width.unwrap_or(0) as u64 * eb.height.unwrap_or(0) as u64;
    rows.push(ComparisonMatrixRow {
        label: "Resolution",
        left: res_str(ea.width, ea.height),
        right: res_str(eb.width, eb.height),
        winner: if px_a > px_b {
            Some(0)
        } else if px_b > px_a {
            Some(1)
        } else {
            None
        },
    });

    let ca = codec_rank(ea.video_codec.as_deref());
    let cb = codec_rank(eb.video_codec.as_deref());
    rows.push(ComparisonMatrixRow {
        label: "Video Codec",
        left: ea.video_codec.clone().unwrap_or_else(|| "—".to_string()),
        right: eb.video_codec.clone().unwrap_or_else(|| "—".to_string()),
        winner: if ca > cb {
            Some(0)
        } else if cb > ca {
            Some(1)
        } else {
            None
        },
    });

    if ea.audio_codec.is_some() || eb.audio_codec.is_some() {
        rows.push(ComparisonMatrixRow {
            label: "Audio Codec",
            left: ea.audio_codec.clone().unwrap_or_else(|| "—".to_string()),
            right: eb.audio_codec.clone().unwrap_or_else(|| "—".to_string()),
            winner: None,
        });
    }

    let br_str = |br: Option<u64>| match br {
        Some(v) if v >= 1_000_000 => format!("{:.1} Mbps", v as f64 / 1_000_000.0),
        Some(v) if v >= 1_000 => format!("{} kbps", v / 1_000),
        Some(v) if v > 0 => format!("{v} bps"),
        _ => "—".to_string(),
    };
    rows.push(ComparisonMatrixRow {
        label: "Bitrate",
        left: br_str(ea.bitrate),
        right: br_str(eb.bitrate),
        winner: match (ea.bitrate, eb.bitrate) {
            (Some(va), Some(vb)) if va > vb => Some(0),
            (Some(va), Some(vb)) if vb > va => Some(1),
            _ => None,
        },
    });

    if ea.fps.is_some() || eb.fps.is_some() {
        let fps_str = |f: Option<f64>| f.map(|v| format!("{v:.2} fps")).unwrap_or_else(|| "—".into());
        rows.push(ComparisonMatrixRow {
            label: "Frame Rate",
            left: fps_str(ea.fps),
            right: fps_str(eb.fps),
            winner: match (ea.fps, eb.fps) {
                (Some(fa), Some(fb)) if fa > fb + 0.5 => Some(0),
                (Some(fa), Some(fb)) if fb > fa + 0.5 => Some(1),
                _ => None,
            },
        });
    }

    if ea.duration_secs.is_some() || eb.duration_secs.is_some() {
        rows.push(ComparisonMatrixRow {
            label: "Duration",
            left: ea.duration_secs.map(fmt_dup_duration).unwrap_or_else(|| "—".into()),
            right: eb.duration_secs.map(fmt_dup_duration).unwrap_or_else(|| "—".into()),
            winner: None,
        });
    }

    rows.push(ComparisonMatrixRow {
        label: "File Size",
        left: fmt_dup_bytes(ea.size_bytes),
        right: fmt_dup_bytes(eb.size_bytes),
        winner: if ea.size_bytes > 0 && eb.size_bytes > 0 && ea.size_bytes != eb.size_bytes {
            if ea.size_bytes < eb.size_bytes {
                Some(0)
            } else {
                Some(1)
            }
        } else {
            None
        },
    });

    let int_rank = |s: &str| match s {
        "valid" => 2,
        "corrupted" => 0,
        _ => 1,
    };
    let ia = int_rank(&ea.integrity_status);
    let ib = int_rank(&eb.integrity_status);
    rows.push(ComparisonMatrixRow {
        label: "Integrity",
        left: ea.integrity_status.clone(),
        right: eb.integrity_status.clone(),
        winner: if ia > ib {
            Some(0)
        } else if ib > ia {
            Some(1)
        } else {
            None
        },
    });

    rows.push(ComparisonMatrixRow {
        label: "Availability",
        left: if ea.is_online { "Online".into() } else { "Offline".into() },
        right: if eb.is_online { "Online".into() } else { "Offline".into() },
        winner: match (ea.is_online, eb.is_online) {
            (true, false) => Some(0),
            (false, true) => Some(1),
            _ => None,
        },
    });

    rows
}

struct Request {
    version: u64,
    targets: [Target; 2],
    time: f64,
}

pub(super) struct CatalogCompare {
    group_id: String,
    targets: Option<[Target; 2]>,
    time: Entity<InputState>,
    version: u64,
    pending: bool,
    reading: bool,
    queued: Option<Request>,
    frames: Option<[Arc<RenderImage>; 2]>,
    error: Option<String>,
}

fn visual(m: &DuplicateMember) -> bool {
    matches!(m.entry.media_type.as_str(), "video" | "image")
}

fn member<'a>(group: &'a DuplicateGroup, target: &Target) -> Option<&'a DuplicateMember> {
    group
        .members
        .iter()
        .find(|m| m.entry.file_key == target.file_key && visual(m))
}

fn select_side(pair: &mut [Target; 2], side: usize, target: Target) {
    if pair[1 - side].file_key == target.file_key {
        pair.swap(0, 1);
    } else {
        pair[side] = target;
    }
}

impl CatalogCompare {
    pub(super) fn new(window: &mut Window, cx: &mut Context<MediaShackApp>) -> Self {
        let time = cx.new(|cx| InputState::new(window, cx).default_value("0"));
        cx.subscribe(&time, |app, _, event: &InputEvent, cx| {
            match event {
                InputEvent::Change => app.organize_ui.catalog_compare.invalidate(),
                InputEvent::PressEnter { .. } => app.compare_catalog_pair(cx),
                _ => return,
            }
            cx.notify();
        })
        .detach();
        Self {
            group_id: String::new(),
            targets: None,
            time,
            version: 0,
            pending: false,
            reading: false,
            queued: None,
            frames: None,
            error: None,
        }
    }

    fn invalidate(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.frames = None;
        self.error = None;
        self.queued = None;
        self.pending = false;
    }

    pub(super) fn close(&mut self) {
        self.invalidate();
        self.targets = None;
        self.group_id.clear();
    }

    pub(super) fn reconcile(&mut self, groups: &[DuplicateGroup]) {
        let Some(pair) = &self.targets else { return };
        if !groups.iter().any(|g| {
            g.group_id == self.group_id
                && pair.iter().all(|t| {
                    member(g, t).is_some_and(|m| {
                        m.entry.is_online && Target::for_member(g, m).as_ref() == Some(t)
                    })
                })
        }) {
            self.close();
        }
    }
}

impl MediaShackApp {
    fn compare_catalog_pair(&mut self, cx: &mut Context<Self>) {
        let org = &mut self.organize_ui;
        let view = &mut org.catalog_compare;
        if view.pending {
            return;
        }
        let Some(targets) = view.targets.clone() else {
            return;
        };
        let Some(group) = org
            .catalog_dup_groups
            .iter()
            .find(|g| g.group_id == view.group_id)
        else {
            return;
        };
        view.invalidate();
        let mut time = 0.0;
        for target in &targets {
            let Some(m) = member(group, target) else {
                view.close();
                return;
            };
            if !m.entry.is_online {
                view.error = Some("Reconnect the offline copy or select another.".into());
                cx.notify();
                return;
            }
            if m.entry.media_type == "video" {
                time = view
                    .time
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<f64>()
                    .unwrap_or(f64::NAN);
                if !time.is_finite()
                    || time < 0.0
                    || m.entry
                        .duration_secs
                        .is_some_and(|end| end > 0.0 && time >= end)
                {
                    view.error = Some("Choose a time in seconds within both clips.".into());
                    cx.notify();
                    return;
                }
            }
        }
        view.pending = true;
        let request = Request {
            version: view.version,
            targets,
            time,
        };
        if view.reading {
            view.queued = Some(request);
        } else {
            self.dispatch_catalog_pair(request, cx);
        }
        cx.notify();
    }

    // Bound a burst to one decoder and the latest distinct selection.
    fn dispatch_catalog_pair(&mut self, request: Request, cx: &mut Context<Self>) {
        self.organize_ui.catalog_compare.reading = true;
        let backend = self.backend.clone();
        let version = request.version;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let decode = |target: &Target| {
                        let bytes = backend.duplicate_comparison_frame(target, request.time)?;
                        decode_image_bytes_to_render_image(&bytes).ok_or_else(|| {
                            "Could not display this frame. Retry comparison.".to_string()
                        })
                    };
                    Ok::<_, String>([decode(&request.targets[0])?, decode(&request.targets[1])?])
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let view = &mut app.organize_ui.catalog_compare;
                view.reading = false;
                if version == view.version {
                    view.pending = false;
                    match result {
                        Ok(frames) => view.frames = Some(frames),
                        Err(e) => view.error = Some(e),
                    }
                }
                if let Some(next) = view.queued.take() {
                    app.dispatch_catalog_pair(next, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn duplicate_pair_buttons(
        &self,
        group: &DuplicateGroup,
        m: &DuplicateMember,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = &self.organize_ui.catalog_compare;
        if group.group_id != view.group_id || group.members.len() < 3 || !visual(m) {
            return None;
        }
        let pair = view.targets.as_ref()?;
        let target = Target::for_member(group, m)?;
        Some(
            div()
                .flex()
                .gap(px(4.0))
                .children(
                    ["Left", "Right"]
                        .into_iter()
                        .enumerate()
                        .map(|(side, label)| {
                            let target = target.clone();
                            choice_pill(
                                SharedString::from(format!("org-dups-pick-{index}-{side}")),
                                label,
                                pair[side].file_key == target.file_key,
                                cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    let view = &mut app.organize_ui.catalog_compare;
                                    if let Some(pair) = view.targets.as_mut() {
                                        if pair[side] != target {
                                            select_side(pair, side, target.clone());
                                            view.invalidate();
                                            cx.notify();
                                        }
                                    }
                                }),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn duplicate_comparison_controls(
        &self,
        group: &DuplicateGroup,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = &self.organize_ui.catalog_compare;
        let active = view.group_id == group.group_id;
        let pair = if active {
            view.targets.clone()?
        } else {
            let visuals = || group.members.iter().filter(|m| visual(m));
            let mut candidates = visuals()
                .filter(|m| m.entry.is_online)
                .chain(visuals().filter(|m| !m.entry.is_online));
            [
                Target::for_member(group, candidates.next()?)?,
                Target::for_member(group, candidates.next()?)?,
            ]
        };
        let members = [member(group, &pair[0])?, member(group, &pair[1])?];
        let video = members.iter().any(|m| m.entry.media_type == "video");
        let group_id = group.group_id.clone();
        let action = if active && view.error.is_some() {
            "Retry comparison"
        } else if video {
            "Compare Frames"
        } else {
            "Compare Images"
        };
        let bar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.0))
            .when(active && video, |d| {
                d.child("Time (s)").child(
                    div()
                        .w(px(76.0))
                        .child(Input::new(&view.time).with_size(ComponentSize::XSmall)),
                )
            })
            .child(modal_btn_when(
                SharedString::from(format!("org-dups-open-{index}")),
                action,
                false,
                (active && view.pending).then_some("Loading comparison…"),
                cx.listener(move |app, _, _, cx| {
                    let view = &mut app.organize_ui.catalog_compare;
                    if view.group_id != group_id {
                        view.close();
                        view.group_id = group_id.clone();
                        view.targets = Some(pair.clone());
                    }
                    app.compare_catalog_pair(cx);
                }),
            ))
            .when(active, |d| {
                d.child(modal_btn(
                    "org-dups-compare-close",
                    "Close",
                    false,
                    cx.listener(|app, _, _, cx| {
                        app.organize_ui.catalog_compare.close();
                        cx.notify();
                    }),
                ))
            })
            .when(active && view.pending, |d| d.child("Loading frames…"));
        let mut panel = div().flex().flex_col().gap(px(6.0)).child(bar);
        if active {
            if let Some(error) = &view.error {
                panel = panel.child(div().text_color(Palette::text()).child(error.clone()));
            }
            let matrix = build_comparison_matrix(members[0], members[1]);
            panel = panel.child(div().flex().gap(px(6.0)).children(
                members.into_iter().enumerate().map(|(side, m)| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(div().truncate().child(format!(
                            "{}: {}",
                            if side == 0 { "Left" } else { "Right" },
                            m.entry.filename
                        )))
                        .when_some(view.frames.as_ref(), |d, frames| {
                            d.child(
                                img(frames[side].clone())
                                    .h(px(156.0))
                                    .w_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                }),
            ));
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(Palette::canvas())
                    .border_1()
                    .border_color(Palette::border())
                    .text_xs()
                    .children(matrix.into_iter().map(|row| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .py(px(2.0))
                            .border_b_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .w(px(96.0))
                                    .flex_shrink_0()
                                    .text_color(Palette::muted())
                                    .child(row.label),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(if row.winner == Some(0) {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if row.winner == Some(0) {
                                        Palette::ok()
                                    } else {
                                        Palette::text()
                                    })
                                    .child(row.left),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(if row.winner == Some(1) {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if row.winner == Some(1) {
                                        Palette::ok()
                                    } else {
                                        Palette::text()
                                    })
                                    .child(row.right),
                            )
                    })),
            );
        }
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{select_side, Target};

    #[test]
    fn selecting_a_duplicate_side_swaps_instead_of_comparing_a_file_to_itself() {
        let target = |key: &str| Target {
            file_key: key.into(),
            location_id: key.into(),
            edge_id: "edge".into(),
            volume_id: "volume".into(),
            os_file_id: key.into(),
        };
        let mut pair = [target("one"), target("two")];
        select_side(&mut pair, 1, target("three"));
        assert_eq!(pair, [target("one"), target("three")]);
        select_side(&mut pair, 0, target("three"));
        assert_eq!(pair, [target("three"), target("one")]);
    }
}
